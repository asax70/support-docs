use std::fs;
use std::path::Path;

pub const MAX_ASSET_BYTES: u64 = 25 * 1024 * 1024;

pub fn image_mime(path: &str) -> Option<&'static str> {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".png") {
        Some("image/png")
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        Some("image/jpeg")
    } else if lower.ends_with(".gif") {
        Some("image/gif")
    } else if lower.ends_with(".webp") {
        Some("image/webp")
    } else if lower.ends_with(".svg") {
        Some("image/svg+xml")
    } else if lower.ends_with(".bmp") {
        Some("image/bmp")
    } else if lower.ends_with(".ico") {
        Some("image/x-icon")
    } else if lower.ends_with(".avif") {
        Some("image/avif")
    } else {
        None
    }
}

fn has_scheme(url: &str) -> bool {
    let bytes = url.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let first = bytes[0] as char;
    if !first.is_ascii_alphabetic() {
        return false;
    }
    for &b in &bytes[1..] {
        let c = b as char;
        if c == ':' {
            return true;
        }
        if !(c.is_ascii_alphanumeric() || c == '+' || c == '.' || c == '-') {
            return false;
        }
    }
    false
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(v) = u8::from_str_radix(hex, 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn strip_query_fragment(url: &str) -> &str {
    let end = url.find(|c| c == '?' || c == '#').unwrap_or(url.len());
    &url[..end]
}

pub fn normalize_relative(doc_path: &str, raw_url: &str) -> Option<String> {
    let url = raw_url.trim();
    if url.is_empty() || url.starts_with("//") || has_scheme(url) {
        return None;
    }
    let url = strip_query_fragment(url);
    let decoded = percent_decode(url);
    let decoded = decoded.trim();
    if decoded.is_empty() {
        return None;
    }
    let replaced = decoded.replace('\\', "/");
    let mut segments: Vec<String> = Vec::new();
    let (base_owned, rel_part) = if let Some(stripped) = replaced.strip_prefix('/') {
        (String::new(), stripped.to_string())
    } else {
        let d = doc_path.replace('\\', "/");
        let base = d.rsplit_once('/').map(|(b, _)| b.to_string()).unwrap_or_default();
        (base, replaced.clone())
    };
    for seg in base_owned.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            segments.pop()?;
        } else {
            segments.push(seg.to_string());
        }
    }
    for seg in rel_part.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            segments.pop()?;
        } else {
            segments.push(seg.to_string());
        }
    }
    if segments.is_empty() {
        return None;
    }
    if segments.iter().any(|s| s.starts_with('.')) {
        return None;
    }
    Some(segments.join("/"))
}

pub fn normalize_image_path(doc_path: &str, raw_url: &str) -> Option<String> {
    let rel = normalize_relative(doc_path, raw_url)?;
    image_mime(&rel)?;
    Some(rel)
}

pub fn normalize_doc_link_path(doc_path: &str, raw_url: &str) -> Option<(String, String)> {
    let url = raw_url.trim();
    if url.is_empty() {
        return None;
    }
    let (base, fragment) = match url.split_once('#') {
        Some((b, f)) => (b, f),
        None => (url, ""),
    };
    let rel = normalize_relative(doc_path, base)?;
    let lower = rel.to_ascii_lowercase();
    if !(lower.ends_with(".md") || lower.ends_with(".markdown")) {
        return None;
    }
    Some((rel, percent_decode(fragment).trim().to_string()))
}

pub fn is_external_image_url(url: &str) -> bool {
    let u = url.trim();
    if u.starts_with("//") {
        return true;
    }
    let lower = u.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

pub fn is_safe_data_image(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    if !lower.starts_with("data:image/") {
        return false;
    }
    let Some(rest) = lower.strip_prefix("data:image/") else {
        return false;
    };
    let Some((mime, b64)) = rest.split_once(';') else {
        return false;
    };
    if !b64.starts_with("base64,") {
        return false;
    }
    matches!(
        mime,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg+xml" | "bmp" | "avif"
    )
}

pub fn load_asset(content_dir: &Path, rel: &str) -> Result<(String, Vec<u8>), String> {
    let raw = rel.trim().replace('\\', "/");
    if raw.is_empty() || raw.starts_with('/') || raw.starts_with("//") {
        return Err("资源路径无效".to_string());
    }
    // Reuse the same normalizer with an empty document path, which also rejects
    // empty/`.`/`..` segments and dotfiles.
    let norm = normalize_relative("", &raw).ok_or_else(|| "资源路径无效".to_string())?;
    let mime = image_mime(&norm).ok_or_else(|| "不支持的资源类型（仅支持图片）".to_string())?;
    let root = content_dir
        .canonicalize()
        .map_err(|e| format!("资源目录不可用：{e}"))?;
    let full = root.join(Path::new(&norm));
    let resolved = full
        .canonicalize()
        .map_err(|_| "资源不存在".to_string())?;
    if !resolved.starts_with(&root) {
        return Err("资源路径越界".to_string());
    }
    let meta = fs::metadata(&resolved).map_err(|_| "资源不存在".to_string())?;
    if !meta.is_file() {
        return Err("资源不存在".to_string());
    }
    if meta.len() > MAX_ASSET_BYTES {
        return Err(format!(
            "资源过大（上限 {} MB）",
            MAX_ASSET_BYTES / (1024 * 1024)
        ));
    }
    let bytes = fs::read(&resolved).map_err(|e| format!("读取资源失败：{e}"))?;
    Ok((mime.to_string(), bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn resolves_relative_and_rejects_escapes() {
        assert_eq!(
            normalize_image_path("guide/intro.md", "../assets/logo.png").as_deref(),
            Some("assets/logo.png")
        );
        assert_eq!(
            normalize_image_path("guide/intro.md", "./img/a%20b.PNG").as_deref(),
            Some("guide/img/a b.PNG")
        );
        assert_eq!(normalize_image_path("intro.md", "../../secret.png"), None);
        assert_eq!(normalize_image_path("intro.md", ".hidden/a.png"), None);
        assert_eq!(normalize_image_path("intro.md", "https://example.com/a.png"), None);
        assert_eq!(normalize_doc_link_path("a/b.md", "../c.md#part"), Some(("c.md".into(), "part".into())));
    }

    #[test]
    fn loads_only_image_assets_inside_root() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("supportdocs-assets-{}-{nanos}", std::process::id()));
        let content = root.join("content");
        fs::create_dir_all(content.join("assets")).unwrap();
        fs::write(content.join("assets/logo.svg"), b"<svg xmlns='http://www.w3.org/2000/svg'/>").unwrap();
        fs::write(content.join("secret.txt"), b"secret").unwrap();
        let (mime, bytes) = load_asset(&content, "assets/logo.svg").unwrap();
        assert_eq!(mime, "image/svg+xml");
        assert!(bytes.starts_with(b"<svg"));
        assert!(load_asset(&content, "../secret.txt").is_err());
        assert!(load_asset(&content, "secret.txt").is_err());
        assert!(load_asset(&content, "assets/missing.png").is_err());
        let _ = fs::remove_dir_all(&root);
    }
}