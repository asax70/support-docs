use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use url::Url;

use crate::tokenizer::{INDEX_SCHEMA_VERSION, TOKENIZER_VERSION};

pub const SUPPORTED_SCHEMA: i64 = 1;
const USER_AGENT: &str = "local-docs/0.1 (+https://github.com/)";

pub fn is_http(src: &str) -> bool {
    src.starts_with("http://") || src.starts_with("https://")
}

fn client() -> Result<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .user_agent(USER_AGENT)
        .build()
        .context("无法创建 HTTP 客户端")
}

fn read_url(url: &str, timeout_secs: u64) -> Result<Vec<u8>> {
    let c = client()?;
    let resp = c
        .get(url)
        .timeout(Duration::from_secs(timeout_secs))
        .send()
        .with_context(|| format!("请求失败：{url}"))?
        .error_for_status()
        .with_context(|| format!("请求失败：{url}"))?;
    Ok(resp.bytes()?.to_vec())
}

#[derive(Clone, Debug)]
enum Base {
    Http(String),
    Local(PathBuf),
}

#[derive(Clone, Debug)]
enum Source {
    Http(String),
    Local(PathBuf),
}

fn load_manifest(src: &str) -> Result<(Value, Base)> {
    if is_http(src) {
        let data = read_url(src, 30)?;
        let manifest: Value = serde_json::from_slice(&data).context("manifest 不是有效 JSON")?;
        let base = match src.rsplit_once('/') {
            Some((prefix, _)) => format!("{prefix}/"),
            None => format!("{src}/"),
        };
        Ok((manifest, Base::Http(base)))
    } else {
        let p = PathBuf::from(src);
        let p = if p.is_absolute() {
            p
        } else {
            std::env::current_dir()?.join(p)
        };
        let text = fs::read_to_string(&p).with_context(|| format!("无法读取 manifest：{}", p.display()))?;
        let manifest: Value = serde_json::from_str(&text).context("manifest 不是有效 JSON")?;
        let base = p.parent().unwrap_or_else(|| Path::new(".")).to_path_buf();
        Ok((manifest, Base::Local(base)))
    }
}

fn resolve(base: &Base, name: &str) -> Result<Source> {
    if is_http(name) {
        return Ok(Source::Http(name.to_string()));
    }
    match base {
        Base::Http(b) => {
            let joined = Url::parse(b)?.join(name)?.to_string();
            Ok(Source::Http(joined))
        }
        Base::Local(dir) => Ok(Source::Local(dir.join(name))),
    }
}

fn download(src: &Source, dest: &Path) -> Result<()> {
    match src {
        Source::Http(url) => {
            let c = client()?;
            let mut resp = c
                .get(url)
                .timeout(Duration::from_secs(120))
                .send()
                .with_context(|| format!("下载失败：{url}"))?
                .error_for_status()
                .with_context(|| format!("下载失败：{url}"))?;
            let mut out = File::create(dest)?;
            io::copy(&mut resp, &mut out)?;
            Ok(())
        }
        Source::Local(p) => {
            if !p.is_file() {
                bail!("bundle not found: {}", p.display());
            }
            fs::copy(p, dest)?;
            Ok(())
        }
    }
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut f = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn safe_rel_path(name: &str) -> Option<PathBuf> {
    let normalized = name.replace('\\', "/");
    if normalized.starts_with('/') {
        return None;
    }
    let parts: Vec<&str> = normalized.split('/').collect();
    if parts.is_empty() {
        return None;
    }
    if parts[0].contains(':') || parts.iter().any(|p| *p == "..") {
        return None;
    }
    let mut pb = PathBuf::new();
    for p in parts {
        if !p.is_empty() {
            pb.push(p);
        }
    }
    if pb.as_os_str().is_empty() {
        None
    } else {
        Some(pb)
    }
}

fn safe_extract(zip_path: &Path, target: &Path) -> Result<usize> {
    let file = File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file).context("bundle 不是有效 zip 文件")?;
    let mut count = 0usize;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let raw_name = entry.name().to_string();
        let Some(rel) = safe_rel_path(&raw_name) else {
            bail!("unsafe path in bundle: {raw_name}");
        };
        let dest = target.join(&rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = File::create(&dest)?;
        io::copy(&mut entry, &mut out)?;
        count += 1;
    }
    Ok(count)
}

fn walk_files(root: &Path, dir: &Path, out: &mut Vec<String>) -> io::Result<()> {
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let ft = entry.file_type()?;
        if ft.is_dir() {
            walk_files(root, &path, out)?;
        } else if ft.is_file() {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .components()
                .map(|c| c.as_os_str().to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join("/");
            out.push(rel);
        }
    }
    Ok(())
}

fn local_matches_manifest(content_dir: &Path, manifest: &Value) -> bool {
    if !content_dir.is_dir() {
        return false;
    }
    let mut expected: HashMap<String, String> = HashMap::new();
    if let Some(files) = manifest.get("files").and_then(|v| v.as_array()) {
        for item in files {
            let rel = item.get("path").and_then(|v| v.as_str()).unwrap_or("").replace('\\', "/");
            let sha = item
                .get("sha256")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_lowercase();
            if rel.is_empty() || sha.is_empty() || safe_rel_path(&rel).is_none() {
                return false;
            }
            expected.insert(rel, sha);
        }
    } else if manifest.get("files").is_some() && !manifest.get("files").unwrap().is_null() {
        return false;
    }
    let mut actual: Vec<String> = Vec::new();
    if walk_files(content_dir, content_dir, &mut actual).is_err() {
        return false;
    }
    let mut actual_set: HashSet<String> = actual.into_iter().collect();
    let expected_set: HashSet<String> = expected.keys().cloned().collect();
    for entry in crate::gdocs::load_client_imports(content_dir) {
        if let Ok(rel) = crate::gdocs::normalize_rel_path(&entry.path) {
            if !expected_set.contains(&rel) {
                actual_set.remove(&rel);
            }
        }
    }
    if actual_set != expected_set {
        return false;
    }
    for (rel, sha) in &expected {
        let path = content_dir.join(safe_rel_path(rel).unwrap());
        match sha256_file(&path) {
            Ok(got) if got.to_lowercase() == *sha => {}
            _ => return false,
        }
    }
    true
}

fn local_index_current(
    db_path: &Path,
    version: &str,
    tokenizer: &str,
    index_info: &Value,
) -> bool {
    if !db_path.is_file() {
        return false;
    }
    let check = || -> Result<bool> {
        let conn = Connection::open(db_path)?;
        let mut meta: HashMap<String, String> = HashMap::new();
        {
            let mut stmt = conn.prepare("SELECT key,value FROM meta")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            for row in rows {
                let (k, v) = row?;
                meta.insert(k, v);
            }
        }
        if meta.get("tokenizer").map(|s| s.as_str()) != Some(tokenizer) {
            return Ok(false);
        }
        if meta.get("content_version").map(|s| s.as_str()) != Some(version) {
            return Ok(false);
        }
        if let Some(want_docs) = index_info.get("docs").and_then(|v| v.as_i64()) {
            let docs: i64 = conn.query_row("SELECT COUNT(*) FROM docs", [], |r| r.get(0))?;
            if docs != want_docs {
                return Ok(false);
            }
        }
        if let Some(want_sections) = index_info.get("sections").and_then(|v| v.as_i64()) {
            let sections: i64 = conn.query_row("SELECT COUNT(*) FROM sections", [], |r| r.get(0))?;
            if sections != want_sections {
                return Ok(false);
            }
        }
        Ok(true)
    };
    check().unwrap_or(false)
}

fn validate_prebuilt_db(
    manifest: &Value,
    version: &str,
    tokenizer: &str,
    stage_db: &Path,
) -> Result<()> {
    let info = manifest.get("index").cloned().unwrap_or_else(|| json!({}));
    let schema_version = info.get("schemaVersion").and_then(|v| v.as_i64()).unwrap_or(0);
    if schema_version != INDEX_SCHEMA_VERSION {
        bail!(
            "unsupported prebuilt index schemaVersion: {}",
            info.get("schemaVersion").map(|v| v.to_string()).unwrap_or_else(|| "None".into())
        );
    }
    let idx_version = info
        .get("contentVersion")
        .and_then(|v| v.as_str())
        .unwrap_or(version);
    if idx_version != version {
        bail!("prebuilt index contentVersion does not match manifest");
    }
    let conn = Connection::open(stage_db)?;
    let quick: String = conn.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    if quick != "ok" {
        bail!("prebuilt index failed SQLite integrity check: {quick}");
    }
    let mut tables: HashSet<String> = HashSet::new();
    {
        let mut stmt = conn.prepare(
            "SELECT name FROM sqlite_master WHERE type IN ('table','view')",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        for row in rows {
            tables.insert(row?);
        }
    }
    let mut missing: Vec<&str> = Vec::new();
    for t in ["docs", "sections", "sections_fts", "meta"] {
        if !tables.contains(t) {
            missing.push(t);
        }
    }
    if !missing.is_empty() {
        bail!("prebuilt index is missing tables: {missing:?}");
    }
    let mut meta: HashMap<String, String> = HashMap::new();
    {
        let mut stmt = conn.prepare("SELECT key,value FROM meta")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows {
            let (k, v) = row?;
            meta.insert(k, v);
        }
    }
    if meta.get("tokenizer").map(|s| s.as_str()) != Some(tokenizer) {
        bail!(
            "prebuilt index tokenizer mismatch: {:?} != {:?}",
            meta.get("tokenizer"),
            tokenizer
        );
    }
    if meta.get("content_version").map(|s| s.as_str()) != Some(version) {
        bail!("prebuilt index meta content_version does not match manifest");
    }
    conn.execute("INSERT INTO sections_fts(sections_fts) VALUES('integrity-check')", [])?;
    let docs: i64 = conn.query_row("SELECT COUNT(*) FROM docs", [], |r| r.get(0))?;
    let sections: i64 = conn.query_row("SELECT COUNT(*) FROM sections", [], |r| r.get(0))?;
    if let Some(want) = info.get("docs").and_then(|v| v.as_i64()) {
        if want != docs {
            bail!("prebuilt index doc count mismatch: {docs} != {want}");
        }
    }
    if let Some(want) = info.get("sections").and_then(|v| v.as_i64()) {
        if want != sections {
            bail!("prebuilt index section count mismatch: {sections} != {want}");
        }
    }
    let mut expected_paths: HashSet<String> = HashSet::new();
    if let Some(files) = manifest.get("files").and_then(|v| v.as_array()) {
        for f in files {
            let rel = f.get("path").and_then(|v| v.as_str()).unwrap_or("").replace('\\', "/");
            let lower = rel.to_lowercase();
            if lower.ends_with(".md") || lower.ends_with(".markdown") {
                expected_paths.insert(rel);
            }
        }
    }
    let mut db_paths: HashSet<String> = HashSet::new();
    {
        let mut stmt = conn.prepare("SELECT path FROM docs")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        for row in rows {
            db_paths.insert(row?);
        }
    }
    if db_paths != expected_paths {
        bail!("prebuilt index document list does not match manifest");
    }
    Ok(())
}

fn sync_db_source_stats(db_path: &Path, content_dir: &Path) -> Result<()> {
    let content_root = fs::canonicalize(content_dir)?;
    let mut conn = Connection::open(db_path)?;
    let mut rows: Vec<(i64, String)> = Vec::new();
    {
        let mut stmt = conn.prepare("SELECT id,path FROM docs")?;
        let iter = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        for row in iter {
            rows.push(row?);
        }
    }
    let mut updates: Vec<(i64, i64, i64)> = Vec::new();
    for (doc_id, rel) in rows {
        let rel_path = safe_rel_path(&rel)
            .ok_or_else(|| anyhow!("prebuilt index contains unsafe document path: {rel}"))?;
        let fp = fs::canonicalize(content_root.join(rel_path))?;
        if !fp.starts_with(&content_root) {
            bail!("prebuilt index contains unsafe document path: {rel}");
        }
        if !fp.is_file() {
            bail!("prebuilt index references missing document: {rel}");
        }
        let (mtime, size) = crate::index::file_stats(&fp)?;
        updates.push((mtime, size, doc_id));
    }
    let tx = conn.transaction()?;
    for (mtime, size, doc_id) in updates {
        tx.execute(
            "UPDATE docs SET source_mtime=?1, source_size=?2 WHERE id=?3",
            params![mtime, size, doc_id],
        )?;
    }
    tx.commit()?;
    Ok(())
}

fn install_prebuilt_index(
    manifest: &Value,
    base: &Base,
    version: &str,
    content_dir: &Path,
    db_path: &Path,
    tmp_root: &Path,
) -> Result<bool> {
    let Some(info) = manifest.get("index").filter(|v| v.is_object()) else {
        return Ok(false);
    };
    let Some(file_name) = info.get("file").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) else {
        return Ok(false);
    };
    let tokenizer = info
        .get("tokenizer")
        .and_then(|v| v.as_str())
        .unwrap_or(TOKENIZER_VERSION);
    if tokenizer != TOKENIZER_VERSION {
        bail!("unsupported prebuilt index tokenizer: {tokenizer:?}");
    }
    let expected_sha = info
        .get("sha256")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_lowercase();
    if expected_sha.is_empty() {
        bail!("manifest index info is incomplete");
    }
    let src = resolve(base, file_name)?;
    let downloaded = tmp_root.join("prebuilt-index.db");
    download(&src, &downloaded)?;
    if sha256_file(&downloaded)?.to_lowercase() != expected_sha {
        bail!("sha256 mismatch for prebuilt index");
    }
    if let Some(want_size) = info.get("size").and_then(|v| v.as_i64()) {
        if downloaded.metadata()?.len() as i64 != want_size {
            bail!("size mismatch for prebuilt index");
        }
    }
    if let Some(parent) = db_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let pid = std::process::id();
    let db_name = db_path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let parent = db_path.parent().unwrap_or_else(|| Path::new("."));
    let stage_db = parent.join(format!(".{db_name}.new-{pid}"));
    let backup_db = parent.join(format!(".{db_name}.old-{pid}"));
    let _ = fs::remove_file(&backup_db);
    let _ = fs::remove_file(&stage_db);

    let result = (|| -> Result<()> {
        fs::copy(&downloaded, &stage_db)?;
        validate_prebuilt_db(manifest, version, tokenizer, &stage_db)?;
        sync_db_source_stats(&stage_db, content_dir)?;
        if db_path.exists() {
            fs::rename(db_path, &backup_db)?;
        }
        if let Err(e) = fs::rename(&stage_db, db_path) {
            if backup_db.exists() && !db_path.exists() {
                let _ = fs::rename(&backup_db, db_path);
            }
            return Err(e.into());
        }
        if backup_db.exists() {
            let _ = fs::remove_file(&backup_db);
        }
        Ok(())
    })();
    if stage_db.exists() {
        let _ = fs::remove_file(&stage_db);
    }
    if backup_db.exists() && db_path.exists() {
        let _ = fs::remove_file(&backup_db);
    }
    result?;
    Ok(true)
}

pub fn current_version(content_dir: &Path) -> Option<String> {
    let marker = content_dir.join(".content-version");
    if marker.is_file() {
        fs::read_to_string(marker).ok().map(|s| s.trim().to_string())
    } else {
        None
    }
}

fn make_temp_dir(parent: &Path) -> Result<PathBuf> {
    let pid = std::process::id();
    let base_nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    for attempt in 0..1000u32 {
        let dir = parent.join(format!(".localdocs-dl-{pid}-{base_nanos}-{attempt}"));
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    bail!("无法创建临时目录")
}

fn has_prebuilt_index(manifest: &Value) -> bool {
    manifest
        .get("index")
        .filter(|v| v.is_object())
        .and_then(|v| v.get("file"))
        .and_then(|v| v.as_str())
        .map(|s| !s.is_empty())
        .unwrap_or(false)
}

fn opt_str<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(|x| x.as_str())
}

pub fn sync_manifest(
    src: &str,
    content_dir: &Path,
    force: bool,
    db_path: Option<&Path>,
) -> Result<Value> {
    let content_dir = if content_dir.is_absolute() {
        content_dir.to_path_buf()
    } else {
        std::env::current_dir()?.join(content_dir)
    };
    let manifest_src = if is_http(src) {
        src.to_string()
    } else {
        let p = PathBuf::from(src);
        if p.is_absolute() {
            p.to_string_lossy().to_string()
        } else {
            std::env::current_dir()?.join(p).to_string_lossy().to_string()
        }
    };
    let (manifest, base) = load_manifest(&manifest_src)?;
    let schema = manifest.get("schemaVersion").and_then(|v| v.as_i64());
    if schema != Some(SUPPORTED_SCHEMA) {
        bail!(
            "unsupported manifest schemaVersion: {} (this client supports {})",
            manifest.get("schemaVersion").map(|v| v.to_string()).unwrap_or_else(|| "None".into()),
            SUPPORTED_SCHEMA
        );
    }
    let version = manifest
        .get("contentVersion")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if version.is_empty() {
        bail!("manifest is missing contentVersion");
    }
    let current = current_version(&content_dir);
    let parent = content_dir
        .parent()
        .ok_or_else(|| anyhow!("invalid content directory"))?
        .to_path_buf();
    fs::create_dir_all(&parent)?;
    let tmp_root = make_temp_dir(&parent)?;
    let pid = std::process::id();
    let content_name = content_dir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "content".into());
    let stage = parent.join(format!(".{content_name}.new-{pid}"));
    let backup = parent.join(format!(".{content_name}.old-{pid}"));

    let result = (|| -> Result<Value> {
        let info = manifest.get("index").cloned().unwrap_or_else(|| json!({}));

        if !force && current.as_deref() == Some(version.as_str()) && local_matches_manifest(&content_dir, &manifest) {
            let mut index_installed = false;
            let mut index_error: Option<String> = None;
            if let Some(target_db) = db_path {
                if has_prebuilt_index(&manifest) {
                    let tokenizer = opt_str(&info, "tokenizer").unwrap_or(TOKENIZER_VERSION);
                    if !local_index_current(target_db, &version, tokenizer, &info) {
                        match install_prebuilt_index(&manifest, &base, &version, &content_dir, target_db, &tmp_root) {
                            Ok(installed) => index_installed = installed,
                            Err(e) => index_error = Some(e.to_string()),
                        }
                    }
                }
            }
            let mut out = Map::new();
            out.insert("ok".into(), json!(true));
            out.insert("updated".into(), json!(false));
            out.insert("contentVersion".into(), json!(version));
            out.insert(
                "message".into(),
                json!(if index_installed {
                    "content up to date; prebuilt index installed"
                } else {
                    "up to date"
                }),
            );
            out.insert("indexInstalled".into(), json!(index_installed));
            if let Some(err) = index_error {
                out.insert("indexError".into(), json!(err));
            }
            return Ok(Value::Object(out));
        }

        let bundle = manifest.get("bundle").cloned().unwrap_or_else(|| json!({}));
        let bundle_name = opt_str(&bundle, "file").unwrap_or("").to_string();
        let expected_sha = opt_str(&bundle, "sha256").unwrap_or("").to_lowercase();
        if bundle_name.is_empty() || expected_sha.is_empty() {
            bail!("manifest bundle info is incomplete");
        }
        let bundle_src = resolve(&base, &bundle_name)?;
        let mut expected_files: HashMap<String, Option<String>> = HashMap::new();
        if let Some(files) = manifest.get("files").and_then(|v| v.as_array()) {
            for f in files {
                if let Some(rel) = opt_str(f, "path") {
                    if !rel.is_empty() {
                        expected_files.insert(
                            rel.to_string(),
                            opt_str(f, "sha256").map(|s| s.to_lowercase()),
                        );
                    }
                }
            }
        }

        let bundle_tmp = tmp_root.join("bundle.zip");
        download(&bundle_src, &bundle_tmp)?;
        let actual_sha = sha256_file(&bundle_tmp)?.to_lowercase();
        if actual_sha != expected_sha {
            bail!("sha256 mismatch for bundle: expected {expected_sha}, got {actual_sha}");
        }

        if stage.exists() {
            let _ = fs::remove_dir_all(&stage);
        }
        fs::create_dir_all(&stage)?;
        let count = safe_extract(&bundle_tmp, &stage)?;
        if count != expected_files.len() {
            bail!(
                "bundle file count mismatch: bundle={}, manifest={}",
                count,
                expected_files.len()
            );
        }
        for (rel, want) in &expected_files {
            let Some(want) = want else { continue };
            if want.is_empty() {
                continue;
            }
            let Some(rel_path) = safe_rel_path(rel) else {
                bail!("unsafe path in manifest: {rel}");
            };
            let fp = stage.join(rel_path);
            if !fp.is_file() {
                bail!("bundle is missing file listed in manifest: {rel}");
            }
            if sha256_file(&fp)?.to_lowercase() != *want {
                bail!("sha256 mismatch for file: {rel}");
            }
        }
        let manifest_paths: HashSet<String> = expected_files
            .keys()
            .map(|p| p.replace('\\', "/"))
            .collect();
        crate::gdocs::preserve_client_imports(&content_dir, &stage, &manifest_paths)?;
        fs::write(stage.join(".content-version"), format!("{version}\n"))?;

        if backup.exists() {
            let _ = fs::remove_dir_all(&backup);
        }
        if content_dir.exists() {
            fs::rename(&content_dir, &backup)?;
        }
        if let Err(e) = fs::rename(&stage, &content_dir) {
            if backup.exists() && !content_dir.exists() {
                let _ = fs::rename(&backup, &content_dir);
            }
            return Err(e.into());
        }
        let _ = fs::remove_dir_all(&backup);

        let mut index_installed = false;
        let mut index_error: Option<String> = None;
        if let Some(target_db) = db_path {
            if has_prebuilt_index(&manifest) {
                match install_prebuilt_index(&manifest, &base, &version, &content_dir, target_db, &tmp_root) {
                    Ok(installed) => index_installed = installed,
                    Err(e) => index_error = Some(e.to_string()),
                }
            }
        }

        let mut out = Map::new();
        out.insert("ok".into(), json!(true));
        out.insert("updated".into(), json!(true));
        out.insert("contentVersion".into(), json!(version));
        out.insert(
            "previousVersion".into(),
            current.map(|v| json!(v)).unwrap_or(Value::Null),
        );
        out.insert("files".into(), json!(count));
        out.insert(
            "bundleBytes".into(),
            bundle.get("size").cloned().unwrap_or(Value::Null),
        );
        out.insert("indexInstalled".into(), json!(index_installed));
        out.insert("message".into(), json!(format!("updated to {version}")));
        if let Some(err) = index_error {
            out.insert("indexError".into(), json!(err));
        }
        Ok(Value::Object(out))
    })();

    let _ = fs::remove_dir_all(&tmp_root);
    if stage.exists() {
        let _ = fs::remove_dir_all(&stage);
    }
    result
}