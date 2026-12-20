"""Safe local image/asset resolution for library content directories.

Shared rules (mirrored in Rust `src-tauri/src/assets.rs`):
- Relative markdown paths are resolved against the current document's directory.
- Paths may not escape the library content root or reference hidden `.files`.
- Only image types are served through `/api/asset`.
"""

from __future__ import annotations

import posixpath
import re
import urllib.parse
from pathlib import Path

MAX_ASSET_BYTES = 25 * 1024 * 1024

IMAGE_MIME = {
    ".png": "image/png",
    ".jpg": "image/jpeg",
    ".jpeg": "image/jpeg",
    ".gif": "image/gif",
    ".webp": "image/webp",
    ".svg": "image/svg+xml",
    ".bmp": "image/bmp",
    ".ico": "image/x-icon",
    ".avif": "image/avif",
}

_SCHEME_RE = re.compile(r"^[A-Za-z][A-Za-z0-9+.-]*:")


class AssetError(ValueError):
    pass


def _decode_percent(text: str) -> str:
    try:
        return urllib.parse.unquote(text)
    except Exception:  # noqa: BLE001
        return text


def _normalize_relative(doc_path: str, raw_url: str) -> str | None:
    """Resolve a relative URL to a normalized content-root-relative POSIX path."""
    url = (raw_url or "").strip()
    if not url or url.startswith("//") or _SCHEME_RE.match(url):
        return None
    url = re.split(r"[?#]", url, 1)[0]
    url = _decode_percent(url).strip()
    if not url:
        return None
    url = url.replace("\\", "/")
    if url.startswith("/"):
        joined = url.lstrip("/")
    else:
        base = posixpath.dirname((doc_path or "").replace("\\", "/"))
        joined = posixpath.join(base, url) if base else url
    norm = posixpath.normpath(joined)
    if norm in ("", ".", "..") or norm.startswith("../") or norm.startswith("/"):
        return None
    parts = norm.split("/")
    if any(not part or part in (".", "..") or part.startswith(".") for part in parts):
        return None
    return norm


def normalize_image_path(doc_path: str, raw_url: str) -> str | None:
    """Return a safe content-relative image path, or None when not a local image."""
    rel = _normalize_relative(doc_path, raw_url)
    if not rel:
        return None
    if posixpath.splitext(rel.lower())[1] not in IMAGE_MIME:
        return None
    return rel


def normalize_doc_link_path(doc_path: str, raw_url: str) -> tuple[str, str] | None:
    """Resolve a relative `.md`/`.markdown` link to (content path, anchor)."""
    url = (raw_url or "").strip()
    if not url:
        return None
    base, _, fragment = url.partition("#")
    rel = _normalize_relative(doc_path, base)
    if not rel:
        return None
    if posixpath.splitext(rel.lower())[1] not in (".md", ".markdown"):
        return None
    anchor = _decode_percent(fragment).strip()
    return rel, anchor


def is_external_image_url(url: str) -> bool:
    u = (url or "").strip()
    if u.startswith("//"):
        return True
    return bool(re.match(r"^https?://", u, re.I))


def is_safe_data_image(url: str) -> bool:
    return bool(re.match(r"^data:image/(?:png|jpe?g|gif|webp|svg\+xml|bmp|avif);base64,", (url or "").strip(), re.I))


def load_asset(content_dir: Path, rel: str) -> tuple[str, bytes]:
    """Read an image asset from a library content directory with path checks."""
    root = Path(content_dir).resolve()
    raw = (rel or "").strip().replace("\\", "/")
    if not raw or raw.startswith("/") or raw.startswith("//"):
        raise AssetError("资源路径无效")
    norm = posixpath.normpath(raw)
    parts = norm.split("/")
    if (
        norm in ("", ".", "..")
        or norm.startswith("../")
        or any(not part or part in (".", "..") or part.startswith(".") for part in parts)
    ):
        raise AssetError("资源路径无效")
    mime = IMAGE_MIME.get(posixpath.splitext(norm.lower())[1])
    if not mime:
        raise AssetError("不支持的资源类型（仅支持图片）")
    candidate = (root / Path(*parts)).resolve()
    try:
        candidate.relative_to(root)
    except ValueError:
        raise AssetError("资源路径越界") from None
    if not candidate.is_file():
        raise AssetError("资源不存在")
    size = candidate.stat().st_size
    if size > MAX_ASSET_BYTES:
        raise AssetError(f"资源过大（上限 {MAX_ASSET_BYTES // (1024 * 1024)} MB）")
    return mime, candidate.read_bytes()