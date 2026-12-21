use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{anyhow, bail, Context, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use serde_json::{json, Map, Value};

use crate::assets;
use crate::index::{self, connect};
use crate::sync;

static DEFAULT_LIBRARIES: &[(&str, &str, &str, &str)] = &[
    (
        "local-docs",
        "支持文档",
        "支持文档的示例文档库",
        "dist/manifest.json",
    ),
    (
        "regulations",
        "相关规定",
        "收录网络安全、网络信息内容治理、直播音视频、账号与未成年人保护等网信相关规定及违规内容细则。",
        "https://github.com/asax70/support-docs/releases/latest/download/regulations-manifest.json",
    ),
];

#[derive(Clone)]
pub struct AppState {
    pub data_root: PathBuf,
    locks: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
    registry_lock: Arc<Mutex<()>>,
}

impl AppState {
    pub fn new(data_root: PathBuf) -> Self {
        Self {
            data_root,
            locks: Arc::new(Mutex::new(HashMap::new())),
            registry_lock: Arc::new(Mutex::new(())),
        }
    }

    fn lock_for(&self, lib_id: &str) -> Arc<Mutex<()>> {
        let mut guard = self.locks.lock().unwrap();
        guard
            .entry(lib_id.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    pub fn libraries_dir(&self) -> PathBuf {
        self.data_root.join("libraries")
    }

    pub fn registry_path(&self) -> PathBuf {
        self.data_root.join("libraries.json")
    }
}

pub fn seed_default_library(data_root: &Path) {
    const MANIFEST: &[u8] = include_bytes!("../../dist/manifest.json");
    const BUNDLE: &[u8] = include_bytes!("../../dist/docs-bundle.zip");
    const DB: &[u8] = include_bytes!("../../dist/docs.db");

    let content = data_root.join("libraries").join("local-docs").join("content");
    if data_root.join("libraries.json").exists() || content.join(".content-version").exists() {
        return;
    }
    let dist = data_root.join("dist");
    if let Err(e) = fs::create_dir_all(&dist) {
        eprintln!("[seed] create dist failed: {e}");
        return;
    }
    for (name, bytes) in [("manifest.json", MANIFEST), ("docs-bundle.zip", BUNDLE), ("docs.db", DB)] {
        if let Err(e) = fs::write(dist.join(name), bytes) {
            eprintln!("[seed] write {name} failed: {e}");
            return;
        }
    }
    let manifest = dist.join("manifest.json");
    let db = data_root.join("libraries").join("local-docs").join("docs.db");
    match sync::sync_manifest(&manifest.to_string_lossy(), &content, true, Some(&db)) {
        Ok(_) => eprintln!("[seed] default library seeded at {}", data_root.display()),
        Err(e) => eprintln!("[seed] default library seeding failed: {e}"),
    }
}

#[cfg(target_os = "android")]
pub fn resolve_app_data_root(app: &tauri::AppHandle) -> PathBuf {
    use tauri::Manager;
    let root = app
        .path()
        .app_local_data_dir()
        .or_else(|_| app.path().app_data_dir())
        .unwrap_or_else(|_| std::env::temp_dir().join("support-docs"));
    if let Err(e) = fs::create_dir_all(&root) {
        eprintln!("[data] create data root failed ({}): {e}", root.display());
    }
    seed_default_library(&root);
    root
}

#[cfg(not(target_os = "android"))]
pub fn resolve_app_data_root(_app: &tauri::AppHandle) -> PathBuf {
    resolve_data_root()
}

pub fn resolve_data_root() -> PathBuf {
    if let Ok(v) = std::env::var("LOCALDOCS_DATA_DIR") {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    if exe_dir.join("libraries.json").is_file() || exe_dir.join("dist").join("manifest.json").is_file() {
        return exe_dir;
    }
    if let Ok(cwd) = std::env::current_dir() {
        if cwd.join("libraries.json").is_file() || cwd.join("dist").join("manifest.json").is_file() {
            return cwd;
        }
    }
    exe_dir
}

#[derive(Clone, Debug)]
pub struct Library {
    pub id: String,
    pub name: String,
    pub description: String,
    /// Manifest spec exactly as stored in libraries.json (URL or relative path).
    pub manifest_raw: String,
    pub manifest: Option<String>,
    #[allow(dead_code)]
    pub dir: PathBuf,
    pub content: PathBuf,
    pub db: PathBuf,
}

fn valid_library_id(id: &str) -> bool {
    let mut chars = id.chars();
    let Some(first) = chars.next() else { return false };
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn read_json_text(path: &Path) -> Result<Value> {
    let bytes = fs::read(path).with_context(|| format!("无法读取 {}", path.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    serde_json::from_str(text).map_err(|e| anyhow!("{e}"))
}

fn resolve_manifest(data_root: &Path, spec: &str) -> Option<String> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return None;
    }
    if sync::is_http(trimmed) {
        return Some(trimmed.to_string());
    }
    let p = PathBuf::from(trimmed);
    let resolved = if p.is_absolute() {
        p
    } else {
        data_root.join(p)
    };
    Some(resolved.to_string_lossy().to_string())
}

pub fn load_libraries(state: &AppState) -> Result<Vec<Library>> {
    let reg = state.registry_path();
    let mut raw: Vec<Value> = Vec::new();
    if reg.is_file() {
        let data = read_json_text(&reg)
            .map_err(|e| anyhow!("无法读取数据库配置 {}: {}", reg.display(), e))?;
        let Some(obj) = data.as_object() else {
            bail!("数据库配置 {} 的根节点必须是 JSON 对象", reg.display());
        };
        match obj.get("libraries") {
            None | Some(Value::Null) => {}
            Some(Value::Array(arr)) => raw = arr.clone(),
            Some(_) => bail!("数据库配置 {} 缺少 libraries 数组", reg.display()),
        }
    } else {
        for (id, name, description, manifest) in DEFAULT_LIBRARIES {
            raw.push(json!({
                "id": id, "name": name, "description": description, "manifest": manifest
            }));
        }
    }

    let mut libraries = Vec::new();
    let mut seen: HashMap<String, ()> = HashMap::new();
    for item in raw {
        let Some(obj) = item.as_object() else {
            bail!("数据库配置 {} 中的每一项都必须是对象", reg.display());
        };
        let lib_id = obj.get("id").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        if lib_id.is_empty() || !valid_library_id(&lib_id) {
            bail!("无效的数据库 id：{:?}", lib_id);
        }
        let lower = lib_id.to_lowercase();
        if seen.contains_key(&lower) {
            bail!("数据库 id 重复：{lib_id}");
        }
        seen.insert(lower, ());
        let name = obj
            .get("name")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&lib_id)
            .to_string();
        let description = obj
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let manifest_raw = obj
            .get("manifest")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let manifest = resolve_manifest(&state.data_root, &manifest_raw);
        let lib_dir = state.libraries_dir().join(&lib_id);
        libraries.push(Library {
            id: lib_id,
            name,
            description,
            manifest_raw,
            manifest,
            dir: lib_dir.clone(),
            content: lib_dir.join("content"),
            db: lib_dir.join("docs.db"),
        });
    }
    Ok(libraries)
}

fn read_registry_entries(state: &AppState) -> Result<Vec<Value>> {
    let reg = state.registry_path();
    if !reg.is_file() {
        return Ok(DEFAULT_LIBRARIES
            .iter()
            .map(|(id, name, description, manifest)| {
                json!({"id": id, "name": name, "description": description, "manifest": manifest})
            })
            .collect());
    }
    let data = read_json_text(&reg)
        .map_err(|e| anyhow!("无法读取数据库配置 libraries.json：{e}"))?;
    let Some(arr) = data.as_object().and_then(|o| o.get("libraries")).and_then(|v| v.as_array()) else {
        bail!("libraries.json 缺少 libraries 数组");
    };
    Ok(arr.iter().filter(|v| v.is_object()).cloned().collect())
}

fn write_registry_entries(state: &AppState, entries: &[Value]) -> Result<()> {
    let reg = state.registry_path();
    if let Some(parent) = reg.parent() {
        fs::create_dir_all(parent)?;
    }
    let payload = serde_json::to_string_pretty(&json!({ "libraries": entries }))? + "\n";
    let tmp = reg.with_file_name(format!(
        "{}.tmp-{}",
        reg.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "libraries.json".into()),
        std::process::id()
    ));
    fs::write(&tmp, payload.as_bytes())?;
    // std::fs::rename replaces an existing file atomically (MoveFileExW on Windows, rename on Unix).
    fs::rename(&tmp, &reg)?;
    Ok(())
}

/// Open the index; if the SQLite file is damaged (or has an incompatible schema),
/// recreate it from Markdown content since the index is fully derived data.
fn connect_index_recover(db: &Path) -> Result<rusqlite::Connection> {
    match connect(db) {
        Ok(conn) => Ok(conn),
        Err(first) => {
            for path in [
                db.to_path_buf(),
                PathBuf::from(format!("{}-wal", db.display())),
                PathBuf::from(format!("{}-shm", db.display())),
            ] {
                let _ = fs::remove_file(path);
            }
            connect(db).with_context(|| format!("无法重建索引（原索引可能已损坏：{first}）"))
        }
    }
}

fn reindex_library_inner(lib: &Library) -> Result<Value> {
    let version = sync::current_version(&lib.content).unwrap_or_default();
    let mut conn = connect_index_recover(&lib.db)?;
    let info = index::index_content(&mut conn, &lib.content, Some(&version), Some("local"))?;
    let origin: Option<String> = conn
        .query_row("SELECT value FROM meta WHERE key='index_origin'", [], |r| r.get(0))
        .ok();
    let source = match origin.as_deref() {
        Some("prebuilt") => "prebuilt",
        Some("local") => "local",
        _ => "local",
    };
    Ok(json!({
        "source": source,
        "added": info.added,
        "updated": info.updated,
        "removed": info.removed,
        "docs": info.docs,
        "sections": info.sections,
        "ms": info.ms,
    }))
}

fn reindex_library(state: &AppState, lib: &Library) -> Result<Value> {
    let lock = state.lock_for(&lib.id);
    let _guard = lock.lock().unwrap();
    reindex_library_inner(lib)
}

fn library_summary(state: &AppState, lib: &Library) -> Result<Value> {
    let lock = state.lock_for(&lib.id);
    let _guard = lock.lock().unwrap();
    // One unreadable or corrupt index must not make the whole database list unusable.
    let (docs, sections, tokenizer, indexed_at, origin, index_version, index_error) =
        match connect(&lib.db).and_then(|conn| index::status(&conn)) {
            Ok(st) => (
                json!(st.docs),
                json!(st.sections),
                st.meta.get("tokenizer").map(|s| json!(s)).unwrap_or(Value::Null),
                st.meta.get("indexed_at").map(|s| json!(s)).unwrap_or(Value::Null),
                st.meta.get("index_origin").map(|s| json!(s)).unwrap_or(Value::Null),
                st.meta.get("content_version").map(|s| json!(s)).unwrap_or(Value::Null),
                None,
            ),
            Err(e) => (
                json!(0),
                json!(0),
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
                Some(e.to_string()),
            ),
        };
    let mut out = Map::new();
    out.insert("id".into(), json!(lib.id));
    out.insert("name".into(), json!(lib.name));
    out.insert("description".into(), json!(lib.description));
    out.insert("docs".into(), docs);
    out.insert("sections".into(), sections);
    out.insert("tokenizer".into(), tokenizer);
    out.insert("indexedAt".into(), indexed_at);
    out.insert("indexOrigin".into(), origin);
    out.insert("indexContentVersion".into(), index_version);
    out.insert(
        "contentVersion".into(),
        sync::current_version(&lib.content).map(|v| json!(v)).unwrap_or(Value::Null),
    );
    out.insert("manifestSpec".into(), json!(lib.manifest_raw));
    out.insert("manifestConfigured".into(), json!(lib.manifest.is_some()));
    if let Some(err) = index_error {
        out.insert("indexError".into(), json!(err));
    }
    Ok(Value::Object(out))
}

fn get_library(state: &AppState, lib_id: Option<&str>) -> Result<Library> {
    let libraries = load_libraries(state)?;
    if libraries.is_empty() {
        bail!("未知数据库：__empty__");
    }
    match lib_id {
        None | Some("") => Ok(libraries[0].clone()),
        Some(id) => libraries
            .iter()
            .find(|l| l.id == id)
            .cloned()
            .ok_or_else(|| anyhow!("未知数据库：{id}")),
    }
}

fn validate_manifest_input(raw: &str) -> Result<String> {
    if raw.is_empty() {
        return Ok(String::new());
    }
    if sync::is_http(raw) {
        return Ok(raw.to_string());
    }
    let normalized = raw.replace('\\', "/");
    if normalized.starts_with('/') {
        bail!("更新源 manifest 需填写 https 链接，或项目内的相对路径");
    }
    let parts: Vec<&str> = normalized.split('/').collect();
    if parts.first().map(|p| p.contains(':')).unwrap_or(false)
        || parts.iter().any(|p| *p == "..")
    {
        bail!("更新源 manifest 需填写 https 链接，或项目内的相对路径");
    }
    Ok(normalized)
}

fn create_library(state: &AppState, payload: &Value) -> Result<Value> {
    let Some(obj) = payload.as_object() else {
        bail!("请求体必须是 JSON 对象");
    };
    let lib_id = obj.get("id").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let name_input = obj.get("name").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let name = if name_input.is_empty() { lib_id.clone() } else { name_input };
    let description = obj
        .get("description")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let manifest_raw = obj
        .get("manifest")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if lib_id.is_empty() {
        bail!("数据库 ID 不能为空");
    }
    if lib_id.chars().count() > 64 || !valid_library_id(&lib_id) {
        bail!("数据库 ID 只能包含字母、数字、短横线和下划线，且必须以字母或数字开头（最长 64 个字符）");
    }
    if name.chars().count() > 80 {
        bail!("显示名称不能超过 80 个字符");
    }
    if description.chars().count() > 300 {
        bail!("描述不能超过 300 个字符");
    }
    let manifest_raw = validate_manifest_input(&manifest_raw)?;

    let reg_lock = state.registry_lock.clone();
    let _reg_guard = reg_lock.lock().unwrap();
    let entries = read_registry_entries(state)?;
    if entries.iter().any(|e| {
        e.get("id")
            .and_then(|v| v.as_str())
            .map(|id| id.to_lowercase() == lib_id.to_lowercase())
            .unwrap_or(false)
    }) {
        bail!("数据库 ID「{lib_id}」已存在");
    }
    let libs_root = state.libraries_dir();
    let lib_dir = libs_root.join(&lib_id);
    if lib_dir.exists() {
        bail!("目录 libraries/{lib_id} 已存在，请更换数据库 ID");
    }
    let manifest = resolve_manifest(&state.data_root, &manifest_raw);
    let lib = Library {
        id: lib_id.clone(),
        name: name.clone(),
        description: description.clone(),
        manifest_raw: manifest_raw.clone(),
        manifest,
        dir: lib_dir.clone(),
        content: lib_dir.join("content"),
        db: lib_dir.join("docs.db"),
    };
    fs::create_dir_all(&lib.content)?;
    let result = (|| -> Result<()> {
        reindex_library(state, &lib)?;
        let mut new_entries = entries.clone();
        new_entries.push(json!({
            "id": lib_id,
            "name": name,
            "description": description,
            "manifest": manifest_raw,
        }));
        write_registry_entries(state, &new_entries)?;
        Ok(())
    })();
    if let Err(e) = result {
        if lib_dir.exists() {
            let _ = fs::remove_dir_all(&lib_dir);
        }
        return Err(e);
    }
    drop(_reg_guard);
    library_summary(state, &lib)
}

fn update_library(state: &AppState, qs: &HashMap<String, String>, payload: Option<&Value>) -> Result<Value> {
    let lib = library_from_query(state, qs, payload)?;
    let Some(obj) = payload.and_then(|v| v.as_object()) else {
        bail!("请求体必须是 JSON 对象");
    };
    let name = obj.get("name").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if name.is_empty() {
        bail!("显示名称不能为空");
    }
    if name.chars().count() > 80 {
        bail!("显示名称不能超过 80 个字符");
    }
    let description = obj
        .get("description")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if description.chars().count() > 300 {
        bail!("描述不能超过 300 个字符");
    }
    let manifest_raw = obj
        .get("manifest")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let manifest_raw = validate_manifest_input(&manifest_raw)?;

    let _reg_guard = state.registry_lock.lock().unwrap();
    let mut entries = read_registry_entries(state)?;
    let mut found = false;
    for entry in entries.iter_mut() {
        let Some(map) = entry.as_object_mut() else { continue };
        let is_target = map
            .get("id")
            .and_then(|v| v.as_str())
            .map(|id| id == lib.id)
            .unwrap_or(false);
        if is_target {
            map.insert("name".into(), json!(name));
            map.insert("description".into(), json!(description));
            map.insert("manifest".into(), json!(manifest_raw));
            found = true;
            break;
        }
    }
    if !found {
        bail!("未知数据库：{}", lib.id);
    }
    write_registry_entries(state, &entries)?;
    let manifest = resolve_manifest(&state.data_root, &manifest_raw);
    let updated = Library {
        id: lib.id.clone(),
        name,
        description,
        manifest_raw,
        manifest,
        dir: lib.dir,
        content: lib.content,
        db: lib.db,
    };
    drop(_reg_guard);
    library_summary(state, &updated)
}

fn delete_library(state: &AppState, qs: &HashMap<String, String>, payload: Option<&Value>) -> Result<Value> {
    let lib = library_from_query(state, qs, payload)?;
    let _reg_guard = state.registry_lock.lock().unwrap();
    let entries = read_registry_entries(state)?;
    if entries.len() <= 1 {
        bail!("至少保留一个数据库，无法删除最后一个数据库");
    }
    let total = entries.len();
    let remaining: Vec<Value> = entries
        .into_iter()
        .filter(|e| e.get("id").and_then(|v| v.as_str()) != Some(lib.id.as_str()))
        .collect();
    if remaining.len() == total {
        bail!("未知数据库：{}", lib.id);
    }
    // Same lock order as create_library: registry lock first, then per-library lock.
    let lock = state.lock_for(&lib.id);
    let _lib_guard = lock.lock().unwrap();
    write_registry_entries(state, &remaining)?;
    let mut cleanup_error: Option<String> = None;
    if lib.dir.exists() {
        let root = state.libraries_dir();
        match (fs::canonicalize(&root), fs::canonicalize(&lib.dir)) {
            (Ok(root_canon), Ok(dir_canon)) => {
                if dir_canon == root_canon || !dir_canon.starts_with(&root_canon) {
                    cleanup_error = Some("拒绝删除数据库目录之外的路径".to_string());
                } else if let Err(e) = fs::remove_dir_all(&dir_canon) {
                    cleanup_error = Some(e.to_string());
                }
            }
            (_, Err(e)) => cleanup_error = Some(e.to_string()),
            (Err(e), _) => cleanup_error = Some(e.to_string()),
        }
    }
    drop(_lib_guard);
    drop(_reg_guard);
    let mut out = json!({"ok": true, "library": lib.id, "name": lib.name});
    if let Some(err) = cleanup_error {
        out["cleanupError"] = json!(err);
    }
    Ok(out)
}

fn library_from_query(state: &AppState, qs: &HashMap<String, String>, body: Option<&Value>) -> Result<Library> {
    let mut lib_id = qs.get("library").map(|s| s.as_str()).unwrap_or("");
    if lib_id.is_empty() {
        if let Some(v) = body.and_then(|b| b.as_object()).and_then(|o| o.get("library")).and_then(|v| v.as_str()) {
            lib_id = v;
        }
    }
    get_library(state, if lib_id.is_empty() { None } else { Some(lib_id) })
}

fn parse_query(qs: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for (k, v) in url::form_urlencoded::parse(qs.as_bytes()) {
        map.insert(k.to_string(), v.to_string());
    }
    map
}

fn api_get(state: &AppState, path: &str, qs: &HashMap<String, String>) -> Result<Value> {
    match path {
        "/api/libraries" => {
            let libraries = load_libraries(state)?;
            let mut summaries = Vec::new();
            for lib in &libraries {
                summaries.push(library_summary(state, lib)?);
            }
            let active = libraries.first().map(|l| l.id.clone()).unwrap_or_default();
            Ok(json!({
                "ok": true,
                "active": active,
                "libraries": summaries,
            }))
        }
        "/api/status" => {
            let lib = library_from_query(state, qs, None)?;
            let summary = library_summary(state, &lib)?;
            let mut out = summary.as_object().cloned().unwrap_or_default();
            out.insert("ok".into(), json!(true));
            out.insert(
                "library".into(),
                json!({"id": lib.id, "name": lib.name, "description": lib.description}),
            );
            out.insert("manifestConfigured".into(), json!(lib.manifest.is_some()));
            Ok(Value::Object(out))
        }
        "/api/docs" => {
            let lib = library_from_query(state, qs, None)?;
            let lock = state.lock_for(&lib.id);
            let _guard = lock.lock().unwrap();
            let conn = connect(&lib.db)?;
            let docs = index::list_docs(&conn)?;
            Ok(json!({"ok": true, "library": lib.id, "docs": docs}))
        }
        "/api/doc" => {
            let lib = library_from_query(state, qs, None)?;
            let rel = qs.get("path").map(|s| s.as_str()).unwrap_or("");
            if rel.is_empty() {
                bail!("missing path");
            }
            let lock = state.lock_for(&lib.id);
            let _guard = lock.lock().unwrap();
            let conn = connect(&lib.db)?;
            let Some(doc) = index::get_doc(&conn, rel)? else {
                bail!("document not found");
            };
            let mut out = doc.as_object().cloned().unwrap_or_default();
            out.insert("ok".into(), json!(true));
            out.insert("library".into(), json!(lib.id));
            Ok(Value::Object(out))
        }
        "/api/asset" => {
            let lib = library_from_query(state, qs, None)?;
            let rel = qs.get("path").map(|s| s.as_str()).unwrap_or("");
            if rel.is_empty() {
                bail!("missing path");
            }
            let (mime, bytes) = assets::load_asset(&lib.content, rel).map_err(|e| anyhow!(e))?;
            Ok(json!({
                "ok": true,
                "library": lib.id,
                "path": rel,
                "mime": mime,
                "size": bytes.len(),
                "base64": B64.encode(&bytes)
            }))
        }
        "/api/search" => {
            let lib = library_from_query(state, qs, None)?;
            let q = qs.get("q").map(|s| s.as_str()).unwrap_or("");
            let limit = match qs.get("limit").map(|s| s.as_str()).unwrap_or("10").parse::<i64>() {
                Ok(v) => v,
                Err(_) => bail!("limit/offset must be integers"),
            };
            let offset = match qs.get("offset").map(|s| s.as_str()).unwrap_or("0").parse::<i64>() {
                Ok(v) => v,
                Err(_) => bail!("limit/offset must be integers"),
            };
            let lock = state.lock_for(&lib.id);
            let _guard = lock.lock().unwrap();
            let conn = connect(&lib.db)?;
            let result = index::search(&conn, q, limit, offset)?;
            let mut out = result.as_object().cloned().unwrap_or_default();
            out.insert("ok".into(), json!(true));
            out.insert("library".into(), json!(lib.id));
            Ok(Value::Object(out))
        }
        _ => bail!("unknown api endpoint"),
    }
}

fn api_update(state: &AppState, qs: &HashMap<String, String>, body: Option<&Value>) -> Result<Value> {
    let lib = library_from_query(state, qs, body)?;
    let Some(manifest) = lib.manifest.clone() else {
        bail!(
            "数据库「{}」未配置更新源：请在左侧「管理数据库」中填写该库的 manifest 路径或 URL",
            lib.name
        );
    };
    let lock = state.lock_for(&lib.id);
    let _guard = lock.lock().unwrap();
    let mut result = match sync::sync_manifest(&manifest, &lib.content, false, Some(&lib.db)) {
        Ok(v) => v,
        Err(e) => bail!("更新失败：{e}"),
    };
    let index_installed = result
        .get("indexInstalled")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let client_imports = crate::gdocs::has_client_imports(&lib.content);
    let index_info = if index_installed && !client_imports {
        let conn = connect(&lib.db)?;
        let st = index::status(&conn)?;
        json!({
            "source": "prebuilt",
            "added": 0,
            "updated": 0,
            "removed": 0,
            "docs": st.docs,
            "sections": st.sections,
            "ms": 0
        })
    } else {
        reindex_library_inner(&lib)?
    };
    if let Some(map) = result.as_object_mut() {
        map.insert("index".into(), index_info);
        if !map.contains_key("contentVersion") {
            map.insert(
                "contentVersion".into(),
                sync::current_version(&lib.content).map(|v| json!(v)).unwrap_or(Value::Null),
            );
        }
        map.insert("libraryId".into(), json!(lib.id));
        map.insert("libraryName".into(), json!(lib.name));
    }
    Ok(result)
}

fn api_post(state: &AppState, path: &str, qs: &HashMap<String, String>, body: Option<&Value>) -> Result<Value> {
    match path {
        "/api/libraries" => {
            let payload = match body {
                Some(v) if v.is_object() => v.clone(),
                _ => json!({}),
            };
            let summary = create_library(state, &payload)?;
            Ok(json!({"ok": true, "library": summary}))
        }
        "/api/libraries/update" => {
            let summary = update_library(state, qs, body)?;
            Ok(json!({"ok": true, "library": summary}))
        }
        "/api/libraries/delete" => delete_library(state, qs, body),
        "/api/update" => api_update(state, qs, body),
        "/api/import/gdocs" => {
            let lib = library_from_query(state, qs, body)?;
            let payload = match body {
                Some(v) if v.is_object() => v.clone(),
                _ => json!({}),
            };
            let lock = state.lock_for(&lib.id);
            let _guard = lock.lock().unwrap();
            let mut result = crate::gdocs::import_from_payload(&lib.content, &payload)?;
            let info = reindex_library_inner(&lib)?;
            if let Some(map) = result.as_object_mut() {
                map.insert("ok".into(), json!(true));
                map.insert("library".into(), json!(lib.id));
                map.insert("libraryName".into(), json!(lib.name));
                map.insert("index".into(), info);
            }
            Ok(result)
        }
        "/api/reindex" => {
            let lib = library_from_query(state, qs, body)?;
            let info = reindex_library(state, &lib)?;
            Ok(json!({"ok": true, "library": lib.id, "index": info}))
        }
        _ => bail!("unknown api endpoint"),
    }
}

pub fn handle(state: &AppState, method: &str, path: &str, body: Option<Value>) -> Value {
    let (route, query) = match path.split_once('?') {
        Some((p, q)) => (p, q),
        None => (path, ""),
    };
    let qs = parse_query(query);
    let method = method.to_uppercase();
    let result = match method.as_str() {
        "GET" => api_get(state, route, &qs),
        "POST" => api_post(state, route, &qs, body.as_ref()),
        _ => Err(anyhow!("method not allowed")),
    };
    match result {
        Ok(v) => v,
        Err(e) => json!({"ok": false, "error": e.to_string()}),
    }
}

pub fn startup(state: &AppState) {
    match load_libraries(state) {
        Ok(libs) => {
            for lib in libs {
                let _ = fs::create_dir_all(&lib.content);
                if let Err(e) = reindex_library(state, &lib) {
                    eprintln!("[index] {}: {e}", lib.id);
                }
            }
        }
        Err(e) => eprintln!("[config] {e}"),
    }
}