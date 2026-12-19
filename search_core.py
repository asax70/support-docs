"""Core indexing / searching / rendering logic for the local docs prototype.

Only Python standard library is used: sqlite3 (with FTS5), re, json, html, pathlib.
Tokenizer rule (must stay identical for indexing and querying):
  - runs of CJK characters -> overlapping bigrams (single char kept as-is)
  - runs of latin letters / digits -> lower-cased words
Tokens are stored space-separated in FTS5 columns so unicode61 sees real words.
"""

from __future__ import annotations

import html
import json
import re
import sqlite3
import time
from dataclasses import dataclass
from pathlib import Path

CJK_RANGE = "\u3400-\u4dbf\u4e00-\u9fff\uf900-\ufaff"
TOKENIZER_VERSION = "cjk-bigram-v1"
INDEX_SCHEMA_VERSION = 1
CJK_RE = re.compile(f"[{CJK_RANGE}]")
RUN_RE = re.compile(f"[{CJK_RANGE}]+|[A-Za-z0-9_]+")

SCHEMA = """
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
"""


# --------------------------------------------------------------------------- #
# Tokenizer
# --------------------------------------------------------------------------- #
def tokenize(text: str) -> list[str]:
    """Return FTS tokens for raw text (CJK bigrams + lower-case latin words)."""
    tokens: list[str] = []
    for m in RUN_RE.finditer(text or ""):
        run = m.group(0)
        if CJK_RE.match(run[0]):
            if len(run) == 1:
                tokens.append(run)
            else:
                for i in range(len(run) - 1):
                    tokens.append(run[i : i + 2])
        else:
            tokens.append(run.lower())
    return tokens


def tokens_to_text(tokens: list[str]) -> str:
    return " ".join(tokens)


# --------------------------------------------------------------------------- #
# Markdown helpers
# --------------------------------------------------------------------------- #
FRONTMATTER_RE = re.compile(r"\A---\s*\n(.*?)\n---\s*\n?", re.DOTALL)
HEADING_RE = re.compile(r"^(#{1,6})\s+(.*?)\s*#*\s*$")
FENCE_RE = re.compile(r"^\s*(```|~~~)")
INLINE_CODE_RE = re.compile(r"`([^`]*)`")
IMAGE_RE = re.compile(r"!\[([^\]]*)\]\(([^)]*)\)")
LINK_RE = re.compile(r"\[([^\]]+)\]\(([^)]*)\)")
HTML_TAG_RE = re.compile(r"<[^>]+>")
BOLD_RE = re.compile(r"(\*\*|__)(.+?)\1")
ITALIC_RE = re.compile(r"(?<![*\w])\*(?!\s)(.+?)(?<!\s)\*(?![*\w])")


def parse_frontmatter(raw: str) -> tuple[dict, str]:
    m = FRONTMATTER_RE.match(raw)
    if not m:
        return {}, raw
    meta: dict[str, str] = {}
    for line in m.group(1).splitlines():
        if ":" in line and not line.lstrip().startswith("#"):
            k, v = line.split(":", 1)
            key = k.strip()
            raw_val = v.strip()
            if len(raw_val) >= 2 and raw_val[0] == '"' and raw_val[-1] == '"':
                try:
                    val = json.loads(raw_val)
                except json.JSONDecodeError:
                    val = raw_val[1:-1]
            elif len(raw_val) >= 2 and raw_val[0] == "'" and raw_val[-1] == "'":
                val = raw_val[1:-1].replace("''", "'")
            else:
                val = raw_val
            meta[key] = str(val)
    return meta, raw[m.end():]


def strip_inline_markdown(text: str) -> str:
    text = IMAGE_RE.sub(r"\1", text)
    text = LINK_RE.sub(r"\1", text)
    text = INLINE_CODE_RE.sub(r"\1", text)
    text = BOLD_RE.sub(r"\2", text)
    text = ITALIC_RE.sub(r"\1", text)
    text = HTML_TAG_RE.sub("", text)
    return text


def markdown_to_plain(md: str) -> str:
    """Loose markdown -> plain text for indexing and snippets."""
    out: list[str] = []
    in_fence = False
    for line in md.splitlines():
        if FENCE_RE.match(line):
            in_fence = not in_fence
            continue
        if in_fence:
            out.append(line)
            continue
        if re.match(r"^\s*\|?\s*:?-{2,}:?\s*(\|\s*:?-{2,}:?\s*)+\|?\s*$", line):
            continue  # table separator
        line = re.sub(r"^\s{0,3}#{1,6}\s+", "", line)
        line = re.sub(r"^\s{0,3}>\s?", "", line)
        line = re.sub(r"^\s*(?:[-*+]|\d+\.)\s+", "", line)
        line = line.replace("|", " ")
        line = strip_inline_markdown(line)
        if line.strip():
            out.append(line.strip())
    return re.sub(r"\s+", " ", " ".join(out)).strip()


def slugify(heading: str, ordinal: int) -> str:
    s = heading.strip().lower()
    s = re.sub(f"[^0-9a-z{CJK_RANGE}]+", "-", s)
    s = s.strip("-")
    return s or f"s-{ordinal}"


@dataclass
class Section:
    anchor: str
    heading: str
    level: int
    ordinal: int
    text: str  # plain text
    title_tokens: str
    heading_tokens: str
    body_tokens: str


@dataclass
class ParsedDoc:
    path: str
    title: str
    description: str
    category: str
    updated: str
    body: str  # markdown body without frontmatter
    sections: list[Section]


def parse_document(path: str, raw: str) -> ParsedDoc:
    meta, body = parse_frontmatter(raw)
    lines = body.splitlines()
    title = meta.get("title", "").strip()
    # Split into sections at H2/H3 (H1 is treated as doc title).
    chunks: list[tuple[int, str, list[str]]] = [(0, "", [])]
    in_fence = False
    for line in lines:
        if FENCE_RE.match(line):
            in_fence = not in_fence
            chunks[-1][2].append(line)
            continue
        m = HEADING_RE.match(line) if not in_fence else None
        if m:
            level = len(m.group(1))
            text = strip_inline_markdown(m.group(2)).strip()
            if level == 1:
                if not title:
                    title = text
                continue
            if level in (2, 3):
                chunks.append((level, text, []))
                continue
        chunks[-1][2].append(line)

    if not title:
        title = Path(path).stem

    sections: list[Section] = []
    used_anchors: dict[str, int] = {}
    ordinal = 0
    for level, heading, body_lines in chunks:
        raw_md = "\n".join(body_lines).strip()
        plain = markdown_to_plain(raw_md)
        if not plain and not heading:
            continue
        anchor = slugify(heading, ordinal) if heading else ""
        if anchor:
            n = used_anchors.get(anchor, 0)
            used_anchors[anchor] = n + 1
            if n:
                anchor = f"{anchor}-{n}"
        title_toks = tokens_to_text(tokenize(title))
        sections.append(
            Section(
                anchor=anchor,
                heading=heading,
                level=level,
                ordinal=ordinal,
                text=plain,
                title_tokens=title_toks,
                heading_tokens=tokens_to_text(tokenize(heading)),
                body_tokens=tokens_to_text(tokenize(plain)),
            )
        )
        ordinal += 1

    return ParsedDoc(
        path=path,
        title=title,
        description=meta.get("description", ""),
        category=meta.get("category", ""),
        updated=meta.get("updated", ""),
        body=body,
        sections=sections,
    )


# --------------------------------------------------------------------------- #
# Indexing
# --------------------------------------------------------------------------- #
def connect(db_path: str | Path) -> sqlite3.Connection:
    Path(db_path).parent.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(str(db_path), timeout=10)
    conn.row_factory = sqlite3.Row
    try:
        conn.execute("PRAGMA foreign_keys = ON")
        conn.executescript(SCHEMA)
    except Exception:
        conn.close()
        raise
    return conn


def _iter_markdown(content_dir: Path):
    for p in sorted(content_dir.rglob("*")):
        if p.is_file() and p.suffix.lower() in (".md", ".markdown"):
            if any(part.startswith(".") for part in p.relative_to(content_dir).parts):
                continue
            yield p


def _delete_doc(conn: sqlite3.Connection, doc_id: int) -> None:
    conn.execute("DELETE FROM sections_fts WHERE rowid IN (SELECT id FROM sections WHERE doc_id = ?)", (doc_id,))
    conn.execute("DELETE FROM sections WHERE doc_id = ?", (doc_id,))
    conn.execute("DELETE FROM docs WHERE id = ?", (doc_id,))


def _insert_doc(conn: sqlite3.Connection, doc: ParsedDoc, mtime: int, size: int) -> int:
    cur = conn.execute(
        "INSERT INTO docs(path,title,description,category,updated,body,source_mtime,source_size) VALUES (?,?,?,?,?,?,?,?)",
        (doc.path, doc.title, doc.description, doc.category, doc.updated, doc.body, mtime, size),
    )
    doc_id = cur.lastrowid
    for sec in doc.sections:
        cur = conn.execute(
            "INSERT INTO sections(doc_id,anchor,heading,level,ordinal,text,title_tokens,heading_tokens,body_tokens)"
            " VALUES (?,?,?,?,?,?,?,?,?)",
            (doc_id, sec.anchor, sec.heading, sec.level, sec.ordinal, sec.text,
             sec.title_tokens, sec.heading_tokens, sec.body_tokens),
        )
        sid = cur.lastrowid
        conn.execute(
            "INSERT INTO sections_fts(rowid,title_tokens,heading_tokens,body_tokens) VALUES (?,?,?,?)",
            (sid, sec.title_tokens, sec.heading_tokens, sec.body_tokens),
        )
    return doc_id


def index_content(
    conn: sqlite3.Connection,
    content_dir: Path,
    content_version: str | None = None,
    index_origin: str | None = None,
) -> dict:
    """Incrementally sync the SQLite index with a markdown directory."""
    content_dir = Path(content_dir)
    content_dir.mkdir(parents=True, exist_ok=True)
    started = time.perf_counter()
    existing = {row["path"]: row for row in conn.execute("SELECT id,path,source_mtime,source_size FROM docs")}
    seen: set[str] = set()
    added = updated = removed = 0
    for file in _iter_markdown(content_dir):
        rel = file.relative_to(content_dir).as_posix()
        seen.add(rel)
        st = file.stat()
        old = existing.get(rel)
        if old and old["source_mtime"] == st.st_mtime_ns and old["source_size"] == st.st_size:
            continue
        try:
            raw = file.read_text(encoding="utf-8")
        except UnicodeDecodeError:
            raw = file.read_text(encoding="utf-8", errors="replace")
        parsed = parse_document(rel, raw)
        if old:
            _delete_doc(conn, old["id"])
            updated += 1
        else:
            added += 1
        _insert_doc(conn, parsed, st.st_mtime_ns, st.st_size)
    for rel, old in existing.items():
        if rel not in seen:
            _delete_doc(conn, old["id"])
            removed += 1
    changed = bool(added or updated or removed)
    # Always record the tokenizer, including for a newly created empty library.
    conn.execute(
        "INSERT INTO meta(key,value) VALUES('tokenizer',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        (TOKENIZER_VERSION,),
    )
    if content_version is not None:
        conn.execute(
            "INSERT INTO meta(key,value) VALUES('content_version',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            (str(content_version),),
        )
    if index_origin and (
        changed or conn.execute("SELECT 1 FROM meta WHERE key='index_origin'").fetchone() is None
    ):
        conn.execute(
            "INSERT INTO meta(key,value) VALUES('index_origin',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            (index_origin,),
        )
    if changed:
        conn.execute("INSERT INTO meta(key,value) VALUES('indexed_at',datetime('now')) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
    elif conn.execute("SELECT 1 FROM meta WHERE key='indexed_at'").fetchone() is None:
        conn.execute("INSERT INTO meta(key,value) VALUES('indexed_at',datetime('now'))")
    conn.commit()
    total = conn.execute("SELECT COUNT(*) FROM docs").fetchone()[0]
    sections = conn.execute("SELECT COUNT(*) FROM sections").fetchone()[0]
    return {
        "added": added, "updated": updated, "removed": removed,
        "docs": total, "sections": sections, "ms": round((time.perf_counter() - started) * 1000, 1),
    }


# --------------------------------------------------------------------------- #
# Highlighting / snippets
# --------------------------------------------------------------------------- #
def _inline_html(text: str) -> str:
    """Escape HTML then apply a small, safe subset of inline markdown."""
    t = html.escape(text)
    t = INLINE_CODE_RE.sub(lambda m: f"<code>{m.group(1)}</code>", t)
    # Images are not rendered yet: keep their alt text instead of leaking "![alt](url)".
    t = IMAGE_RE.sub(lambda m: m.group(1) or "图片", t)
    t = BOLD_RE.sub(r"<strong>\2</strong>", t)
    t = ITALIC_RE.sub(r"<em>\1</em>", t)
    t = LINK_RE.sub(lambda m: _link_html(m.group(1), m.group(2)), t)
    return t


def _safe_href(url: str) -> bool:
    u = url.strip().lower()
    return u.startswith(("http://", "https://", "#", "/", "./", "../")) or ":" not in u


def _link_html(label: str, url: str) -> str:
    if not _safe_href(url):
        return label
    return f'<a href="{html.escape(url, quote=True)}" target="_blank" rel="noopener noreferrer">{label}</a>'


def render_markdown(md: str) -> str:
    """Minimal safe Markdown -> HTML renderer (headings, lists, code, quote, table, hr)."""
    lines = md.splitlines()
    out: list[str] = []
    i = 0
    n = len(lines)
    while i < n:
        line = lines[i]
        if FENCE_RE.match(line):
            lang = line.strip().lstrip("`~").strip()
            i += 1
            buf: list[str] = []
            while i < n and not FENCE_RE.match(lines[i]):
                buf.append(lines[i])
                i += 1
            i += 1
            cls = f' class="language-{html.escape(lang, quote=True)}"' if lang else ""
            out.append(f"<pre><code{cls}>{html.escape(chr(10).join(buf))}</code></pre>")
            continue
        m = HEADING_RE.match(line)
        if m:
            level = len(m.group(1))
            text = m.group(2)
            anchor = slugify(strip_inline_markdown(text), i)
            out.append(f'<h{level} id="sec-{html.escape(anchor, quote=True)}">{_inline_html(text)}</h{level}>')
            i += 1
            continue
        if re.match(r"^\s*([-*_])\s*(\1\s*){2,}$", line):
            out.append("<hr>")
            i += 1
            continue
        if line.lstrip().startswith(">"):
            buf = []
            while i < n and lines[i].lstrip().startswith(">"):
                buf.append(re.sub(r"^\s*>\s?", "", lines[i]))
                i += 1
            out.append(f"<blockquote>{render_markdown(chr(10).join(buf))}</blockquote>")
            continue
        # table
        if "|" in line and i + 1 < n and re.match(r"^\s*\|?\s*:?-{2,}", lines[i + 1]):
            def cells(row: str) -> list[str]:
                row = row.strip()
                if row.startswith("|"):
                    row = row[1:]
                if row.endswith("|"):
                    row = row[:-1]
                return [c.strip() for c in row.split("|")]

            header = cells(line)
            i += 2
            rows: list[list[str]] = []
            while i < n and "|" in lines[i] and lines[i].strip():
                rows.append(cells(lines[i]))
                i += 1
            th = "".join(f"<th>{_inline_html(c)}</th>" for c in header)
            body = "".join("<tr>" + "".join(f"<td>{_inline_html(c)}</td>" for c in r) + "</tr>" for r in rows)
            out.append(f"<div class=\"table-wrap\"><table><thead><tr>{th}</tr></thead><tbody>{body}</tbody></table></div>")
            continue
        if re.match(r"^\s*([-*+]|\d+\.)\s+", line):
            ordered = bool(re.match(r"^\s*\d+\.\s+", line))
            pattern = r"^\s*\d+\.\s+" if ordered else r"^\s*[-*+]\s+"
            items: list[str] = []
            while i < n and re.match(pattern, lines[i]):
                items.append(re.sub(pattern, "", lines[i]))
                i += 1
            tag = "ol" if ordered else "ul"
            out.append(f"<{tag}>" + "".join(f"<li>{_inline_html(it)}</li>" for it in items) + f"</{tag}>")
            continue
        if not line.strip():
            i += 1
            continue
        buf = [line.strip()]
        i += 1
        while i < n and lines[i].strip() and not HEADING_RE.match(lines[i]) and not FENCE_RE.match(lines[i]) \
                and not re.match(r"^\s*([-*+]|\d+\.)\s+", lines[i]) and not lines[i].lstrip().startswith(">"):
            buf.append(lines[i].strip())
            i += 1
        out.append(f"<p>{_inline_html(' '.join(buf))}</p>")
    return "\n".join(out)


def _find_all(haystack: str, needle: str) -> list[tuple[int, int]]:
    if not needle:
        return []
    spans: list[tuple[int, int]] = []
    if CJK_RE.search(needle):
        start = 0
        while True:
            idx = haystack.find(needle, start)
            if idx < 0:
                break
            spans.append((idx, idx + len(needle)))
            start = idx + 1
    else:
        for m in re.finditer(rf"(?<![a-z0-9]){re.escape(needle)}(?![a-z0-9])", haystack):
            spans.append((m.start(), m.end()))
    return spans


def highlight_html(text: str, tokens: list[str], max_len: int = 170, context: int = 46) -> str:
    """Return an HTML-escaped excerpt with <mark> around every token occurrence."""
    clean = re.sub(r"\s+", " ", text or "").strip()
    if not clean:
        return ""
    lowered = clean.lower()
    uniq = sorted({t for t in tokens if t}, key=len, reverse=True)
    first = -1
    for t in uniq:
        spans = _find_all(lowered, t)
        if spans:
            first = spans[0][0] if first < 0 else min(first, spans[0][0])
    if first < 0:
        excerpt = clean[:max_len]
        return html.escape(excerpt) + ("…" if len(clean) > max_len else "")
    start = max(0, first - context)
    end = min(len(clean), start + max_len)
    if end - start < max_len:
        start = max(0, end - max_len)
    excerpt = clean[start:end]
    ex_lower = excerpt.lower()
    spans = []
    for t in uniq:
        spans.extend(_find_all(ex_lower, t))
    spans.sort()
    merged: list[list[int]] = []
    for s, e in spans:
        if merged and s <= merged[-1][1]:
            merged[-1][1] = max(merged[-1][1], e)
        else:
            merged.append([s, e])
    parts: list[str] = []
    cursor = 0
    for s, e in merged:
        parts.append(html.escape(excerpt[cursor:s]))
        parts.append(f"<mark>{html.escape(excerpt[s:e])}</mark>")
        cursor = e
    parts.append(html.escape(excerpt[cursor:]))
    prefix = "…" if start > 0 else ""
    suffix = "…" if end < len(clean) else ""
    return prefix + "".join(parts) + suffix


# --------------------------------------------------------------------------- #
# Query
# --------------------------------------------------------------------------- #
def _fts_match(clause: str) -> str:
    # clause is built from tokens restricted to CJK / [a-z0-9_] only
    return clause


def _quote_tokens(tokens: list[str]) -> list[str]:
    quoted: list[str] = []
    for t in tokens:
        clean = t.replace(chr(34), "")
        # A single CJK character is indexed as part of bigrams, so prefix-match it.
        if len(clean) == 1 and CJK_RE.match(clean):
            quoted.append(f'"{clean}"*')
        else:
            quoted.append(f'"{clean}"')
    return quoted


def _run_query(conn: sqlite3.Connection, match: str, limit: int) -> list[sqlite3.Row]:
    # bm25 is "lower is better" (negative numbers); title weight is highest.
    sql = """
      SELECT s.id AS section_id, s.doc_id, s.anchor, s.heading, s.level, s.ordinal, s.text,
             s.title_tokens, s.heading_tokens, s.body_tokens,
             d.path, d.title AS doc_title, d.description, d.category, d.updated,
             bm25(sections_fts, 8.0, 4.0, 1.0) AS rank
      FROM sections_fts
      JOIN sections s ON s.id = sections_fts.rowid
      JOIN docs d ON d.id = s.doc_id
      WHERE sections_fts MATCH ?
      ORDER BY rank ASC
      LIMIT ?
    """
    return conn.execute(sql, (match, limit)).fetchall()


def search(conn: sqlite3.Connection, query: str, limit: int = 10, offset: int = 0) -> dict:
    t0 = time.perf_counter()
    query = (query or "").strip()
    limit = max(1, min(50, limit))
    offset = max(0, offset)
    tokens = tokenize(query)
    # de-duplicate while keeping order (repeated bigrams only add noise)
    seen: set[str] = set()
    uniq_tokens: list[str] = []
    for t in tokens:
        if t not in seen:
            seen.add(t)
            uniq_tokens.append(t)

    if not uniq_tokens:
        return {"query": query, "total": 0, "elapsedMs": 0, "results": [],
                "hint": "请输入要搜索的关键词" if query else ""}

    quoted = _quote_tokens(uniq_tokens)
    and_match = " AND ".join(quoted)
    rows = _run_query(conn, and_match, 400)
    mode = "and"
    if not rows and len(uniq_tokens) > 1:
        mode = "or"
        rows = _run_query(conn, " OR ".join(quoted), 400)

    groups: dict[int, dict] = {}
    order: list[int] = []
    for row in rows:
        did = row["doc_id"]
        if did not in groups:
            groups[did] = {"doc": row, "best": row, "sections": [], "score": row["rank"]}
            order.append(did)
        g = groups[did]
        if len(g["sections"]) < 6:
            g["sections"].append(row)

    total = len(order)
    page = order[offset : offset + limit]
    results = []
    for did in page:
        g = groups[did]
        best = g["best"]
        doc_title = g["doc"]["doc_title"]
        main = {
            "path": best["path"],
            "title": doc_title,
            "heading": best["heading"],
            "anchor": best["anchor"],
            "category": best["category"],
            "description": best["description"],
            "updated": best["updated"],
            "snippet": highlight_html(best["text"], uniq_tokens),
            "score": round(float(best["rank"]), 4),
            "subresults": [],
        }
        for sec in g["sections"]:
            if sec["section_id"] == best["section_id"]:
                continue
            main["subresults"].append({
                "heading": sec["heading"] or doc_title,
                "anchor": sec["anchor"],
                "snippet": highlight_html(sec["text"], uniq_tokens),
            })
            if len(main["subresults"]) >= 3:
                break
        results.append(main)

    return {
        "query": query,
        "mode": mode,
        "tokens": uniq_tokens,
        "total": total,
        "offset": offset,
        "limit": limit,
        "hasMore": offset + limit < total,
        "elapsedMs": round((time.perf_counter() - t0) * 1000, 1),
        "results": results,
    }


# --------------------------------------------------------------------------- #
# Doc listing / viewing
# --------------------------------------------------------------------------- #
def list_docs(conn: sqlite3.Connection) -> list[dict]:
    rows = conn.execute(
        "SELECT path,title,description,category,updated FROM docs ORDER BY category, title COLLATE NOCASE"
    ).fetchall()
    return [dict(r) for r in rows]


def get_doc(conn: sqlite3.Connection, path: str) -> dict | None:
    row = conn.execute(
        "SELECT id,path,title,description,category,updated,body FROM docs WHERE path = ?", (path,)
    ).fetchone()
    if not row:
        return None
    toc = [
        {"anchor": r["anchor"], "heading": r["heading"], "level": r["level"]}
        for r in conn.execute(
            "SELECT anchor,heading,level FROM sections WHERE doc_id = ? AND heading != '' ORDER BY ordinal",
            (row["id"],),
        )
    ]
    return {
        "path": row["path"],
        "title": row["title"],
        "description": row["description"],
        "category": row["category"],
        "updated": row["updated"],
        "html": render_markdown(row["body"]),
        "toc": toc,
    }


def status(conn: sqlite3.Connection) -> dict:
    docs = conn.execute("SELECT COUNT(*) FROM docs").fetchone()[0]
    sections = conn.execute("SELECT COUNT(*) FROM sections").fetchone()[0]
    meta = {r["key"]: r["value"] for r in conn.execute("SELECT key,value FROM meta")}
    return {"docs": docs, "sections": sections, "meta": meta}