use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use fancy_regex::Regex as FancyRegex;
use regex::Regex;

use crate::tokenizer::{is_cjk, tokenize, tokens_to_text};

const CJK_RANGE: &str = "\u{3400}-\u{4dbf}\u{4e00}-\u{9fff}\u{f900}-\u{faff}";

static FRONTMATTER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)\A---\s*\n(.*?)\n---\s*\n?").unwrap());
static HEADING_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(#{1,6})\s+(.*?)\s*#*\s*$").unwrap());
static FENCE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(```|~~~)").unwrap());
static INLINE_CODE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`]+)`").unwrap());
const DEST_PART: &str =
    r#"((?:[^()\s]|\([^()]*\))+(?:\s+(?:"[^"]*"|'[^']*'))?)"#;
static IMAGE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"!\[([^\]]*)\]\({DEST_PART}\)")).unwrap());
static LINK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"\[([^\]]+)\]\({DEST_PART}\)")).unwrap());
static HTML_TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
static BOLD_RE: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"(\*\*|__)(.+?)\1").unwrap());
static ITALIC_RE: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?<![*\w])\*(?!\s)(.+?)(?<!\s)\*(?![*\w])").unwrap());
static STRIKE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"~~(.+?)~~").unwrap());
static ESCAPE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\\([\\`*_{}\[\]()#+\-.!|>~])").unwrap());
static AUTOLINK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<(https?://[^>\s]+)>").unwrap());
static PLACEHOLDER_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x00(\d+)\x00").unwrap());
static CALLOUT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\[!(NOTE|TIP|IMPORTANT|WARNING|CAUTION|INFO)\]\s*(.*)$").unwrap()
});
static FOOTNOTE_DEF_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*\[\^([^\]]+)\]:\s*(.*)$").unwrap());
static FOOTNOTE_REF_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[\^([^\]\s]+)\]").unwrap());
static FOOTNOTE_MARK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x02fn(\d+)\x03").unwrap());

static TABLE_SEP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*\|?\s*:?-{2,}:?\s*(\|\s*:?-{2,}:?\s*)+\|?\s*$").unwrap()
});
static HEADING_PREFIX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s{0,3}#{1,6}\s+").unwrap());
static QUOTE_PREFIX_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s{0,3}>\s?").unwrap());
static CALLOUT_PREFIX_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*\[!(?:NOTE|TIP|IMPORTANT|WARNING|CAUTION|INFO)\]\s*").unwrap()
});
static FOOTNOTE_DEF_PREFIX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*\[\^[^\]]+\]:\s*").unwrap());
static LIST_PREFIX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:[-*+]|\d+[.)])\s+").unwrap());
static TASK_PREFIX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[[ xX]\]\s+").unwrap());
static LIST_ITEM_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\s*)([-*+]|\d+[.)])\s+(.*)$").unwrap());
static TASK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\[([ xX])\]\s+(.*)$").unwrap());
static WS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

pub fn html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            _ => out.push(c),
        }
    }
    out
}

fn json_value_to_meta_string(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Bool(b) => (if *b { "True" } else { "False" }).to_string(),
        serde_json::Value::Null => "None".to_string(),
        other => other.to_string(),
    }
}

pub fn parse_frontmatter(raw: &str) -> (HashMap<String, String>, String) {
    let Some(caps) = FRONTMATTER_RE.captures(raw) else {
        return (HashMap::new(), raw.to_string());
    };
    let Some(inner) = caps.get(1) else {
        return (HashMap::new(), raw.to_string());
    };
    let mut meta = HashMap::new();
    for line in inner.as_str().lines() {
        if !line.contains(':') || line.trim_start().starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let key = k.trim().to_string();
        let raw_val = v.trim();
        let val = if raw_val.len() >= 2 && raw_val.starts_with('"') && raw_val.ends_with('"') {
            match serde_json::from_str::<serde_json::Value>(raw_val) {
                Ok(v) => json_value_to_meta_string(&v),
                Err(_) => raw_val[1..raw_val.len() - 1].to_string(),
            }
        } else if raw_val.len() >= 2 && raw_val.starts_with('\'') && raw_val.ends_with('\'') {
            raw_val[1..raw_val.len() - 1].replace("''", "'")
        } else {
            raw_val.to_string()
        };
        meta.insert(key, val);
    }
    let body = raw[caps.get(0).unwrap().end()..].to_string();
    (meta, body)
}

fn unescape_md(text: &str) -> String {
    ESCAPE_RE
        .replace_all(text, |c: &regex::Captures| {
            c.get(1).map(|m| m.as_str()).unwrap_or("").to_string()
        })
        .to_string()
}

pub fn strip_inline_markdown(text: &str) -> String {
    let t = IMAGE_RE.replace_all(text, |c: &regex::Captures| {
        c.get(1).map(|m| m.as_str()).unwrap_or("").to_string()
    });
    let t = LINK_RE.replace_all(&t, |c: &regex::Captures| {
        c.get(1).map(|m| m.as_str()).unwrap_or("").to_string()
    });
    let t = INLINE_CODE_RE.replace_all(&t, |c: &regex::Captures| {
        c.get(1).map(|m| m.as_str()).unwrap_or("").to_string()
    });
    let t = BOLD_RE
        .replace_all(&t, |c: &fancy_regex::Captures| {
            c.get(2).map(|m| m.as_str()).unwrap_or("").to_string()
        })
        .to_string();
    let t = STRIKE_RE.replace_all(&t, |c: &regex::Captures| {
        c.get(1).map(|m| m.as_str()).unwrap_or("").to_string()
    });
    let t = ITALIC_RE
        .replace_all(&t, |c: &fancy_regex::Captures| {
            c.get(1).map(|m| m.as_str()).unwrap_or("").to_string()
        })
        .to_string();
    let t = HTML_TAG_RE.replace_all(&t, "").to_string();
    unescape_md(&t)
}

fn is_table_separator(line: &str) -> bool {
    TABLE_SEP_RE.is_match(line)
}

pub fn markdown_to_plain(md: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut in_fence = false;
    for line in md.lines() {
        if FENCE_RE.is_match(line) {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            out.push(line.to_string());
            continue;
        }
        if is_table_separator(line) {
            continue;
        }
        let line = HEADING_PREFIX_RE.replace(line, "").to_string();
        let line = QUOTE_PREFIX_RE.replace(&line, "").to_string();
        let line = CALLOUT_PREFIX_RE.replace(&line, "").to_string();
        let line = FOOTNOTE_DEF_PREFIX_RE.replace(&line, "").to_string();
        let line = LIST_PREFIX_RE.replace(&line, "").to_string();
        let line = TASK_PREFIX_RE.replace(&line, "").to_string();
        let line = FOOTNOTE_REF_RE.replace_all(&line, "").to_string();
        let line = line.replace("\\|", "|").replace('|', " ");
        let line = strip_inline_markdown(&line);
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_string());
        }
    }
    let joined = out.join(" ");
    WS_RE.replace_all(&joined, " ").trim().to_string()
}

fn is_slug_allowed(c: char) -> bool {
    c.is_ascii_digit() || c.is_ascii_lowercase() || is_cjk(c)
}

pub fn slugify(heading: &str, ordinal: i64) -> String {
    let s = heading.trim().to_lowercase();
    let mut out = String::new();
    let mut last_dash = false;
    for c in s.chars() {
        if is_slug_allowed(c) {
            out.push(c);
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        format!("s-{ordinal}")
    } else {
        trimmed
    }
}

#[derive(Debug, Clone)]
pub struct Section {
    pub anchor: String,
    pub heading: String,
    pub level: i64,
    pub ordinal: i64,
    pub text: String,
    pub title_tokens: String,
    pub heading_tokens: String,
    pub body_tokens: String,
}

#[derive(Debug, Clone)]
pub struct ParsedDoc {
    pub path: String,
    pub title: String,
    pub description: String,
    pub category: String,
    pub updated: String,
    pub body: String,
    pub sections: Vec<Section>,
}

fn path_stem(path: &str) -> String {
    let last = path.rsplit(|c| c == '/' || c == '\\').next().unwrap_or(path);
    match last.rfind('.') {
        Some(idx) if idx > 0 => last[..idx].to_string(),
        _ => last.to_string(),
    }
}

pub fn parse_document(path: &str, raw: &str) -> ParsedDoc {
    let (meta, body) = parse_frontmatter(raw);
    let mut title = meta.get("title").map(|s| s.trim().to_string()).unwrap_or_default();

    let mut chunks: Vec<(i64, String, Vec<String>)> = vec![(0, String::new(), Vec::new())];
    let mut in_fence = false;
    for line in body.lines() {
        if FENCE_RE.is_match(line) {
            in_fence = !in_fence;
            chunks.last_mut().unwrap().2.push(line.to_string());
            continue;
        }
        if !in_fence {
            if let Some(caps) = HEADING_RE.captures(line) {
                let hashes = caps.get(1).map(|m| m.as_str()).unwrap_or("");
                let level = hashes.len() as i64;
                let text_raw = caps.get(2).map(|m| m.as_str()).unwrap_or("");
                let text = strip_inline_markdown(text_raw).trim().to_string();
                if level == 1 {
                    if title.is_empty() {
                        title = text;
                    }
                    continue;
                }
                if level == 2 || level == 3 {
                    chunks.push((level, text, Vec::new()));
                    continue;
                }
            }
        }
        chunks.last_mut().unwrap().2.push(line.to_string());
    }

    if title.is_empty() {
        title = path_stem(path);
    }

    let mut sections: Vec<Section> = Vec::new();
    let mut used_anchors: HashMap<String, u32> = HashMap::new();
    let mut ordinal: i64 = 0;
    for (level, heading, body_lines) in chunks {
        let raw_md = body_lines.join("\n");
        let raw_md = raw_md.trim().to_string();
        let plain = markdown_to_plain(&raw_md);
        if plain.is_empty() && heading.is_empty() {
            continue;
        }
        let mut anchor = if heading.is_empty() {
            String::new()
        } else {
            slugify(&heading, ordinal)
        };
        if !anchor.is_empty() {
            let n = *used_anchors.get(&anchor).unwrap_or(&0);
            used_anchors.insert(anchor.clone(), n + 1);
            if n > 0 {
                anchor = format!("{anchor}-{n}");
            }
        }
        let title_toks = tokens_to_text(&tokenize(&title));
        sections.push(Section {
            anchor,
            heading: heading.clone(),
            level,
            ordinal,
            text: plain.clone(),
            title_tokens: title_toks,
            heading_tokens: tokens_to_text(&tokenize(&heading)),
            body_tokens: tokens_to_text(&tokenize(&plain)),
        });
        ordinal += 1;
    }

    ParsedDoc {
        path: path.to_string(),
        title,
        description: meta.get("description").cloned().unwrap_or_default(),
        category: meta.get("category").cloned().unwrap_or_default(),
        updated: meta.get("updated").cloned().unwrap_or_default(),
        body,
        sections,
    }
}

/* ------------------------------------------------------------------------- */
/* HTML rendering                                                            */
/* ------------------------------------------------------------------------- */

fn split_dest(raw: &str) -> (String, String) {
    let raw = raw.trim();
    let mut url = raw.to_string();
    let mut rest = String::new();
    if raw.starts_with('<') {
        if let Some(end) = raw.find('>') {
            url = raw[1..end].to_string();
            rest = raw[end + 1..].trim().to_string();
        }
    } else if let Some(pos) = raw.find(char::is_whitespace) {
        url = raw[..pos].to_string();
        rest = raw[pos..].trim().to_string();
    }
    let mut title = "";
    let chars: Vec<char> = rest.chars().collect();
    if chars.len() >= 2 {
        let first = chars[0];
        let last = chars[chars.len() - 1];
        if (first == '"' || first == '\'') && last == first {
            let start = first.len_utf8();
            let end = rest.len() - last.len_utf8();
            if start <= end {
                title = &rest[start..end];
            }
        }
    }
    (unescape_md(&url), unescape_md(title))
}

fn safe_href(url: &str) -> bool {
    let u = url.trim().to_lowercase();
    u.starts_with("http://")
        || u.starts_with("https://")
        || u.starts_with("mailto:")
        || u.starts_with('#')
        || u.starts_with('/')
        || u.starts_with("./")
        || u.starts_with("../")
        || !u.contains(':')
}

fn title_attr(title: &str) -> String {
    if title.is_empty() {
        String::new()
    } else {
        format!(" title=\"{}\"", html_escape(title))
    }
}

fn image_html(alt_raw: &str, url: &str, title: &str, doc_path: &str) -> String {
    let alt = unescape_md(alt_raw).trim().to_string();
    let alt = if alt.is_empty() { "图片".to_string() } else { alt };
    let alt_attr = html_escape(&alt);
    let tattr = title_attr(title);
    if crate::assets::is_external_image_url(url) {
        let src = if url.starts_with("//") {
            format!("https:{url}")
        } else {
            url.to_string()
        };
        return format!(
            "<img class=\"doc-image\" src=\"{}\" alt=\"{}\" loading=\"lazy\" decoding=\"async\" referrerpolicy=\"no-referrer\"{}>",
            html_escape(&src),
            alt_attr,
            tattr
        );
    }
    if crate::assets::is_safe_data_image(url) {
        return format!(
            "<img class=\"doc-image\" src=\"{}\" alt=\"{}\" loading=\"lazy\" decoding=\"async\"{}>",
            html_escape(url),
            alt_attr,
            tattr
        );
    }
    if let Some(rel) = crate::assets::normalize_image_path(doc_path, url) {
        return format!(
            "<img class=\"doc-image\" data-asset-path=\"{}\" alt=\"{}\" loading=\"lazy\" decoding=\"async\"{}>",
            html_escape(&rel),
            alt_attr,
            tattr
        );
    }
    alt_attr
}

fn put(stash: &mut Vec<String>, markup: String) -> String {
    let idx = stash.len();
    stash.push(markup);
    format!("\x00{idx}\x00")
}

fn emphasis_html(text: &str, stash: &mut Vec<String>) -> String {
    let with_escapes = ESCAPE_RE
        .replace_all(text, |c: &regex::Captures| {
            let ch = c.get(1).map(|m| m.as_str()).unwrap_or("");
            put(stash, html_escape(ch))
        })
        .to_string();
    let escaped = html_escape(&with_escapes);
    let escaped = BOLD_RE
        .replace_all(&escaped, |c: &fancy_regex::Captures| {
            let inner = c.get(2).map(|m| m.as_str()).unwrap_or("");
            format!("<strong>{inner}</strong>")
        })
        .to_string();
    let escaped = STRIKE_RE
        .replace_all(&escaped, |c: &regex::Captures| {
            let inner = c.get(1).map(|m| m.as_str()).unwrap_or("");
            format!("<del>{inner}</del>")
        })
        .to_string();
    ITALIC_RE
        .replace_all(&escaped, |c: &fancy_regex::Captures| {
            let inner = c.get(1).map(|m| m.as_str()).unwrap_or("");
            format!("<em>{inner}</em>")
        })
        .to_string()
}

fn render_link_html(label_html: &str, url: &str, title: &str, doc_path: &str) -> String {
    let tattr = title_attr(title);
    if let Some(anchor_raw) = url.strip_prefix('#') {
        if !doc_path.is_empty() {
            return format!(
                "<a class=\"doc-link\" href=\"#\" data-doc-path=\"{}\" data-doc-anchor=\"{}\"{}>{}</a>",
                html_escape(doc_path),
                html_escape(anchor_raw),
                tattr,
                label_html
            );
        }
    }
    if let Some((rel, anchor)) = crate::assets::normalize_doc_link_path(doc_path, url) {
        let mut attrs = format!(
            " class=\"doc-link\" href=\"#\" data-doc-path=\"{}\"",
            html_escape(&rel)
        );
        if !anchor.is_empty() {
            attrs.push_str(&format!(" data-doc-anchor=\"{}\"", html_escape(&anchor)));
        }
        return format!("<a{attrs}{tattr}>{label_html}</a>");
    }
    if safe_href(url) {
        if url.to_lowercase().starts_with("http://") || url.to_lowercase().starts_with("https://") {
            return format!(
                "<a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\"{}>{}</a>",
                html_escape(url),
                tattr,
                label_html
            );
        }
        return format!(
            "<a href=\"{}\"{}>{}</a>",
            html_escape(url),
            tattr,
            label_html
        );
    }
    label_html.to_string()
}

fn inline_html(text: &str, doc_path: &str) -> String {
    let mut stash: Vec<String> = Vec::new();
    let t = AUTOLINK_RE
        .replace_all(text, |c: &regex::Captures| {
            let url = unescape_md(c.get(1).map(|m| m.as_str()).unwrap_or(""));
            if safe_href(&url) {
                put(
                    &mut stash,
                    format!(
                        "<a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\">{}</a>",
                        html_escape(&url),
                        html_escape(&url)
                    ),
                )
            } else {
                c.get(0).map(|m| m.as_str().to_string()).unwrap_or_default()
            }
        })
        .to_string();
    let t = INLINE_CODE_RE
        .replace_all(&t, |c: &regex::Captures| {
            let code = c.get(1).map(|m| m.as_str()).unwrap_or("");
            put(&mut stash, format!("<code>{}</code>", html_escape(code)))
        })
        .to_string();
    let t = IMAGE_RE
        .replace_all(&t, |c: &regex::Captures| {
            let alt = c.get(1).map(|m| m.as_str()).unwrap_or("");
            let (url, title) = split_dest(c.get(2).map(|m| m.as_str()).unwrap_or(""));
            put(&mut stash, image_html(alt, &url, &title, doc_path))
        })
        .to_string();
    let t = LINK_RE
        .replace_all(&t, |c: &regex::Captures| {
            let label_raw = c.get(1).map(|m| m.as_str()).unwrap_or("");
            let (url, title) = split_dest(c.get(2).map(|m| m.as_str()).unwrap_or(""));
            let label_html = emphasis_html(label_raw, &mut stash);
            let link = render_link_html(&label_html, &url, &title, doc_path);
            put(&mut stash, link)
        })
        .to_string();
    let mut t = emphasis_html(&t, &mut stash);
    for _ in 0..12 {
        if !t.contains('\x00') {
            break;
        }
        let replaced = PLACEHOLDER_RE
            .replace_all(&t, |c: &regex::Captures| {
                let idx = c
                    .get(1)
                    .and_then(|m| m.as_str().parse::<usize>().ok())
                    .unwrap_or(usize::MAX);
                stash.get(idx).cloned().unwrap_or_else(|| {
                    c.get(0).map(|m| m.as_str().to_string()).unwrap_or_default()
                })
            })
            .to_string();
        if replaced == t {
            break;
        }
        t = replaced;
    }
    t
}

fn is_hr(line: &str) -> bool {
    let mut count = 0usize;
    let mut marker: Option<char> = None;
    for c in line.chars() {
        if c.is_whitespace() {
            continue;
        }
        if !matches!(c, '-' | '*' | '_') {
            return false;
        }
        match marker {
            None => {
                marker = Some(c);
                count = 1;
            }
            Some(m) if m == c => count += 1,
            Some(_) => return false,
        }
    }
    count >= 3
}

fn split_table_row(row: &str) -> Vec<String> {
    let mut r = row.trim();
    if let Some(stripped) = r.strip_prefix('|') {
        r = stripped;
    }
    if r.ends_with('|') && !r.ends_with("\\|") {
        r = &r[..r.len() - 1];
    }
    let mut cells: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_code = false;
    let mut chars = r.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '`' {
            in_code = !in_code;
            cur.push(ch);
        } else if ch == '\\' && chars.peek() == Some(&'|') {
            chars.next();
            cur.push_str("\\|");
        } else if ch == '|' && !in_code {
            cells.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    cells.push(cur.trim().to_string());
    cells
}

fn cell_align(sep_cell: &str) -> String {
    let c = sep_cell.trim();
    let left = c.starts_with(':');
    let right = c.ends_with(':');
    if left && right {
        "center".to_string()
    } else if left {
        "left".to_string()
    } else if right {
        "right".to_string()
    } else {
        String::new()
    }
}

fn indent_width(ws: &str) -> usize {
    let mut col = 0usize;
    for c in ws.chars() {
        if c == '\t' {
            col += 4 - (col % 4);
        } else {
            col += 1;
        }
    }
    col
}

fn leading_indent(line: &str) -> usize {
    let ws: String = line.chars().take_while(|c| c.is_whitespace()).collect();
    indent_width(&ws)
}

fn parse_list_item(line: &str) -> Option<(usize, String, String)> {
    let caps = LIST_ITEM_RE.captures(line)?;
    let ws = caps.get(1).map(|m| m.as_str()).unwrap_or("");
    let marker = caps.get(2).map(|m| m.as_str()).unwrap_or("").to_string();
    let content = caps.get(3).map(|m| m.as_str()).unwrap_or("").to_string();
    Some((indent_width(ws), marker, content))
}

fn is_block_start(lines: &[String], i: usize) -> bool {
    let line = &lines[i];
    if line.trim().is_empty() {
        return true;
    }
    if FENCE_RE.is_match(line)
        || HEADING_RE.is_match(line)
        || line.trim_start().starts_with('>')
        || LIST_ITEM_RE.is_match(line)
        || is_hr(line)
    {
        return true;
    }
    if line.contains('|') && i + 1 < lines.len() && TABLE_SEP_RE.is_match(&lines[i + 1]) {
        return true;
    }
    false
}

fn callout_title(kind: &str) -> &'static str {
    match kind {
        "note" | "info" => "说明",
        "tip" => "提示",
        "important" => "重要",
        "warning" => "警告",
        "caution" => "注意",
        _ => "说明",
    }
}

fn render_list(
    lines: &[String],
    mut i: usize,
    doc_path: &str,
    used: &mut HashMap<String, u32>,
) -> (String, usize) {
    let n = lines.len();
    let Some((base_indent, first_marker, _)) = parse_list_item(&lines[i]) else {
        return (String::new(), i);
    };
    let ordered = first_marker
        .chars()
        .next()
        .map(|c| c.is_ascii_digit())
        .unwrap_or(false);
    let mut items: Vec<String> = Vec::new();
    let mut has_task = false;
    while i < n {
        let Some((indent, marker, raw)) = parse_list_item(&lines[i]) else {
            break;
        };
        if indent != base_indent {
            break;
        }
        let marker_ordered = marker
            .chars()
            .next()
            .map(|c| c.is_ascii_digit())
            .unwrap_or(false);
        if marker_ordered != ordered {
            break;
        }
        i += 1;
        let mut raw = raw;
        let mut task: Option<bool> = None;
        if let Some(caps) = TASK_RE.captures(&raw) {
            let mark = caps.get(1).map(|m| m.as_str()).unwrap_or(" ");
            task = Some(mark.eq_ignore_ascii_case("x"));
            raw = caps.get(2).map(|m| m.as_str()).unwrap_or("").to_string();
            has_task = true;
        }
        let mut text_parts: Vec<String> = Vec::new();
        if !raw.trim().is_empty() {
            text_parts.push(raw.trim().to_string());
        }
        let mut nested: Vec<String> = Vec::new();
        while i < n {
            let line = &lines[i];
            if line.trim().is_empty() {
                let mut j = i + 1;
                while j < n && lines[j].trim().is_empty() {
                    j += 1;
                }
                if j < n {
                    if let Some((nindent, _, _)) = parse_list_item(&lines[j]) {
                        if nindent > indent {
                            i = j;
                            continue;
                        }
                        if nindent == indent {
                            i = j;
                            break;
                        }
                    }
                    if leading_indent(&lines[j]) > indent {
                        i = j;
                        continue;
                    }
                }
                break;
            }
            if let Some((nindent, _, _)) = parse_list_item(line) {
                if nindent > indent {
                    let (sub, ni) = render_list(lines, i, doc_path, used);
                    nested.push(sub);
                    i = ni;
                    continue;
                }
                break;
            }
            if leading_indent(line) > indent {
                text_parts.push(line.trim().to_string());
                i += 1;
                continue;
            }
            break;
        }
        let body = if text_parts.is_empty() {
            String::new()
        } else {
            inline_html(&text_parts.join(" "), doc_path)
        };
        if let Some(done) = task {
            let checked = if done { " checked" } else { "" };
            items.push(format!(
                "<li class=\"task-item\"><input type=\"checkbox\" disabled{checked}><span>{body}</span>{}</li>",
                nested.join("")
            ));
        } else {
            items.push(format!("<li>{body}{}</li>", nested.join("")));
        }
    }
    let tag = if ordered { "ol" } else { "ul" };
    let cls = if has_task { " class=\"task-list\"" } else { "" };
    (format!("<{tag}{cls}>{}</{tag}>", items.join("")), i)
}

fn render_blocks(lines: &[String], doc_path: &str, used: &mut HashMap<String, u32>) -> String {
    let mut out: Vec<String> = Vec::new();
    let n = lines.len();
    let mut i = 0usize;
    while i < n {
        let line = &lines[i];
        if FENCE_RE.is_match(line) {
            let lang_raw = line.trim().trim_matches(|c| c == '`' || c == '~').trim();
            let lang_clean: String = lang_raw
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || "_+#.-".contains(*c))
                .collect();
            i += 1;
            let mut buf: Vec<&str> = Vec::new();
            while i < n && !FENCE_RE.is_match(&lines[i]) {
                buf.push(&lines[i]);
                i += 1;
            }
            if i < n {
                i += 1;
            }
            let label = if lang_clean.is_empty() {
                "text".to_string()
            } else {
                lang_clean.clone()
            };
            let cls = if lang_clean.is_empty() {
                String::new()
            } else {
                format!(" class=\"language-{}\"", html_escape(&lang_clean))
            };
            out.push(format!(
                "<div class=\"code-block\" data-lang=\"{}\"><div class=\"code-block-head\"><span class=\"code-lang\">{}</span><button class=\"code-copy\" type=\"button\" aria-label=\"复制代码\">复制</button></div><pre><code{}>{}</code></pre></div>",
                html_escape(&label),
                html_escape(&label),
                cls,
                html_escape(&buf.join("\n"))
            ));
            continue;
        }
        if let Some(caps) = HEADING_RE.captures(line) {
            let level = caps.get(1).map(|m| m.as_str().len()).unwrap_or(1);
            let text = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            let plain = strip_inline_markdown(text).trim().to_string();
            if !plain.is_empty() {
                let mut anchor = slugify(&plain, 0);
                if level == 2 || level == 3 {
                    let cnt = *used.get(&anchor).unwrap_or(&0);
                    used.insert(anchor.clone(), cnt + 1);
                    if cnt > 0 {
                        anchor = format!("{anchor}-{cnt}");
                    }
                }
                out.push(format!(
                    "<h{level} id=\"sec-{}\">{}</h{level}>",
                    html_escape(&anchor),
                    inline_html(text, doc_path)
                ));
            }
            i += 1;
            continue;
        }
        if is_hr(line) {
            out.push("<hr>".to_string());
            i += 1;
            continue;
        }
        if line.trim_start().starts_with('>') {
            let mut buf: Vec<String> = Vec::new();
            while i < n && lines[i].trim_start().starts_with('>') {
                buf.push(QUOTE_PREFIX_RE.replace(&lines[i], "").to_string());
                i += 1;
            }
            let first_stripped = buf.first().map(|s| s.trim().to_string()).unwrap_or_default();
            if let Some(caps) = CALLOUT_RE.captures(&first_stripped) {
                let kind = caps
                    .get(1)
                    .map(|m| m.as_str().to_ascii_lowercase())
                    .unwrap_or_else(|| "note".to_string());
                let first_rest = caps
                    .get(2)
                    .map(|m| m.as_str().trim().to_string())
                    .unwrap_or_default();
                let rest: Vec<String> = if buf.len() > 1 {
                    buf[1..].to_vec()
                } else {
                    Vec::new()
                };
                let inner = render_blocks(&rest, doc_path, used);
                let title = if first_rest.is_empty() {
                    callout_title(&kind).to_string()
                } else {
                    first_rest
                };
                out.push(format!(
                    "<div class=\"callout callout-{kind}\" role=\"note\"><div class=\"callout-title\">{}</div><div class=\"callout-body\">{inner}</div></div>",
                    html_escape(&title)
                ));
            } else {
                let inner = render_blocks(&buf, doc_path, used);
                out.push(format!("<blockquote>{inner}</blockquote>"));
            }
            continue;
        }
        if line.contains('|') && i + 1 < n && TABLE_SEP_RE.is_match(&lines[i + 1]) {
            let header = split_table_row(line);
            let aligns: Vec<String> = split_table_row(&lines[i + 1])
                .iter()
                .map(|c| cell_align(c))
                .collect();
            i += 2;
            let mut rows: Vec<Vec<String>> = Vec::new();
            while i < n && lines[i].contains('|') && !lines[i].trim().is_empty() {
                rows.push(split_table_row(&lines[i]));
                i += 1;
            }
            let cell_tag = |tag: &str, content: &str, idx: usize| -> String {
                let al = aligns.get(idx).map(|s| s.as_str()).unwrap_or("");
                let style = if al.is_empty() {
                    String::new()
                } else {
                    format!(" style=\"text-align:{al}\"")
                };
                format!("<{tag}{style}>{}</{tag}>", inline_html(content, doc_path))
            };
            let th: String = header
                .iter()
                .enumerate()
                .map(|(idx, c)| cell_tag("th", c, idx))
                .collect();
            let body: String = rows
                .iter()
                .map(|r| {
                    let tds: String = r
                        .iter()
                        .enumerate()
                        .map(|(idx, c)| cell_tag("td", c, idx))
                        .collect();
                    format!("<tr>{tds}</tr>")
                })
                .collect();
            out.push(format!(
                "<div class=\"table-wrap\"><table><thead><tr>{th}</tr></thead><tbody>{body}</tbody></table></div>"
            ));
            continue;
        }
        if LIST_ITEM_RE.is_match(line) {
            let (html_list, ni) = render_list(lines, i, doc_path, used);
            out.push(html_list);
            i = ni;
            continue;
        }
        if line.trim().is_empty() {
            i += 1;
            continue;
        }
        let mut buf: Vec<String> = vec![line.trim().to_string()];
        i += 1;
        while i < n && !is_block_start(lines, i) {
            buf.push(lines[i].trim().to_string());
            i += 1;
        }
        out.push(format!("<p>{}</p>", inline_html(&buf.join(" "), doc_path)));
    }
    out.join("\n")
}

fn extract_footnotes(md: &str) -> (Vec<String>, HashMap<String, String>) {
    let lines: Vec<String> = md.lines().map(|s| s.to_string()).collect();
    let mut kept: Vec<String> = Vec::new();
    let mut defs: HashMap<String, String> = HashMap::new();
    let mut in_fence = false;
    let n = lines.len();
    let mut i = 0usize;
    while i < n {
        let line = &lines[i];
        if FENCE_RE.is_match(line) {
            in_fence = !in_fence;
            kept.push(line.clone());
            i += 1;
            continue;
        }
        if !in_fence {
            if let Some(caps) = FOOTNOTE_DEF_RE.captures(line) {
                let fid = caps.get(1).map(|m| m.as_str().trim().to_string()).unwrap_or_default();
                let mut text = caps.get(2).map(|m| m.as_str().trim().to_string()).unwrap_or_default();
                i += 1;
                let mut cont: Vec<String> = Vec::new();
                while i < n
                    && !lines[i].trim().is_empty()
                    && (lines[i].starts_with("    ") || lines[i].starts_with('\t'))
                {
                    cont.push(lines[i].trim().to_string());
                    i += 1;
                }
                if !cont.is_empty() {
                    text = format!("{text} {}", cont.join(" ")).trim().to_string();
                }
                if !fid.is_empty() {
                    defs.insert(fid, text);
                }
                continue;
            }
        }
        kept.push(line.clone());
        i += 1;
    }
    (kept, defs)
}

fn replace_footnote_refs(
    lines: Vec<String>,
    defs: &HashMap<String, String>,
) -> (Vec<String>, Vec<String>, HashMap<String, usize>) {
    let mut order: Vec<String> = Vec::new();
    let mut num: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<String> = Vec::new();
    let mut in_fence = false;
    for line in lines {
        if FENCE_RE.is_match(&line) {
            in_fence = !in_fence;
            out.push(line);
            continue;
        }
        if in_fence {
            out.push(line);
            continue;
        }
        let parts: Vec<&str> = line.split('`').collect();
        let mut rebuilt = String::new();
        for (idx, part) in parts.iter().enumerate() {
            if idx > 0 {
                rebuilt.push('`');
            }
            if idx % 2 == 0 {
                let processed = FOOTNOTE_REF_RE
                    .replace_all(part, |c: &regex::Captures| {
                        let fid = c.get(1).map(|m| m.as_str().to_string()).unwrap_or_default();
                        if !defs.contains_key(&fid) {
                            return c.get(0).map(|m| m.as_str().to_string()).unwrap_or_default();
                        }
                        let n = if let Some(&n) = num.get(&fid) {
                            n
                        } else {
                            let n = order.len() + 1;
                            order.push(fid.clone());
                            num.insert(fid.clone(), n);
                            n
                        };
                        format!("\x02fn{n}\x03")
                    })
                    .to_string();
                rebuilt.push_str(&processed);
            } else {
                rebuilt.push_str(part);
            }
        }
        out.push(rebuilt);
    }
    (out, order, num)
}

pub fn render_markdown_for(md: &str, doc_path: &str) -> String {
    let (kept, defs) = extract_footnotes(md);
    let (lines, order, num) = if defs.is_empty() {
        (kept, Vec::new(), HashMap::new())
    } else {
        replace_footnote_refs(kept, &defs)
    };
    let mut used: HashMap<String, u32> = HashMap::new();
    let mut body_html = render_blocks(&lines, doc_path, &mut used);
    if !order.is_empty() {
        body_html = FOOTNOTE_MARK_RE
            .replace_all(&body_html, |c: &regex::Captures| {
                let n = c.get(1).map(|m| m.as_str()).unwrap_or("1");
                format!(
                    "<sup class=\"footnote-ref\"><a href=\"#fn-{n}\" id=\"fnref-{n}\">[{n}]</a></sup>"
                )
            })
            .to_string();
        let mut items: Vec<String> = Vec::new();
        for fid in &order {
            let n = num.get(fid).copied().unwrap_or(0);
            let def_text = defs.get(fid).map(|s| s.as_str()).unwrap_or("");
            let def_text = WS_RE.replace_all(def_text, " ").trim().to_string();
            let inline = inline_html(&def_text, doc_path);
            items.push(format!(
                "<li id=\"fn-{n}\"><p>{inline} <a href=\"#fnref-{n}\" class=\"footnote-backref\" aria-label=\"返回正文\">↩</a></p></li>"
            ));
        }
        let fn_html = format!(
            "<section class=\"footnotes\" aria-label=\"脚注\"><hr><ol>{}</ol></section>",
            items.join("")
        );
        body_html = if body_html.is_empty() {
            fn_html
        } else {
            format!("{body_html}\n{fn_html}")
        };
    }
    body_html
}

pub fn render_markdown(md: &str) -> String {
    render_markdown_for(md, "")
}

/* ------------------------------------------------------------------------- */
/* Snippets / highlighting                                                   */
/* ------------------------------------------------------------------------- */

fn lower_with_map(s: &str) -> (Vec<char>, Vec<usize>) {
    let mut lower = Vec::new();
    let mut map = Vec::new();
    for (idx, ch) in s.chars().enumerate() {
        for lc in ch.to_lowercase() {
            lower.push(lc);
            map.push(idx);
        }
    }
    (lower, map)
}

fn is_word_boundary_char(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit()
}

fn find_all_lower(haystack: &[char], needle: &str) -> Vec<(usize, usize)> {
    let needle_chars: Vec<char> = needle.chars().collect();
    if needle_chars.is_empty() || haystack.len() < needle_chars.len() {
        return Vec::new();
    }
    let mut spans = Vec::new();
    let has_cjk = needle_chars.iter().any(|c| is_cjk(*c));
    let nlen = needle_chars.len();
    for start in 0..=(haystack.len() - nlen) {
        if haystack[start..start + nlen] != needle_chars[..] {
            continue;
        }
        let end = start + nlen;
        if has_cjk {
            spans.push((start, end));
        } else {
            let left_ok = start == 0 || !is_word_boundary_char(haystack[start - 1]);
            let right_ok = end == haystack.len() || !is_word_boundary_char(haystack[end]);
            if left_ok && right_ok {
                spans.push((start, end));
            }
        }
    }
    spans
}

fn uniq_tokens_sorted(tokens: &[String]) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut uniq: Vec<String> = Vec::new();
    for t in tokens {
        if !t.is_empty() && seen.insert(t.clone()) {
            uniq.push(t.clone());
        }
    }
    uniq.sort_by(|a, b| b.chars().count().cmp(&a.chars().count()));
    uniq
}

fn spans_in_original(
    lowered: &[char],
    map: &[usize],
    tokens: &[String],
) -> Vec<(usize, usize)> {
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for t in tokens {
        for (s, e) in find_all_lower(lowered, t) {
            if s < map.len() && e > 0 && e - 1 < map.len() {
                let os = map[s];
                let oe = map[e - 1] + 1;
                spans.push((os, oe));
            }
        }
    }
    spans
}

pub fn highlight_html(text: &str, tokens: &[String], max_len: usize, context: usize) -> String {
    let clean: String = WS_RE.replace_all(text, " ").trim().to_string();
    if clean.is_empty() {
        return String::new();
    }
    let clean_chars: Vec<char> = clean.chars().collect();
    let clean_len = clean_chars.len();
    let uniq = uniq_tokens_sorted(tokens);

    let (lower_full, map_full) = lower_with_map(&clean);
    let full_spans = spans_in_original(&lower_full, &map_full, &uniq);
    let first = full_spans.iter().map(|(s, _)| *s).min();

    let Some(first_pos) = first else {
        let end = max_len.min(clean_len);
        let excerpt: String = clean_chars[..end].iter().collect();
        let mut out = html_escape(&excerpt);
        if clean_len > max_len {
            out.push('…');
        }
        return out;
    };

    let mut start = first_pos.saturating_sub(context);
    let end = clean_len.min(start + max_len);
    if end - start < max_len {
        start = end.saturating_sub(max_len);
    }
    let excerpt: String = clean_chars[start..end].iter().collect();
    let ex_chars: Vec<char> = excerpt.chars().collect();
    let (ex_lower, ex_map) = lower_with_map(&excerpt);
    let mut spans = spans_in_original(&ex_lower, &ex_map, &uniq);
    spans.sort();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (s, e) in spans {
        if let Some(last) = merged.last_mut() {
            if s <= last.1 {
                last.1 = last.1.max(e);
                continue;
            }
        }
        merged.push((s, e));
    }
    let mut parts: Vec<String> = Vec::new();
    let mut cursor = 0usize;
    for (s, e) in merged {
        let s = s.min(ex_chars.len());
        let e = e.min(ex_chars.len());
        if s > cursor {
            parts.push(html_escape(&ex_chars[cursor..s].iter().collect::<String>()));
        }
        parts.push(format!(
            "<mark>{}</mark>",
            html_escape(&ex_chars[s..e].iter().collect::<String>())
        ));
        cursor = e;
    }
    if cursor < ex_chars.len() {
        parts.push(html_escape(&ex_chars[cursor..].iter().collect::<String>()));
    }
    let prefix = if start > 0 { "…" } else { "" };
    let suffix = if end < clean_len { "…" } else { "" };
    format!("{prefix}{}{suffix}", parts.join(""))
}

#[allow(dead_code)]
pub fn _cjk_range_debug() -> &'static str {
    CJK_RANGE
}