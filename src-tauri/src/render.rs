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
static INLINE_CODE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`]*)`").unwrap());
static IMAGE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"!\[([^\]]*)\]\(([^)]*)\)").unwrap());
static LINK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\]]+)\]\(([^)]*)\)").unwrap());
static HTML_TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
static BOLD_RE: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"(\*\*|__)(.+?)\1").unwrap());
static ITALIC_RE: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?<![*\w])\*(?!\s)(.+?)(?<!\s)\*(?![*\w])").unwrap());

static TABLE_SEP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*\|?\s*:?-{2,}:?\s*(\|\s*:?-{2,}:?\s*)+\|?\s*$").unwrap()
});
static HEADING_PREFIX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s{0,3}#{1,6}\s+").unwrap());
static QUOTE_PREFIX_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s{0,3}>\s?").unwrap());
static LIST_PREFIX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:[-*+]|\d+\.)\s+").unwrap());
static WS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
static TABLE_START_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*\|?\s*:?-{2,}").unwrap());
static LIST_ANY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*([-*+]|\d+\.)\s+").unwrap());
static LIST_ORDERED_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*\d+\.\s+").unwrap());
static LIST_ORDERED_STRIP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*\d+\.\s+").unwrap());
static LIST_UL_STRIP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*[-*+]\s+").unwrap());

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
    let t = ITALIC_RE
        .replace_all(&t, |c: &fancy_regex::Captures| {
            c.get(1).map(|m| m.as_str()).unwrap_or("").to_string()
        })
        .to_string();
    HTML_TAG_RE.replace_all(&t, "").to_string()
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
        let line = LIST_PREFIX_RE.replace(&line, "").to_string();
        let line = line.replace('|', " ");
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

fn safe_href(url: &str) -> bool {
    let u = url.trim().to_lowercase();
    u.starts_with("http://")
        || u.starts_with("https://")
        || u.starts_with('#')
        || u.starts_with('/')
        || u.starts_with("./")
        || u.starts_with("../")
        || !u.contains(':')
}

fn link_html(label: &str, url: &str) -> String {
    if !safe_href(url) {
        return label.to_string();
    }
    format!(
        "<a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\">{}</a>",
        html_escape(url),
        label
    )
}

fn inline_html(text: &str) -> String {
    let t = html_escape(text);
    let t = INLINE_CODE_RE.replace_all(&t, |c: &regex::Captures| {
        format!("<code>{}</code>", c.get(1).map(|m| m.as_str()).unwrap_or(""))
    });
    let t = IMAGE_RE.replace_all(&t, |c: &regex::Captures| {
        let alt = c.get(1).map(|m| m.as_str()).unwrap_or("");
        if alt.is_empty() { "图片".to_string() } else { alt.to_string() }
    });
    let t = BOLD_RE
        .replace_all(&t, |c: &fancy_regex::Captures| {
            let inner = c.get(2).map(|m| m.as_str()).unwrap_or("");
            format!("<strong>{inner}</strong>")
        })
        .to_string();
    let t = ITALIC_RE
        .replace_all(&t, |c: &fancy_regex::Captures| {
            let inner = c.get(1).map(|m| m.as_str()).unwrap_or("");
            format!("<em>{inner}</em>")
        })
        .to_string();
    LINK_RE
        .replace_all(&t, |c: &regex::Captures| {
            let label = c.get(1).map(|m| m.as_str()).unwrap_or("");
            let url = c.get(2).map(|m| m.as_str()).unwrap_or("");
            link_html(label, url)
        })
        .to_string()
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

fn table_cells(row: &str) -> Vec<String> {
    let mut r = row.trim();
    if let Some(stripped) = r.strip_prefix('|') {
        r = stripped;
    }
    if let Some(stripped) = r.strip_suffix('|') {
        r = stripped;
    }
    r.split('|').map(|c| c.trim().to_string()).collect()
}

fn is_list_line(line: &str) -> bool {
    LIST_ANY_RE.is_match(line)
}

pub fn render_markdown(md: &str) -> String {
    let lines: Vec<&str> = md.lines().collect();
    let mut out: Vec<String> = Vec::new();
    let n = lines.len();
    let mut i = 0usize;

    while i < n {
        let line = lines[i];
        if FENCE_RE.is_match(line) {
            let lang = line.trim().trim_matches(|c| c == '`' || c == '~').trim().to_string();
            i += 1;
            let mut buf: Vec<&str> = Vec::new();
            while i < n && !FENCE_RE.is_match(lines[i]) {
                buf.push(lines[i]);
                i += 1;
            }
            i += 1;
            let cls = if lang.is_empty() {
                String::new()
            } else {
                format!(" class=\"language-{}\"", html_escape(&lang))
            };
            out.push(format!(
                "<pre><code{cls}>{}</code></pre>",
                html_escape(&buf.join("\n"))
            ));
            continue;
        }
        if let Some(caps) = HEADING_RE.captures(line) {
            let level = caps.get(1).map(|m| m.as_str().len()).unwrap_or(1);
            let text = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            let anchor = slugify(&strip_inline_markdown(text), i as i64);
            out.push(format!(
                "<h{level} id=\"sec-{}\">{}</h{level}>",
                html_escape(&anchor),
                inline_html(text)
            ));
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
                buf.push(QUOTE_PREFIX_RE.replace(lines[i], "").to_string());
                i += 1;
            }
            out.push(format!(
                "<blockquote>{}</blockquote>",
                render_markdown(&buf.join("\n"))
            ));
            continue;
        }
        if line.contains('|') && i + 1 < n && TABLE_START_RE.is_match(lines[i + 1]) {
            let header = table_cells(line);
            i += 2;
            let mut rows: Vec<Vec<String>> = Vec::new();
            while i < n && lines[i].contains('|') && !lines[i].trim().is_empty() {
                rows.push(table_cells(lines[i]));
                i += 1;
            }
            let th: String = header
                .iter()
                .map(|c| format!("<th>{}</th>", inline_html(c)))
                .collect();
            let body: String = rows
                .iter()
                .map(|r| {
                    let tds: String = r
                        .iter()
                        .map(|c| format!("<td>{}</td>", inline_html(c)))
                        .collect();
                    format!("<tr>{tds}</tr>")
                })
                .collect();
            out.push(format!(
                "<div class=\"table-wrap\"><table><thead><tr>{th}</tr></thead><tbody>{body}</tbody></table></div>"
            ));
            continue;
        }
        if is_list_line(line) {
            let ordered = LIST_ORDERED_RE.is_match(line);
            let pattern = if ordered { &*LIST_ORDERED_STRIP } else { &*LIST_UL_STRIP };
            let mut items: Vec<String> = Vec::new();
            while i < n && pattern.is_match(lines[i]) {
                let item = pattern.replace(lines[i], "").to_string();
                items.push(item);
                i += 1;
            }
            let tag = if ordered { "ol" } else { "ul" };
            let lis: String = items
                .iter()
                .map(|it| format!("<li>{}</li>", inline_html(it)))
                .collect();
            out.push(format!("<{tag}>{lis}</{tag}>"));
            continue;
        }
        if line.trim().is_empty() {
            i += 1;
            continue;
        }
        let mut buf: Vec<String> = vec![line.trim().to_string()];
        i += 1;
        while i < n
            && !lines[i].trim().is_empty()
            && !HEADING_RE.is_match(lines[i])
            && !FENCE_RE.is_match(lines[i])
            && !is_list_line(lines[i])
            && !lines[i].trim_start().starts_with('>')
        {
            buf.push(lines[i].trim().to_string());
            i += 1;
        }
        out.push(format!("<p>{}</p>", inline_html(&buf.join(" "))));
    }
    out.join("\n")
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