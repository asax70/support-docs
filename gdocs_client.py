"""Fetch public Google Docs documents directly from the client (stdlib only).

The client exports a public Google Doc as Markdown via

    https://docs.google.com/document/d/<id>/export?format=md

then stores it under the selected library's content directory with YAML
frontmatter and records it in ``.client-imports.json`` so manifest updates do
not wipe locally imported documents.
"""

from __future__ import annotations

import datetime as _dt
import json
import os
import re
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

CLIENT_IMPORTS_FILE = ".client-imports.json"
MAX_DOC_BYTES = 20 * 1024 * 1024
DEFAULT_EXPORT_BASE = "https://docs.google.com/document/d"
USER_AGENT = (
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 "
    "(KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 SupportDocs/1.1"
)
DOC_ID_RE = re.compile(r"^[A-Za-z0-9_-]{10,200}$")
DOCS_PATH_RE = re.compile(r"^/document/(?:u/\d+/)?(?:a/[^/]+/)?d/([A-Za-z0-9_-]{10,})")
DRIVE_PATH_RE = re.compile(r"^/file/d/([A-Za-z0-9_-]{10,})")
DEF_IMAGE_RE = re.compile(r"^\s*\[([^\]]+)\]:\s*<?data:image/")
REF_IMAGE_RE = re.compile(r"!\[[^\]]*\]\[([^\]]+)\]")
INLINE_DATA_IMAGE_RE = re.compile(r"!\[[^\]]*\]\(<?data:image/[^)]*\)")
HTML_DATA_IMAGE_RE = re.compile(r"<data:image/[^>]*>")


class GdocsError(RuntimeError):
    """User-facing Google Docs import error."""


def export_base() -> str:
    raw = (os.environ.get("SUPPORTDOCS_GDOCS_EXPORT_BASE") or "").strip().rstrip("/")
    return raw or DEFAULT_EXPORT_BASE


def parse_doc_id(url_or_id: str) -> str:
    text = str(url_or_id or "").strip()
    if not text:
        raise GdocsError("Google 文档链接不能为空")
    if DOC_ID_RE.fullmatch(text):
        return text
    if text.startswith(("http://", "https://")):
        normalized = text
    elif text.startswith(("docs.google.com/", "drive.google.com/")):
        normalized = "https://" + text
    else:
        raise GdocsError(
            "无法从链接中识别 Google 文档 ID：请粘贴类似 https://docs.google.com/document/d/<ID>/edit 的分享链接"
        )
    parsed = urllib.parse.urlparse(normalized)
    host = (parsed.hostname or "").lower()
    path = parsed.path or ""
    if host == "docs.google.com":
        if "/document/d/e/" in path:
            raise GdocsError(
                "不支持已发布到 Web 的 Google 文档链接（/document/d/e/...），请使用分享链接：https://docs.google.com/document/d/<文档ID>/edit"
            )
        m = DOCS_PATH_RE.match(path)
        if m:
            return m.group(1)
        raise GdocsError(
            "无法从链接中识别 Google 文档 ID：请使用 https://docs.google.com/document/d/<文档ID>/edit 形式的链接"
        )
    if host == "drive.google.com":
        m = DRIVE_PATH_RE.match(path)
        if m:
            return m.group(1)
        if path == "/open":
            qs = urllib.parse.parse_qs(parsed.query)
            candidate = (qs.get("id") or [""])[0]
            if DOC_ID_RE.fullmatch(candidate):
                return candidate
        raise GdocsError("无法从 Google Drive 链接中识别文档 ID：请使用 Google 文档的分享链接")
    raise GdocsError("链接不是 Google 文档链接：仅支持 docs.google.com/document/d/... 分享链接")


def _strip_md_extension(name: str) -> str:
    trimmed = name.strip()
    lower = trimmed.lower()
    for suffix in (".markdown", ".md"):
        if lower.endswith(suffix):
            return trimmed[: -len(suffix)].strip()
    return trimmed


def _strip_inline_title(md: str) -> str:
    text = re.sub(r"\\([\\`*_{}\[\]()#+\-.!])", r"\1", md)
    for token in ("**", "__", "~~", "`"):
        text = text.replace(token, "")
    return re.sub(r"\s+", " ", text.strip()).strip()


def _filename_from_disposition(header: str | None) -> str | None:
    if not header:
        return None
    parts = [p.strip() for p in header.split(";")[1:]]
    for part in parts:
        lower = part.lower()
        if lower.startswith("filename*="):
            raw = part[10:].strip().strip('"')
            encoded = raw.split("''", 1)[1] if "''" in raw else raw
            name = urllib.parse.unquote(encoded)
            if name.strip():
                return name
    for part in parts:
        lower = part.lower()
        if lower.startswith("filename="):
            name = part[9:].strip().strip('"').strip("'")
            if name:
                return urllib.parse.unquote(name)
    return None


def extract_title(markdown: str, disposition: str | None, doc_id: str) -> str:
    raw_name = _filename_from_disposition(disposition)
    if raw_name:
        cleaned = _strip_inline_title(_strip_md_extension(raw_name))
        if cleaned:
            return _truncate(cleaned, 120)
    m = re.search(r"(?m)^\s{0,3}#{1,3}\s+(.+?)\s*#*\s*$", markdown)
    if m:
        cleaned = _strip_inline_title(m.group(1))
        if cleaned:
            return _truncate(cleaned, 120)
    return f"Google 文档-{doc_id[:8]}"


def _truncate(text: str, max_len: int) -> str:
    if len(text) <= max_len:
        return text
    return text[:max_len].rstrip()


def sanitize_google_markdown(raw: str) -> str:
    text = raw.lstrip("\ufeff").replace("\r\n", "\n").replace("\r", "\n")
    definitions: set[str] = set()
    kept: list[str] = []
    for line in text.split("\n"):
        m = DEF_IMAGE_RE.match(line)
        if m:
            definitions.add(m.group(1))
            continue
        kept.append(line)
    out: list[str] = []
    for line in kept:
        if definitions:
            line = REF_IMAGE_RE.sub(lambda m: "*[图片]*" if m.group(1) in definitions else m.group(0), line)
        line = INLINE_DATA_IMAGE_RE.sub("*[图片]*", line)
        line = HTML_DATA_IMAGE_RE.sub("*[图片]*", line)
        out.append(line)
    joined = "\n".join(out).strip()
    return re.sub(r"\n{3,}", "\n\n", joined).strip()


def _sanitize_filename(name: str, fallback: str) -> str:
    cleaned = re.sub(r'[\\/:*?"<>|\x00-\x1f]+', "", str(name or ""))
    cleaned = re.sub(r"\s+", " ", cleaned).strip().strip(".")
    if len(cleaned) > 80:
        cleaned = cleaned[:80].rstrip()
    cleaned = cleaned.strip().strip(".")
    if not cleaned:
        cleaned = fallback
    if cleaned.lower() in {
        "con", "prn", "aux", "nul",
        "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9",
        "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
    }:
        cleaned += "-doc"
    return cleaned


def _sanitize_category(value: str) -> str | None:
    normalized = str(value or "").strip().replace("\\", "/")
    if not normalized:
        return None
    parts: list[str] = []
    for part in normalized.split("/"):
        p = part.strip()
        if not p or p == ".":
            continue
        if p == "..":
            return None
        cleaned = _sanitize_filename(p, "")
        if cleaned:
            parts.append(_truncate(cleaned, 40))
    return "/".join(parts) if parts else None


def normalize_rel_path(rel_path: str) -> str:
    raw = str(rel_path or "").strip().replace("\\", "/")
    if not raw:
        raise GdocsError("导入路径不能为空")
    if raw.startswith("/"):
        raise GdocsError("导入路径必须是数据库内的相对路径")
    parts: list[str] = []
    for part in raw.split("/"):
        p = part.strip()
        if not p or p == ".":
            continue
        if p == ".." or ":" in p or re.search(r'[\x00-\x1f*?"<>|]', p):
            raise GdocsError(f"非法导入路径：{rel_path}")
        parts.append(p)
    if not parts:
        raise GdocsError("导入路径不能为空")
    last = parts[-1]
    lower = last.lower()
    if not lower.endswith((".md", ".markdown")):
        if "." in last:
            raise GdocsError("导入路径必须是 Markdown 文件（.md）")
        parts[-1] = last + ".md"
    return "/".join(parts)


def _unique_path(content_dir: Path, base_rel: str) -> str:
    if not (content_dir / base_rel).exists():
        return base_rel
    stem, dot, ext = base_rel.rpartition(".")
    if not dot:
        stem, ext = base_rel, ""
    for n in range(2, 10000):
        candidate = f"{stem}-{n}{dot}{ext}"
        if not (content_dir / candidate).exists():
            return candidate
    return f"{stem}-{int(datetime.datetime.now().timestamp())}{dot}{ext}"


def load_client_imports(content_dir: Path) -> list[dict]:
    path = Path(content_dir) / CLIENT_IMPORTS_FILE
    if not path.is_file():
        return []
    try:
        data = json.loads(path.read_text(encoding="utf-8-sig"))
    except (OSError, json.JSONDecodeError):
        return []
    raw = data.get("imports") if isinstance(data, dict) else None
    if not isinstance(raw, list):
        return []
    out: list[dict] = []
    for item in raw:
        if not isinstance(item, dict):
            continue
        if not str(item.get("path") or "").strip() or not str(item.get("source_id") or "").strip():
            continue
        out.append({
            "path": str(item.get("path") or ""),
            "source": str(item.get("source") or ""),
            "source_id": str(item.get("source_id") or ""),
            "source_url": str(item.get("source_url") or ""),
            "title": str(item.get("title") or ""),
            "imported_at": str(item.get("imported_at") or ""),
        })
    return out


def has_client_imports(content_dir: Path) -> bool:
    return bool(load_client_imports(content_dir))


def _save_client_imports(content_dir: Path, imports: list[dict]) -> None:
    path = Path(content_dir) / CLIENT_IMPORTS_FILE
    if not imports:
        try:
            path.unlink()
        except OSError:
            pass
        return
    Path(content_dir).mkdir(parents=True, exist_ok=True)
    payload = json.dumps({"imports": imports}, ensure_ascii=False, indent=2) + "\n"
    tmp = path.with_name(path.name + f".tmp-{os.getpid()}")
    tmp.write_text(payload, encoding="utf-8")
    os.replace(tmp, path)


def preserve_client_imports(old_content: Path, new_content: Path, manifest_paths: set[str]) -> None:
    """Copy locally imported documents into a freshly extracted manifest stage."""
    imports = load_client_imports(old_content)
    if not imports:
        return
    kept: list[dict] = []
    for entry in imports:
        try:
            rel = normalize_rel_path(entry["path"])
        except GdocsError:
            continue
        if rel in manifest_paths:
            continue
        src = Path(old_content) / rel
        if not src.is_file():
            continue
        dst = Path(new_content) / rel
        dst.parent.mkdir(parents=True, exist_ok=True)
        dst.write_bytes(src.read_bytes())
        kept.append({**entry, "path": rel})
    if kept:
        _save_client_imports(Path(new_content), kept)


def _opener_for(url: str) -> urllib.request.OpenerDirector:
    """Build an opener that respects the desktop's system/env proxy settings."""
    host = (urllib.parse.urlparse(url).hostname or "").lower()
    if host in ("127.0.0.1", "localhost", "::1"):
        return urllib.request.build_opener(urllib.request.ProxyHandler({}))
    proxies: dict[str, str] = {}
    if os.name == "nt":
        try:
            proxies.update(urllib.request.getproxies_registry())
        except Exception:  # noqa: BLE001
            pass
    try:
        env_proxies = urllib.request.getproxies_environment()
    except Exception:  # noqa: BLE001
        env_proxies = {}
    for key in ("http", "https"):
        if env_proxies.get(key):
            proxies[key] = env_proxies[key]
    if env_proxies.get("all"):
        proxies.setdefault("http", env_proxies["all"])
        proxies.setdefault("https", env_proxies["all"])
    return urllib.request.build_opener(urllib.request.ProxyHandler(proxies))


def _fetch_markdown(doc_id: str, base: str) -> tuple[str, str | None]:
    url = f"{base}/{doc_id}/export?format=md"
    req = urllib.request.Request(
        url,
        headers={
            "User-Agent": USER_AGENT,
            "Accept": "text/markdown, text/plain;q=0.9, */*;q=0.5",
        },
        method="GET",
    )
    opener = _opener_for(url)
    try:
        with opener.open(req, timeout=45) as resp:
            final = urllib.parse.urlparse(resp.geturl())
            host = (final.hostname or "").lower()
            path_lower = (final.path or "").lower()
            if host.endswith("accounts.google.com") or (
                host.endswith("google.com") and ("servicelogin" in path_lower or "/signin" in path_lower)
            ):
                raise GdocsError("无法导出该 Google 文档：它可能未设置为「知道链接的任何人可查看」，或需要登录访问")
            ctype = (resp.headers.get("Content-Type") or "").lower()
            if "text/html" in ctype or "application/xhtml" in ctype:
                raise GdocsError("无法导出该 Google 文档：它可能未设置为「知道链接的任何人可查看」，或需要登录访问")
            try:
                clen = int(resp.headers.get("Content-Length") or 0)
            except ValueError:
                clen = 0
            if clen > MAX_DOC_BYTES:
                raise GdocsError("文档过大（导出内容超过 20 MB），无法导入")
            chunks: list[bytes] = []
            total = 0
            while True:
                chunk = resp.read(65536)
                if not chunk:
                    break
                total += len(chunk)
                if total > MAX_DOC_BYTES:
                    raise GdocsError("文档过大（导出内容超过 20 MB），无法导入")
                chunks.append(chunk)
            disposition = resp.headers.get("Content-Disposition")
    except GdocsError:
        raise
    except urllib.error.HTTPError as e:
        status = e.code
        if status in (401, 403):
            msg = f"无法访问该 Google 文档（HTTP {status}）：请确认文档已设置为「知道链接的任何人可查看」"
        elif status == 404:
            msg = "找不到该 Google 文档（HTTP 404）：请检查链接是否正确，或文档已被删除"
        elif status == 429:
            msg = "Google 暂时限制了请求频率（HTTP 429），请稍后重试"
        elif 500 <= status <= 599:
            msg = f"Google 文档服务暂时不可用（HTTP {status}），请稍后重试"
        else:
            msg = f"Google 文档导出失败（HTTP {status}）"
        raise GdocsError(msg) from None
    except urllib.error.URLError as e:
        raise GdocsError(f"无法连接 Google 文档服务，请检查网络后重试（{e.reason}）") from None
    except (TimeoutError, OSError) as e:
        raise GdocsError(f"无法连接 Google 文档服务，请检查网络后重试（{e}）") from None
    raw = b"".join(chunks).decode("utf-8", errors="replace").lstrip("\ufeff")
    head = raw.lstrip()[:64].lower()
    if head.startswith("<!doctype html") or head.startswith("<html"):
        raise GdocsError("无法导出该 Google 文档：它可能未设置为「知道链接的任何人可查看」，或需要登录访问")
    return raw, disposition


def _compose_document(meta: list[tuple[str, str]], body: str) -> str:
    lines = ["---"]
    for key, value in meta:
        val = str(value).strip()
        if not val:
            continue
        lines.append(f"{key}: {json.dumps(val, ensure_ascii=False)}")
    lines.extend(["---", "", body.strip(), ""])
    return "\n".join(lines)


def _build_import_result(
    content_dir: Path,
    payload: dict,
    doc_id: str,
    raw_markdown: str,
    title_hint: str | None,
) -> dict:
    content_dir = Path(content_dir)
    markdown = sanitize_google_markdown(raw_markdown)
    if not markdown.strip():
        raise GdocsError("Google 文档内容为空，或无法解析导出内容")
    fetched_title = extract_title(markdown, title_hint, doc_id)
    custom_title = str(payload.get("title") or "").strip().replace("\r", " ").replace("\n", " ")
    title = _truncate(custom_title, 120) if custom_title else fetched_title
    if not title.strip():
        raise GdocsError("文档标题不能为空")
    source_url = f"https://docs.google.com/document/d/{doc_id}/edit"

    imports = load_client_imports(content_dir)
    existing = next((i for i in imports if i.get("source") == "gdocs" and i.get("source_id") == doc_id), None)

    explicit_raw = str(payload.get("path") or "").strip()
    explicit_path = normalize_rel_path(explicit_raw) if explicit_raw else None
    category_clean = _sanitize_category(str(payload.get("category") or ""))

    fallback_name = f"Google文档-{doc_id[:8]}"
    if explicit_path:
        target = content_dir / explicit_path
        if target.exists():
            same_old = False
            if existing:
                try:
                    same_old = normalize_rel_path(existing["path"]) == explicit_path
                except GdocsError:
                    same_old = False
            if not same_old:
                raise GdocsError(f"目标文件已存在：{explicit_path}（请更换分类或标题，或修改已有文档）")
        rel_path = explicit_path
    elif existing and (content_dir / existing["path"]).is_file():
        try:
            rel_path = normalize_rel_path(existing["path"])
        except GdocsError:
            rel_path = None
        if not rel_path:
            cat = category_clean or "导入"
            base = f"{cat}/{_sanitize_filename(title, fallback_name)}.md"
            rel_path = _unique_path(content_dir, base)
    else:
        cat = category_clean or "导入"
        base = f"{cat}/{_sanitize_filename(title, fallback_name)}.md"
        rel_path = _unique_path(content_dir, base)

    if category_clean:
        category = category_clean
    elif "/" in rel_path:
        category = _sanitize_category(rel_path.rsplit("/", 1)[0]) or "导入"
    else:
        category = "导入"

    description = "Google 文档 · 客户端抓取导入"
    today = _dt.date.today().isoformat()
    meta = [
        ("title", title),
        ("category", category),
        ("description", description),
        ("updated", today),
        ("source", "gdocs"),
        ("source_id", doc_id),
        ("source_url", source_url),
    ]
    document = _compose_document(meta, markdown)
    target = content_dir / rel_path
    target.parent.mkdir(parents=True, exist_ok=True)
    tmp = target.with_name(target.name + f".tmp-{os.getpid()}")
    tmp.write_text(document, encoding="utf-8")
    os.replace(tmp, target)

    old_path = existing.get("path") if existing else None
    imports = [
        i for i in imports
        if not (i.get("source") == "gdocs" and i.get("source_id") == doc_id)
    ]
    imports.append({
        "path": rel_path,
        "source": "gdocs",
        "source_id": doc_id,
        "source_url": source_url,
        "title": title,
        "imported_at": today,
    })
    _save_client_imports(content_dir, imports)

    if old_path:
        try:
            old_rel = normalize_rel_path(old_path)
        except GdocsError:
            old_rel = ""
        if old_rel and old_rel != rel_path and not any(i.get("path") == old_rel for i in imports):
            old_file = content_dir / old_rel
            if old_file.is_file():
                try:
                    old_file.unlink()
                except OSError:
                    pass

    return {
        "ok": True,
        "updated": existing is not None,
        "doc": {
            "path": rel_path,
            "title": title,
            "category": category,
            "description": description,
            "source": "gdocs",
            "sourceId": doc_id,
            "sourceUrl": source_url,
        },
    }


def import_from_payload(content_dir: Path, payload: dict) -> dict:
    if not isinstance(payload, dict):
        raise GdocsError("请求体必须是 JSON 对象")
    doc_id = parse_doc_id(str(payload.get("url") or ""))
    raw, disposition = _fetch_markdown(doc_id, export_base())
    return _build_import_result(content_dir, payload, doc_id, raw, disposition)


def import_from_markdown_for_test(
    content_dir: Path,
    payload: dict,
    doc_id: str,
    markdown: str,
    title_hint: str | None = None,
) -> dict:
    return _build_import_result(content_dir, payload, doc_id, markdown, title_hint)