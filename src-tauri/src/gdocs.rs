use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use url::Url;

pub const CLIENT_IMPORTS_FILE: &str = ".client-imports.json";
pub const MAX_DOC_BYTES: usize = 20 * 1024 * 1024;
const DEFAULT_EXPORT_BASE: &str = "https://docs.google.com/document/d";
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 SupportDocs/1.1";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ClientImport {
    pub path: String,
    pub source: String,
    pub source_id: String,
    pub source_url: String,
    pub title: String,
    pub imported_at: String,
}

fn export_base() -> String {
    std::env::var("SUPPORTDOCS_GDOCS_EXPORT_BASE")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_EXPORT_BASE.to_string())
}

/// Extract a Google Docs document id from a share link, Drive link or raw id.
pub fn parse_doc_id(input: &str) -> Result<String> {
    let text = input.trim();
    if text.is_empty() {
        bail!("Google 文档链接不能为空");
    }
    if Regex::new(r"^[A-Za-z0-9_-]{10,200}$").unwrap().is_match(text) {
        return Ok(text.to_string());
    }
    let normalized = if text.starts_with("http://") || text.starts_with("https://") {
        text.to_string()
    } else if text.starts_with("docs.google.com/") || text.starts_with("drive.google.com/") {
        format!("https://{text}")
    } else {
        bail!("无法从链接中识别 Google 文档 ID：请粘贴类似 https://docs.google.com/document/d/<ID>/edit 的分享链接");
    };
    let url = Url::parse(&normalized)
        .map_err(|_| anyhow!("无法解析 Google 文档链接：请粘贴完整的分享链接"))?;
    let host = url.host_str().unwrap_or("").to_lowercase();
    let path = url.path();
    if host == "docs.google.com" {
        if path.contains("/document/d/e/") {
            bail!("不支持已发布到 Web 的 Google 文档链接（/document/d/e/...），请使用分享链接：https://docs.google.com/document/d/<文档ID>/edit");
        }
        let re = Regex::new(r"^/document/(?:u/\d+/)?(?:a/[^/]+/)?d/([A-Za-z0-9_-]{10,})").unwrap();
        if let Some(caps) = re.captures(path) {
            return Ok(caps[1].to_string());
        }
        bail!("无法从链接中识别 Google 文档 ID：请使用 https://docs.google.com/document/d/<文档ID>/edit 形式的链接");
    }
    if host == "drive.google.com" {
        let re = Regex::new(r"^/file/d/([A-Za-z0-9_-]{10,})").unwrap();
        if let Some(caps) = re.captures(path) {
            return Ok(caps[1].to_string());
        }
        if path == "/open" {
            if let Some(id) = url
                .query_pairs()
                .find(|(k, _)| k == "id")
                .map(|(_, v)| v.to_string())
                .filter(|v| Regex::new(r"^[A-Za-z0-9_-]{10,200}$").unwrap().is_match(&v))
            {
                return Ok(id);
            }
        }
        bail!("无法从 Google Drive 链接中识别文档 ID：请使用 Google 文档的分享链接");
    }
    bail!("链接不是 Google 文档链接：仅支持 docs.google.com/document/d/... 分享链接");
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push(((hi << 4) | lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn filename_from_disposition(header: &str) -> Option<String> {
    for part in header.split(';').skip(1) {
        let part = part.trim();
        let lower = part.to_lowercase();
        if lower.starts_with("filename*=") {
            let raw = part[10..].trim().trim_matches('"');
            let encoded = raw.split_once("''").map(|(_, v)| v).unwrap_or(raw);
            let name = percent_decode(encoded);
            if !name.trim().is_empty() {
                return Some(name);
            }
        }
    }
    for part in header.split(';').skip(1) {
        let part = part.trim();
        let lower = part.to_lowercase();
        if lower.starts_with("filename=") {
            let name = part[9..].trim().trim_matches('"').trim_matches('\'');
            if !name.is_empty() {
                return Some(percent_decode(name));
            }
        }
    }
    None
}

fn strip_md_extension(name: &str) -> String {
    let trimmed = name.trim();
    let lower = trimmed.to_lowercase();
    if let Some(stem) = lower.strip_suffix(".markdown").or_else(|| lower.strip_suffix(".md")) {
        return trimmed[..stem.len()].trim().to_string();
    }
    trimmed.to_string()
}

fn strip_inline_title(md: &str) -> String {
    let escaped = Regex::new(r"\\([\\`*_{}\[\]()#+\-.!])").unwrap();
    let mut text = escaped.replace_all(md, "$1").to_string();
    for token in ["**", "__", "~~", "`"] {
        text = text.replace(token, "");
    }
    let ws = Regex::new(r"\s+").unwrap();
    ws.replace_all(text.trim(), " ").trim().to_string()
}

fn title_from_markdown(markdown: &str) -> Option<String> {
    let re = Regex::new(r"(?m)^\s{0,3}#{1,3}\s+(.+?)\s*#*\s*$").unwrap();
    for caps in re.captures_iter(markdown) {
        let title = strip_inline_title(&caps[1]);
        if !title.is_empty() {
            return Some(title);
        }
    }
    None
}

/// Google's Markdown export embeds images as base64 data URIs in reference
/// definitions. Drop those payloads and keep a readable placeholder so the
/// imported document stays small and searchable.
pub fn sanitize_google_markdown(raw: &str) -> String {
    let text = raw.strip_prefix('\u{feff}').unwrap_or(raw).replace("\r\n", "\n").replace('\r', "\n");
    let def_re = Regex::new(r"^\s*\[([^\]]+)\]:\s*<?data:image/").unwrap();
    let mut definitions: HashSet<String> = HashSet::new();
    let mut kept: Vec<&str> = Vec::new();
    for line in text.split('\n') {
        if let Some(caps) = def_re.captures(line) {
            definitions.insert(caps[1].to_string());
            continue;
        }
        kept.push(line);
    }
    let mut out: Vec<String> = Vec::with_capacity(kept.len());
    let ref_re = Regex::new(r"!\[[^\]]*\]\[([^\]]+)\]").unwrap();
    let inline_data = Regex::new(r"!\[[^\]]*\]\(<?data:image/[^)]*\)").unwrap();
    let html_data = Regex::new(r"<data:image/[^>]*>").unwrap();
    for line in kept {
        let mut line = line.to_string();
        if !definitions.is_empty() {
            line = ref_re
                .replace_all(&line, |caps: &regex::Captures| {
                    if definitions.contains(&caps[1]) {
                        "*[图片]*".to_string()
                    } else {
                        caps[0].to_string()
                    }
                })
                .to_string();
        }
        line = inline_data.replace_all(&line, "*[图片]*").to_string();
        line = html_data.replace_all(&line, "*[图片]*").to_string();
        out.push(line);
    }
    let joined = out.join("\n");
    let blank = Regex::new(r"\n{3,}").unwrap();
    blank.replace_all(joined.trim(), "\n\n").trim().to_string()
}

pub fn extract_title(markdown: &str, disposition: Option<&str>, doc_id: &str) -> String {
    if let Some(raw) = disposition.and_then(filename_from_disposition) {
        let title = strip_md_extension(&raw);
        let cleaned = strip_inline_title(&title);
        if !cleaned.is_empty() {
            return truncate_chars(&cleaned, 120);
        }
    }
    if let Some(title) = title_from_markdown(markdown) {
        return truncate_chars(&title, 120);
    }
    format!("Google 文档-{}", &doc_id[..doc_id.len().min(8)])
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    text.chars().take(max).collect::<String>().trim_end().to_string()
}

fn sanitize_filename(name: &str, fallback: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() {
            continue;
        }
        if c.is_whitespace() {
            if !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
    }
    let mut cleaned = out.trim().trim_matches('.').trim().to_string();
    cleaned = truncate_chars(&cleaned, 80).trim().trim_matches('.').trim().to_string();
    if cleaned.is_empty() {
        cleaned = fallback.to_string();
    }
    let reserved = ["con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9"];
    if reserved.contains(&cleaned.to_lowercase().as_str()) {
        cleaned.push_str("-doc");
    }
    cleaned
}

fn sanitize_category(input: &str) -> Option<String> {
    let normalized = input.trim().replace('\\', "/");
    if normalized.is_empty() {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    for part in normalized.split('/') {
        let p = part.trim();
        if p.is_empty() || p == "." || p == ".." {
            if p == ".." {
                return None;
            }
            continue;
        }
        let cleaned = sanitize_filename(p, "");
        if cleaned.is_empty() {
            continue;
        }
        parts.push(truncate_chars(&cleaned, 40));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

fn rel_to_path(rel: &str) -> PathBuf {
    let mut pb = PathBuf::new();
    for part in rel.split('/') {
        if !part.is_empty() {
            pb.push(part);
        }
    }
    pb
}

pub fn normalize_rel_path(input: &str) -> Result<String> {
    let raw = input.trim().replace('\\', "/");
    if raw.is_empty() {
        bail!("导入路径不能为空");
    }
    if raw.starts_with('/') {
        bail!("导入路径必须是数据库内的相对路径");
    }
    let mut parts: Vec<String> = Vec::new();
    for part in raw.split('/') {
        let p = part.trim();
        if p.is_empty() || p == "." {
            continue;
        }
        if p == ".." || p.contains(':') || p.chars().any(|c| c.is_control() || matches!(c, '*' | '?' | '"' | '<' | '>' | '|')) {
            bail!("非法导入路径：{input}");
        }
        parts.push(p.to_string());
    }
    if parts.is_empty() {
        bail!("导入路径不能为空");
    }
    let last = parts.last_mut().unwrap();
    let lower = last.to_lowercase();
    if !lower.ends_with(".md") && !lower.ends_with(".markdown") {
        if last.contains('.') {
            bail!("导入路径必须是 Markdown 文件（.md）");
        }
        last.push_str(".md");
    }
    Ok(parts.join("/"))
}

fn unique_path(content_dir: &Path, base_rel: &str) -> String {
    if !content_dir.join(rel_to_path(base_rel)).exists() {
        return base_rel.to_string();
    }
    let (stem, ext) = match base_rel.rsplit_once('.') {
        Some((s, e)) => (s, format!(".{e}")),
        None => (base_rel, String::new()),
    };
    for n in 2..=9999 {
        let candidate = format!("{stem}-{n}{ext}");
        if !content_dir.join(rel_to_path(&candidate)).exists() {
            return candidate;
        }
    }
    format!("{stem}-{}{ext}", utc_now_compact())
}

pub fn load_client_imports(content_dir: &Path) -> Vec<ClientImport> {
    let path = content_dir.join(CLIENT_IMPORTS_FILE);
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let Ok(value) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let Some(arr) = value.get("imports").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        if let Ok(entry) = serde_json::from_value::<ClientImport>(item.clone()) {
            if !entry.path.trim().is_empty() && !entry.source_id.trim().is_empty() {
                out.push(entry);
            }
        }
    }
    out
}

pub fn has_client_imports(content_dir: &Path) -> bool {
    !load_client_imports(content_dir).is_empty()
}

fn save_client_imports(content_dir: &Path, imports: &[ClientImport]) -> Result<()> {
    let path = content_dir.join(CLIENT_IMPORTS_FILE);
    if imports.is_empty() {
        if path.exists() {
            let _ = fs::remove_file(path);
        }
        return Ok(());
    }
    fs::create_dir_all(content_dir)?;
    let payload = serde_json::to_string_pretty(&json!({"imports": imports}))? + "\n";
    let tmp = content_dir.join(format!(
        "{CLIENT_IMPORTS_FILE}.tmp-{}",
        std::process::id()
    ));
    fs::write(&tmp, payload.as_bytes())?;
    fs::rename(&tmp, &path)?;
    Ok(())
}

/// Keep client-imported Markdown files when a manifest update replaces the
/// content directory. Entries that collide with manifest-owned files are dropped.
pub fn preserve_client_imports(
    old_content: &Path,
    new_content: &Path,
    manifest_paths: &HashSet<String>,
) -> Result<()> {
    let imports = load_client_imports(old_content);
    if imports.is_empty() {
        return Ok(());
    }
    let mut kept: Vec<ClientImport> = Vec::new();
    for mut entry in imports {
        let Ok(rel) = normalize_rel_path(&entry.path) else {
            continue;
        };
        if manifest_paths.contains(&rel) {
            continue;
        }
        let src = old_content.join(rel_to_path(&rel));
        if !src.is_file() {
            continue;
        }
        let dst = new_content.join(rel_to_path(&rel));
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&src, &dst)
            .with_context(|| format!("保留本地导入文档失败：{}", entry.path))?;
        entry.path = rel;
        kept.push(entry);
    }
    if !kept.is_empty() {
        save_client_imports(new_content, &kept)?;
    }
    Ok(())
}

fn compose_document(meta: &[(String, String)], body: &str) -> String {
    let mut lines: Vec<String> = vec!["---".to_string()];
    for (key, val) in meta {
        let trimmed = val.trim();
        if trimmed.is_empty() {
            continue;
        }
        let quoted = serde_json::to_string(trimmed).unwrap_or_else(|_| "\"\"".to_string());
        lines.push(format!("{key}: {quoted}"));
    }
    lines.push("---".to_string());
    lines.push(String::new());
    lines.push(body.trim().to_string());
    lines.push(String::new());
    lines.join("\n")
}

fn utc_now_compact() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0) as i64;
    secs.to_string()
}

fn today_string() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86400);
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

struct FetchedDoc {
    markdown: String,
    title_hint: Option<String>,
}

fn fetch_markdown(doc_id: &str, base: &str) -> Result<FetchedDoc> {
    let url = format!("{base}/{doc_id}/export?format=md");
    let is_local = base.starts_with("http://127.0.0.1")
        || base.starts_with("http://localhost")
        || base.starts_with("http://[::1]");
    let mut builder = reqwest::blocking::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(45))
        .redirect(reqwest::redirect::Policy::limited(10));
    if is_local {
        builder = builder.no_proxy();
    }
    let client = builder.build().context("无法创建网络请求客户端")?;
    let mut resp = client
        .get(&url)
        .header(reqwest::header::ACCEPT, "text/markdown, text/plain;q=0.9, */*;q=0.5")
        .send()
        .map_err(|e| anyhow!("无法连接 Google 文档服务，请检查网络后重试（{e}）"))?;

    let status = resp.status().as_u16();
    let final_url = resp.url().clone();
    let final_host = final_url.host_str().unwrap_or("").to_lowercase();
    let final_path = final_url.path().to_lowercase();
    if final_host.ends_with("accounts.google.com")
        || (final_host.ends_with("google.com") && (final_path.contains("servicelogin") || final_path.contains("/signin")))
    {
        bail!("无法导出该 Google 文档：它可能未设置为「知道链接的任何人可查看」，或需要登录访问");
    }
    if !(200..300).contains(&status) {
        let msg = match status {
            401 | 403 => format!("无法访问该 Google 文档（HTTP {status}）：请确认文档已设置为「知道链接的任何人可查看」"),
            404 => "找不到该 Google 文档（HTTP 404）：请检查链接是否正确，或文档已被删除".to_string(),
            429 => "Google 暂时限制了请求频率（HTTP 429），请稍后重试".to_string(),
            500..=599 => format!("Google 文档服务暂时不可用（HTTP {status}），请稍后重试"),
            _ => format!("Google 文档导出失败（HTTP {status}）"),
        };
        bail!("{msg}");
    }

    let ctype = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();
    if ctype.contains("text/html") || ctype.contains("application/xhtml") {
        bail!("无法导出该 Google 文档：它可能未设置为「知道链接的任何人可查看」，或需要登录访问");
    }
    let disposition = resp
        .headers()
        .get(reqwest::header::CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    if let Some(len) = resp.content_length() {
        if len as usize > MAX_DOC_BYTES {
            bail!("文档过大（导出内容超过 20 MB），无法导入");
        }
    }
    let mut bytes: Vec<u8> = Vec::new();
    let mut buf = [0u8; 16384];
    loop {
        let n = resp
            .read(&mut buf)
            .map_err(|e| anyhow!("读取 Google 文档内容失败：{e}"))?;
        if n == 0 {
            break;
        }
        if bytes.len() + n > MAX_DOC_BYTES {
            bail!("文档过大（导出内容超过 20 MB），无法导入");
        }
        bytes.extend_from_slice(&buf[..n]);
    }
    let raw = String::from_utf8_lossy(&bytes).to_string();
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let head = raw.trim_start().chars().take(64).collect::<String>().to_lowercase();
    if head.starts_with("<!doctype html") || head.starts_with("<html") {
        bail!("无法导出该 Google 文档：它可能未设置为「知道链接的任何人可查看」，或需要登录访问");
    }
    Ok(FetchedDoc {
        markdown: raw.to_string(),
        title_hint: disposition,
    })
}

fn build_import_result(
    content_dir: &Path,
    payload: &Value,
    doc_id: &str,
    fetched: FetchedDoc,
) -> Result<Value> {
    let markdown = sanitize_google_markdown(&fetched.markdown);
    if markdown.trim().is_empty() {
        bail!("Google 文档内容为空，或无法解析导出内容");
    }
    let fetched_title = extract_title(&markdown, fetched.title_hint.as_deref(), doc_id);
    let custom_title = payload
        .get("title")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let title = if custom_title.is_empty() {
        fetched_title
    } else {
        truncate_chars(&custom_title.replace(['\r', '\n'], " "), 120)
    };
    if title.trim().is_empty() {
        bail!("文档标题不能为空");
    }
    let source_url = format!("https://docs.google.com/document/d/{doc_id}/edit");

    let mut imports = load_client_imports(content_dir);
    let existing = imports
        .iter()
        .find(|i| i.source == "gdocs" && i.source_id == doc_id)
        .cloned();

    let explicit_path = payload
        .get("path")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(normalize_rel_path)
        .transpose()?;

    let category_input = payload
        .get("category")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    let category_clean = sanitize_category(category_input);

    let path = if let Some(p) = explicit_path {
        let target = content_dir.join(rel_to_path(&p));
        if target.exists() {
            let owned_by_same = existing
                .as_ref()
                .map(|e| normalize_rel_path(&e.path).ok().as_deref() == Some(p.as_str()))
                .unwrap_or(false);
            if !owned_by_same {
                bail!("目标文件已存在：{p}（请更换分类或标题，或修改已有文档）");
            }
        }
        p
    } else if let Some(e) = existing.as_ref() {
        match normalize_rel_path(&e.path) {
            Ok(rel) if content_dir.join(rel_to_path(&rel)).is_file() => rel,
            _ => {
                let cat = category_clean.clone().unwrap_or_else(|| "导入".to_string());
                let base = format!("{cat}/{}.md", sanitize_filename(&title, &format!("Google文档-{}", &doc_id[..doc_id.len().min(8)])));
                unique_path(content_dir, &base)
            }
        }
    } else {
        let cat = category_clean.clone().unwrap_or_else(|| "导入".to_string());
        let base = format!("{cat}/{}.md", sanitize_filename(&title, &format!("Google文档-{}", &doc_id[..doc_id.len().min(8)])));
        unique_path(content_dir, &base)
    };

    let category = if let Some(cat) = category_clean {
        cat
    } else if let Some((parent, _)) = path.rsplit_once('/') {
        sanitize_category(parent).unwrap_or_else(|| "导入".to_string())
    } else {
        "导入".to_string()
    };

    let description = "Google 文档 · 客户端抓取导入".to_string();
    let meta = vec![
        ("title".to_string(), title.clone()),
        ("category".to_string(), category.clone()),
        ("description".to_string(), description.clone()),
        ("updated".to_string(), today_string()),
        ("source".to_string(), "gdocs".to_string()),
        ("source_id".to_string(), doc_id.to_string()),
        ("source_url".to_string(), source_url.clone()),
    ];
    let document = compose_document(&meta, &markdown);
    let target = content_dir.join(rel_to_path(&path));
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("无法创建导入目录：{}", parent.display()))?;
    }
    let tmp = target.with_file_name(format!(
        "{}.tmp-{}",
        target.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "doc.md".into()),
        std::process::id()
    ));
    fs::write(&tmp, document.as_bytes()).with_context(|| "写入导入文档失败")?;
    fs::rename(&tmp, &target).with_context(|| format!("保存导入文档失败：{path}"))?;

    let old_path = existing.as_ref().map(|e| e.path.clone());
    imports.retain(|i| !(i.source == "gdocs" && i.source_id == doc_id));
    let entry = ClientImport {
        path: path.clone(),
        source: "gdocs".to_string(),
        source_id: doc_id.to_string(),
        source_url: source_url.clone(),
        title: title.clone(),
        imported_at: today_string(),
    };
    imports.push(entry.clone());
    save_client_imports(content_dir, &imports)?;

    if let Some(old) = old_path {
        if let Ok(old_rel) = normalize_rel_path(&old) {
            if old_rel != path && !imports.iter().any(|i| i.path == old_rel) {
                let old_file = content_dir.join(rel_to_path(&old_rel));
                if old_file.is_file() && old_file.starts_with(content_dir) {
                    let _ = fs::remove_file(old_file);
                }
            }
        }
    }

    Ok(json!({
        "ok": true,
        "updated": existing.is_some(),
        "doc": {
            "path": path,
            "title": title,
            "category": category,
            "description": description,
            "source": "gdocs",
            "sourceId": doc_id,
            "sourceUrl": source_url,
        }
    }))
}

/// Fetch a public Google Document and store it as Markdown under content_dir.
pub fn import_from_payload(content_dir: &Path, payload: &Value) -> Result<Value> {
    let Some(obj) = payload.as_object() else {
        bail!("请求体必须是 JSON 对象");
    };
    let raw_url = obj
        .get("url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    let doc_id = parse_doc_id(raw_url)?;
    let base = export_base();
    let fetched = fetch_markdown(&doc_id, &base)?;
    build_import_result(content_dir, payload, &doc_id, fetched)
}

/// Test helper: build an import result from already-downloaded Markdown.
pub fn import_from_markdown_for_test(
    content_dir: &Path,
    payload: &Value,
    doc_id: &str,
    markdown: &str,
    title_hint: Option<&str>,
) -> Result<Value> {
    build_import_result(
        content_dir,
        payload,
        doc_id,
        FetchedDoc {
            markdown: markdown.to_string(),
            title_hint: title_hint.map(|s| s.to_string()),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_google_doc_links() {
        let id = "1Qutrs_d25LuUioopq2VFUV6iJe2GNYxSxrUJeZeXovM";
        assert_eq!(parse_doc_id(id).unwrap(), id);
        assert_eq!(
            parse_doc_id(&format!("https://docs.google.com/document/d/{id}/edit?usp=sharing")).unwrap(),
            id
        );
        assert_eq!(
            parse_doc_id(&format!("https://docs.google.com/document/u/0/d/{id}/view")).unwrap(),
            id
        );
        assert_eq!(
            parse_doc_id(&format!("docs.google.com/document/d/{id}/edit")).unwrap(),
            id
        );
        assert_eq!(
            parse_doc_id(&format!("https://drive.google.com/file/d/{id}/view?usp=sharing")).unwrap(),
            id
        );
        assert_eq!(
            parse_doc_id(&format!("https://drive.google.com/open?id={id}")).unwrap(),
            id
        );
        assert!(parse_doc_id("https://docs.google.com/document/d/e/2PACX-1vPub/pub").is_err());
        assert!(parse_doc_id("https://example.com/document/d/abcdefghijklmnop").is_err());
        assert!(parse_doc_id("").is_err());
    }

    #[test]
    fn sanitizes_markdown_and_images() {
        let raw = "\u{feff}\r\n  \t\r\n# **标题**\r\n\r\n![][image1] 正文 [链接](https://example.com)\r\n\r\n[image1]: <data:image/png;base64,AAAA>\r\n[image2]: <data:image/png;base64,BBBB>\r\n";
        let cleaned = sanitize_google_markdown(raw);
        assert!(!cleaned.contains("data:image"));
        assert!(!cleaned.contains("image1"));
        assert!(cleaned.contains("*[图片]* 正文 [链接](https://example.com)"));
        assert!(cleaned.starts_with("# **标题**"));
        let title = extract_title(&cleaned, None, "1234567890abcdef");
        assert_eq!(title, "标题");
        let title2 = extract_title(&cleaned, Some("attachment; filename*=UTF-8''%E6%B5%8B%E8%AF%95%E6%96%87%E6%A1%A3.md"), "1234567890abcdef");
        assert_eq!(title2, "测试文档");
    }

    #[test]
    fn normalizes_paths_and_categories() {
        assert_eq!(normalize_rel_path("入门\\新文档").unwrap(), "入门/新文档.md");
        assert_eq!(normalize_rel_path("a/b.md").unwrap(), "a/b.md");
        assert!(normalize_rel_path("../evil.md").is_err());
        assert!(normalize_rel_path("/abs.md").is_err());
        assert!(normalize_rel_path("a/b.txt").is_err());
        assert_eq!(sanitize_category("我的/文档").as_deref(), Some("我的/文档"));
        assert_eq!(sanitize_category(".."), None);
        assert_eq!(sanitize_filename("a:b*c?.md", "fallback"), "abc.md");
    }
}

