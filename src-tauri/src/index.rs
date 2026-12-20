use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use crate::render::{highlight_html, parse_document, render_markdown_for};
use crate::tokenizer::{is_cjk, tokenize, TOKENIZER_VERSION};

pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS docs (
  id INTEGER PRIMARY KEY,
  path TEXT UNIQUE NOT NULL,
  title TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  category TEXT NOT NULL DEFAULT '',
  updated TEXT NOT NULL DEFAULT '',
  body TEXT NOT NULL DEFAULT '',
  source_mtime INTEGER NOT NULL DEFAULT 0,
  source_size INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS sections (
  id INTEGER PRIMARY KEY,
  doc_id INTEGER NOT NULL REFERENCES docs(id) ON DELETE CASCADE,
  anchor TEXT NOT NULL,
  heading TEXT NOT NULL DEFAULT '',
  level INTEGER NOT NULL DEFAULT 0,
  ordinal INTEGER NOT NULL DEFAULT 0,
  text TEXT NOT NULL DEFAULT '',
  title_tokens TEXT NOT NULL DEFAULT '',
  heading_tokens TEXT NOT NULL DEFAULT '',
  body_tokens TEXT NOT NULL DEFAULT ''
);
CREATE VIRTUAL TABLE IF NOT EXISTS sections_fts USING fts5(
  title_tokens, heading_tokens, body_tokens,
  content='sections', content_rowid='id',
  tokenize='unicode61 remove_diacritics 2'
);
CREATE INDEX IF NOT EXISTS idx_sections_doc ON sections(doc_id);
CREATE TABLE IF NOT EXISTS meta (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
"#;

pub fn connect(db_path: &Path) -> Result<Connection> {
    if let Some(parent) = db_path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("无法创建索引目录 {}", parent.display()))?;
    }
    let conn = Connection::open(db_path).with_context(|| format!("无法打开索引 {}", db_path.display()))?;
    conn.busy_timeout(Duration::from_secs(10))?;
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    conn.execute_batch(SCHEMA)?;
    Ok(conn)
}

pub fn file_stats(path: &Path) -> std::io::Result<(i64, i64)> {
    let md = fs::metadata(path)?;
    let size = md.len() as i64;
    let modified = md.modified()?;
    let dur = modified.duration_since(UNIX_EPOCH).unwrap_or_default();
    let mtime_ns = (dur.as_secs() as i64)
        .saturating_mul(1_000_000_000)
        .saturating_add(dur.subsec_nanos() as i64);
    Ok((mtime_ns, size))
}

fn read_text_universal(path: &Path) -> std::io::Result<String> {
    let bytes = fs::read(path)?;
    let text = match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    };
    // Python text mode applies universal newlines.
    if text.contains('\r') {
        Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Ok(text)
    }
}

fn collect_markdown(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> std::io::Result<()> {
    let mut entries: Vec<fs::DirEntry> = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let file_name = entry.file_name();
        let name = file_name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        let ft = entry.file_type()?;
        if ft.is_dir() {
            collect_markdown(root, &path, out)?;
        } else if ft.is_file() {
            let ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if ext == "md" || ext == "markdown" {
                let rel = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().to_string())
                    .collect::<Vec<_>>()
                    .join("/");
                out.push((rel, path));
            }
        }
    }
    Ok(())
}

pub fn iter_markdown(content_dir: &Path) -> std::io::Result<Vec<(String, PathBuf)>> {
    let mut out = Vec::new();
    if !content_dir.is_dir() {
        return Ok(out);
    }
    collect_markdown(content_dir, content_dir, &mut out)?;
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

fn delete_doc(conn: &Connection, doc_id: i64) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM sections_fts WHERE rowid IN (SELECT id FROM sections WHERE doc_id = ?1)",
        params![doc_id],
    )?;
    conn.execute("DELETE FROM sections WHERE doc_id = ?1", params![doc_id])?;
    conn.execute("DELETE FROM docs WHERE id = ?1", params![doc_id])?;
    Ok(())
}

fn insert_doc(
    conn: &Connection,
    doc: &crate::render::ParsedDoc,
    mtime: i64,
    size: i64,
) -> rusqlite::Result<i64> {
    conn.execute(
        "INSERT INTO docs(path,title,description,category,updated,body,source_mtime,source_size) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
        params![
            doc.path,
            doc.title,
            doc.description,
            doc.category,
            doc.updated,
            doc.body,
            mtime,
            size
        ],
    )?;
    let doc_id = conn.last_insert_rowid();
    for sec in &doc.sections {
        conn.execute(
            "INSERT INTO sections(doc_id,anchor,heading,level,ordinal,text,title_tokens,heading_tokens,body_tokens) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                doc_id,
                sec.anchor,
                sec.heading,
                sec.level,
                sec.ordinal,
                sec.text,
                sec.title_tokens,
                sec.heading_tokens,
                sec.body_tokens
            ],
        )?;
        let sid = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO sections_fts(rowid,title_tokens,heading_tokens,body_tokens) VALUES (?1,?2,?3,?4)",
            params![sid, sec.title_tokens, sec.heading_tokens, sec.body_tokens],
        )?;
    }
    Ok(doc_id)
}

#[derive(Debug, Clone)]
pub struct IndexResult {
    pub added: i64,
    pub updated: i64,
    pub removed: i64,
    pub docs: i64,
    pub sections: i64,
    pub ms: f64,
}

/// Incrementally sync the SQLite index with a markdown directory.
pub fn index_content(
    conn: &mut Connection,
    content_dir: &Path,
    content_version: Option<&str>,
    index_origin: Option<&str>,
) -> Result<IndexResult> {
    fs::create_dir_all(content_dir)
        .with_context(|| format!("无法创建内容目录 {}", content_dir.display()))?;
    let started = Instant::now();

    let mut existing: HashMap<String, (i64, i64, i64)> = HashMap::new();
    {
        let mut stmt = conn.prepare("SELECT id,path,source_mtime,source_size FROM docs")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(1)?,
                (r.get::<_, i64>(0)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?),
            ))
        })?;
        for row in rows {
            let (path, val) = row?;
            existing.insert(path, val);
        }
    }

    let files = iter_markdown(content_dir)?;
    let mut seen: HashSet<String> = HashSet::new();
    let mut added = 0i64;
    let mut updated = 0i64;
    let mut removed = 0i64;

    let tx = conn.transaction()?;
    for (rel, path) in &files {
        seen.insert(rel.clone());
        let (mtime, size) = match file_stats(path) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let old = existing.get(rel).copied();
        if let Some((_, old_mtime, old_size)) = old {
            if old_mtime == mtime && old_size == size {
                continue;
            }
        }
        let raw = read_text_universal(path).unwrap_or_default();
        let parsed = parse_document(rel, &raw);
        if let Some((old_id, _, _)) = old {
            delete_doc(&tx, old_id)?;
            updated += 1;
        } else {
            added += 1;
        }
        insert_doc(&tx, &parsed, mtime, size)?;
    }
    let existing_keys: Vec<String> = existing.keys().cloned().collect();
    for rel in existing_keys {
        if !seen.contains(&rel) {
            if let Some((old_id, _, _)) = existing.get(&rel) {
                delete_doc(&tx, *old_id)?;
                removed += 1;
            }
        }
    }

    let changed = added > 0 || updated > 0 || removed > 0;
    tx.execute(
        "INSERT INTO meta(key,value) VALUES('tokenizer',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![TOKENIZER_VERSION],
    )?;
    if let Some(version) = content_version {
        tx.execute(
            "INSERT INTO meta(key,value) VALUES('content_version',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![version],
        )?;
    }
    if let Some(origin) = index_origin {
        let has_origin: Option<i64> = tx
            .query_row("SELECT 1 FROM meta WHERE key='index_origin'", [], |r| r.get(0))
            .optional()?;
        if changed || has_origin.is_none() {
            tx.execute(
                "INSERT INTO meta(key,value) VALUES('index_origin',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![origin],
            )?;
        }
    }
    let has_indexed: Option<i64> = tx
        .query_row("SELECT 1 FROM meta WHERE key='indexed_at'", [], |r| r.get(0))
        .optional()?;
    if changed {
        tx.execute(
            "INSERT INTO meta(key,value) VALUES('indexed_at',datetime('now')) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [],
        )?;
    } else if has_indexed.is_none() {
        tx.execute("INSERT INTO meta(key,value) VALUES('indexed_at',datetime('now'))", [])?;
    }
    tx.commit()?;

    let docs: i64 = conn.query_row("SELECT COUNT(*) FROM docs", [], |r| r.get(0))?;
    let sections: i64 = conn.query_row("SELECT COUNT(*) FROM sections", [], |r| r.get(0))?;
    let ms = ((started.elapsed().as_secs_f64()) * 1000.0 * 10.0).round() / 10.0;
    Ok(IndexResult {
        added,
        updated,
        removed,
        docs,
        sections,
        ms,
    })
}

/* ------------------------------------------------------------------------- */
/* Query                                                                     */
/* ------------------------------------------------------------------------- */

#[derive(Debug, Clone)]
struct Hit {
    section_id: i64,
    doc_id: i64,
    anchor: String,
    heading: String,
    text: String,
    path: String,
    doc_title: String,
    description: String,
    category: String,
    updated: String,
    rank: f64,
}

fn quote_tokens(tokens: &[String]) -> Vec<String> {
    tokens
        .iter()
        .map(|t| {
            let clean = t.replace('"', "");
            let chars: Vec<char> = clean.chars().collect();
            if chars.len() == 1 && is_cjk(chars[0]) {
                format!("\"{clean}\"*")
            } else {
                format!("\"{clean}\"")
            }
        })
        .collect()
}

fn run_query(conn: &Connection, match_expr: &str, limit: i64) -> rusqlite::Result<Vec<Hit>> {
    let sql = r#"
      SELECT s.id AS section_id, s.doc_id, s.anchor, s.heading, s.text,
             d.path, d.title AS doc_title, d.description, d.category, d.updated,
             bm25(sections_fts, 8.0, 4.0, 1.0) AS rank
      FROM sections_fts
      JOIN sections s ON s.id = sections_fts.rowid
      JOIN docs d ON d.id = s.doc_id
      WHERE sections_fts MATCH ?1
      ORDER BY rank ASC
      LIMIT ?2
    "#;
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(params![match_expr, limit], |r| {
        Ok(Hit {
            section_id: r.get(0)?,
            doc_id: r.get(1)?,
            anchor: r.get(2)?,
            heading: r.get(3)?,
            text: r.get(4)?,
            path: r.get(5)?,
            doc_title: r.get(6)?,
            description: r.get(7)?,
            category: r.get(8)?,
            updated: r.get(9)?,
            rank: r.get(10)?,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn round_n(v: f64, digits: i32) -> f64 {
    let factor = 10f64.powi(digits);
    (v * factor).round() / factor
}

pub fn search(conn: &Connection, query: &str, limit: i64, offset: i64) -> Result<Value> {
    let started = Instant::now();
    let query = query.trim().to_string();
    let limit = limit.clamp(1, 50);
    let offset = offset.max(0);
    let tokens = tokenize(&query);
    let mut seen: HashSet<String> = HashSet::new();
    let mut uniq_tokens: Vec<String> = Vec::new();
    for t in tokens {
        if seen.insert(t.clone()) {
            uniq_tokens.push(t);
        }
    }

    if uniq_tokens.is_empty() {
        let hint = if query.is_empty() { "" } else { "请输入要搜索的关键词" };
        return Ok(json!({
            "query": query,
            "total": 0,
            "elapsedMs": 0,
            "results": [],
            "hint": hint
        }));
    }

    let quoted = quote_tokens(&uniq_tokens);
    let and_match = quoted.join(" AND ");
    let mut rows = run_query(conn, &and_match, 400)?;
    let mut mode = "and";
    if rows.is_empty() && uniq_tokens.len() > 1 {
        mode = "or";
        rows = run_query(conn, &quoted.join(" OR "), 400)?;
    }

    struct Group {
        doc: Hit,
        best: Hit,
        sections: Vec<Hit>,
    }
    let mut groups: HashMap<i64, Group> = HashMap::new();
    let mut order: Vec<i64> = Vec::new();
    for row in rows {
        let did = row.doc_id;
        if !groups.contains_key(&did) {
            order.push(did);
            groups.insert(
                did,
                Group {
                    doc: row.clone(),
                    best: row.clone(),
                    sections: Vec::new(),
                },
            );
        }
        let g = groups.get_mut(&did).unwrap();
        if g.sections.len() < 6 {
            g.sections.push(row);
        }
    }

    let total = order.len() as i64;
    let start = (offset as usize).min(order.len());
    let end = ((offset + limit) as usize).min(order.len());
    let page = &order[start..end];

    let mut results: Vec<Value> = Vec::new();
    for did in page {
        let g = groups.get(did).unwrap();
        let best = &g.best;
        let doc_title = &g.doc.doc_title;
        let mut main = Map::new();
        main.insert("path".into(), json!(best.path));
        main.insert("title".into(), json!(doc_title));
        main.insert("heading".into(), json!(best.heading));
        main.insert("anchor".into(), json!(best.anchor));
        main.insert("category".into(), json!(best.category));
        main.insert("description".into(), json!(best.description));
        main.insert("updated".into(), json!(best.updated));
        main.insert(
            "snippet".into(),
            json!(highlight_html(&best.text, &uniq_tokens, 170, 46)),
        );
        main.insert("score".into(), json!(round_n(best.rank, 4)));
        let mut subresults: Vec<Value> = Vec::new();
        for sec in &g.sections {
            if sec.section_id == best.section_id {
                continue;
            }
            let heading = if sec.heading.is_empty() {
                doc_title.clone()
            } else {
                sec.heading.clone()
            };
            subresults.push(json!({
                "heading": heading,
                "anchor": sec.anchor,
                "snippet": highlight_html(&sec.text, &uniq_tokens, 170, 46)
            }));
            if subresults.len() >= 3 {
                break;
            }
        }
        main.insert("subresults".into(), Value::Array(subresults));
        results.push(Value::Object(main));
    }

    let elapsed_ms = round_n(started.elapsed().as_secs_f64() * 1000.0, 1);
    Ok(json!({
        "query": query,
        "mode": mode,
        "tokens": uniq_tokens,
        "total": total,
        "offset": offset,
        "limit": limit,
        "hasMore": offset + limit < total,
        "elapsedMs": elapsed_ms,
        "results": results
    }))
}

/* ------------------------------------------------------------------------- */
/* Listing / docs / status                                                   */
/* ------------------------------------------------------------------------- */

pub fn list_docs(conn: &Connection) -> Result<Vec<Value>> {
    let mut stmt = conn.prepare(
        "SELECT path,title,description,category,updated FROM docs ORDER BY category, title COLLATE NOCASE",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(json!({
            "path": r.get::<_, String>(0)?,
            "title": r.get::<_, String>(1)?,
            "description": r.get::<_, String>(2)?,
            "category": r.get::<_, String>(3)?,
            "updated": r.get::<_, String>(4)?,
        }))
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

pub fn get_doc(conn: &Connection, path: &str) -> Result<Option<Value>> {
    let row = conn
        .query_row(
            "SELECT id,path,title,description,category,updated,body FROM docs WHERE path = ?1",
            params![path],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                ))
            },
        )
        .optional()?;
    let Some((id, path, title, description, category, updated, body)) = row else {
        return Ok(None);
    };
    let mut stmt = conn.prepare(
        "SELECT anchor,heading,level FROM sections WHERE doc_id = ?1 AND heading != '' ORDER BY ordinal",
    )?;
    let toc_rows = stmt.query_map(params![id], |r| {
        Ok(json!({
            "anchor": r.get::<_, String>(0)?,
            "heading": r.get::<_, String>(1)?,
            "level": r.get::<_, i64>(2)?,
        }))
    })?;
    let mut toc = Vec::new();
    for t in toc_rows {
        toc.push(t?);
    }
    let mut map = Map::new();
    map.insert("path".into(), json!(path));
    map.insert("title".into(), json!(title));
    map.insert("description".into(), json!(description));
    map.insert("category".into(), json!(category));
    map.insert("updated".into(), json!(updated));
    map.insert("html".into(), json!(render_markdown_for(&body, &path)));
    map.insert("toc".into(), Value::Array(toc));
    Ok(Some(Value::Object(map)))
}

pub struct Status {
    pub docs: i64,
    pub sections: i64,
    pub meta: HashMap<String, String>,
}

pub fn status(conn: &Connection) -> Result<Status> {
    let docs: i64 = conn.query_row("SELECT COUNT(*) FROM docs", [], |r| r.get(0))?;
    let sections: i64 = conn.query_row("SELECT COUNT(*) FROM sections", [], |r| r.get(0))?;
    let mut meta = HashMap::new();
    let mut stmt = conn.prepare("SELECT key,value FROM meta")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (k, v) = row?;
        meta.insert(k, v);
    }
    Ok(Status { docs, sections, meta })
}