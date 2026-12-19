"""Shared helpers for external document importers (stdlib only)."""

from __future__ import annotations

import json
import os
import re
import urllib.error
import urllib.request
from pathlib import Path

USER_AGENT = "local-docs-importer/1.0"


class ImportFailure(RuntimeError):
    """User-facing import error."""


def request_bytes(
    method: str,
    url: str,
    *,
    headers: dict[str, str] | None = None,
    data: bytes | None = None,
    timeout: int = 60,
) -> bytes:
    hdrs = {"User-Agent": USER_AGENT, **(headers or {})}
    req = urllib.request.Request(url, data=data, headers=hdrs, method=method)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            return resp.read()
    except urllib.error.HTTPError as e:
        detail = e.read().decode("utf-8", errors="replace")[:600]
        raise ImportFailure(f"HTTP {e.code} {method} {url}: {detail}") from None
    except urllib.error.URLError as e:
        raise ImportFailure(f"无法连接 {url}: {e.reason}") from None


def request_json(
    method: str,
    url: str,
    *,
    headers: dict[str, str] | None = None,
    body: dict | None = None,
    form: dict | None = None,
    timeout: int = 60,
) -> dict:
    hdrs = dict(headers or {})
    data = None
    if body is not None:
        data = json.dumps(body, ensure_ascii=False).encode("utf-8")
        hdrs.setdefault("Content-Type", "application/json; charset=utf-8")
    elif form is not None:
        from urllib.parse import urlencode

        data = urlencode(form).encode("utf-8")
        hdrs.setdefault("Content-Type", "application/x-www-form-urlencoded")
    raw = request_bytes(method, url, headers=hdrs, data=data, timeout=timeout)
    try:
        return json.loads(raw.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as e:
        raise ImportFailure(f"接口返回了无法解析的 JSON：{url} ({e})") from None


def _yaml_scalar(value) -> str:
    text = str(value).replace("\r", " ").replace("\n", " ").strip()
    return json.dumps(text, ensure_ascii=False)


def compose_document(meta: dict, body: str) -> str:
    """Build a Markdown file with YAML frontmatter understood by search_core."""
    order = [
        "title",
        "category",
        "description",
        "updated",
        "source",
        "source_id",
        "source_url",
        "source_revision",
    ]
    lines = ["---"]
    for key in order:
        value = meta.get(key)
        if value is None or str(value).strip() == "":
            continue
        lines.append(f"{key}: {_yaml_scalar(value)}")
    lines.extend(["---", "", body.strip(), ""])
    return "\n".join(lines)


def normalize_rel_path(rel_path: str) -> Path:
    raw = str(rel_path or "").replace("\\", "/").strip()
    if not raw:
        raise ImportFailure("输出路径 path 不能为空")
    rel = Path(raw)
    if rel.is_absolute() or ".." in rel.parts or ":" in raw.split("/")[0]:
        raise ImportFailure(f"非法输出路径：{rel_path}")
    if not rel.suffix:
        rel = rel.with_name(rel.name + ".md")
    if rel.suffix.lower() not in (".md", ".markdown"):
        raise ImportFailure(f"输出路径必须是 Markdown 文件：{rel_path}")
    return rel


def safe_filename(name: str, fallback: str = "document") -> str:
    text = re.sub(r'[\\/:*?"<>|\x00-\x1f]+', "", str(name or "")).strip().strip(".")
    return text or fallback


def content_dir_for(library_dir: Path, library_id: str) -> Path:
    return Path(library_dir) / library_id / "content"


def write_document(library_dir: Path, library_id: str, rel_path: str, markdown: str) -> Path:
    """Atomically write an imported document under libraries/<id>/content/."""
    content_dir = content_dir_for(library_dir, library_id).resolve()
    rel = normalize_rel_path(rel_path)
    target = (content_dir / rel).resolve()
    try:
        target.relative_to(content_dir)
    except ValueError:
        raise ImportFailure(f"输出路径越界：{rel_path}") from None
    target.parent.mkdir(parents=True, exist_ok=True)
    tmp = target.with_name(target.name + f".tmp-{os.getpid()}")
    tmp.write_text(markdown, encoding="utf-8")
    os.replace(tmp, target)
    return target