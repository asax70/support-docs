"""Import explicitly configured Feishu / Google Docs documents into local libraries.

Usage:
  python import_docs.py --list
  python import_docs.py                         # all enabled entries in sources.json
  python import_docs.py --only feishu-guide     # one configured document
  python import_docs.py --source feishu --url https://xxx.feishu.cn/docx/xxxx \
      --library local-docs --path 入门/项目说明.md --category 入门

Credentials are read from environment variables (see importers/feishu.py and
importers/gdocs.py). Imported files are written under libraries/<library>/content/.
"""

from __future__ import annotations

import argparse
import json
import sys
from datetime import datetime, timezone
from pathlib import Path

from importers.base import (
    ImportFailure,
    compose_document,
    content_dir_for,
    normalize_rel_path,
    safe_filename,
    write_document,
)

ROOT = Path(__file__).resolve().parent
DEFAULT_CONFIG = ROOT / "sources.json"
LIBRARIES_DIR = ROOT / "libraries"
REGISTRY_PATH = ROOT / "libraries.json"


def load_config(path: Path) -> list[dict]:
    if not path.is_file():
        raise ImportFailure(f"找不到配置文件：{path}（可复制 sources.example.json 为 sources.json）")
    try:
        data = json.loads(path.read_text(encoding="utf-8-sig"))
    except json.JSONDecodeError as e:
        raise ImportFailure(f"配置文件不是合法 JSON：{path} ({e})") from None
    docs = data.get("documents")
    if not isinstance(docs, list):
        raise ImportFailure(f"配置文件缺少 documents 数组：{path}")
    entries: list[dict] = []
    seen_ids: set[str] = set()
    for idx, raw in enumerate(docs):
        if not isinstance(raw, dict):
            raise ImportFailure(f"documents[{idx}] 必须是对象")
        source = str(raw.get("source") or "").strip().lower()
        if source not in ("feishu", "gdocs"):
            raise ImportFailure(f"documents[{idx}].source 只能是 feishu 或 gdocs，当前为 {source!r}")
        url = str(raw.get("url") or "").strip()
        if not url:
            raise ImportFailure(f"documents[{idx}] 缺少 url（指定要抓取的文档链接或 id）")
        entry = dict(raw)
        entry["source"] = source
        entry["url"] = url
        entry_id = str(raw.get("id") or f"{source}-{idx + 1}").strip()
        if entry_id in seen_ids:
            raise ImportFailure(f"documents 中的 id 重复：{entry_id}")
        seen_ids.add(entry_id)
        entry["id"] = entry_id
        entry.setdefault("library", "local-docs")
        entry.setdefault("category", "未分类")
        entry.setdefault("enabled", True)
        entries.append(entry)
    return entries


def registered_library_ids() -> set[str] | None:
    if not REGISTRY_PATH.is_file():
        return None
    try:
        data = json.loads(REGISTRY_PATH.read_text(encoding="utf-8-sig"))
        return {str(x.get("id")) for x in data.get("libraries", []) if isinstance(x, dict) and x.get("id")}
    except (OSError, json.JSONDecodeError):
        return None


def fetch_one(entry: dict) -> dict:
    source = entry["source"]
    title = entry.get("title") or None
    if source == "feishu":
        from importers.feishu import fetch_document
    elif source == "gdocs":
        from importers.gdocs import fetch_document
    else:
        raise ImportFailure(f"未知来源：{source}")
    return fetch_document(entry["url"], title_override=title)


def output_rel_path(entry: dict, fetched: dict) -> str:
    configured = str(entry.get("path") or "").strip()
    if configured:
        return normalize_rel_path(configured).as_posix()
    category = str(entry.get("category") or "未分类").strip() or "未分类"
    filename = safe_filename(fetched.get("title") or fetched.get("source_id") or entry["id"], entry["id"])
    return normalize_rel_path(f"{category}/{filename}.md").as_posix()


def import_entry(entry: dict, *, dry_run: bool = False) -> dict:
    lib_id = str(entry.get("library") or "local-docs")
    registered = registered_library_ids()
    if registered is not None and lib_id not in registered:
        raise ImportFailure(
            f"数据库 {lib_id!r} 未在 libraries.json 中注册（已注册：{', '.join(sorted(registered)) or '无'}）"
        )

    fetched = fetch_one(entry)
    rel_path = output_rel_path(entry, fetched)
    now = datetime.now(timezone.utc)
    meta = {
        "title": fetched.get("title") or entry.get("title") or "未命名文档",
        "category": entry.get("category") or "未分类",
        "description": entry.get("description") or "",
        "updated": now.strftime("%Y-%m-%d"),
        "source": entry["source"],
        "source_id": fetched.get("source_id") or "",
        "source_url": fetched.get("source_url") or entry["url"],
        "source_revision": fetched.get("revision") or "",
    }
    markdown = compose_document(meta, fetched.get("body") or "")
    result = {
        "id": entry["id"],
        "source": entry["source"],
        "library": lib_id,
        "path": rel_path,
        "title": meta["title"],
        "revision": meta["source_revision"],
        "bytes": len(markdown.encode("utf-8")),
    }
    if dry_run:
        result["status"] = "dry-run"
        return result

    content_dir = content_dir_for(LIBRARIES_DIR, lib_id)
    target = (content_dir / rel_path).resolve()
    old = target.read_text(encoding="utf-8") if target.is_file() else None
    if old == markdown:
        result["status"] = "unchanged"
        return result
    write_document(LIBRARIES_DIR, lib_id, rel_path, markdown)
    result["status"] = "updated"
    return result


def main() -> None:
    ap = argparse.ArgumentParser(description="Import specified Feishu / Google Docs documents into local libraries")
    ap.add_argument("--config", default=str(DEFAULT_CONFIG), help="sources.json path")
    ap.add_argument("--list", action="store_true", help="list configured documents and exit")
    ap.add_argument("--only", action="append", default=[], help="import only these configured ids (repeatable or comma-separated)")
    ap.add_argument("--source", choices=["feishu", "gdocs"], help="filter configured entries, or specify source with --url")
    ap.add_argument("--url", help="one-off document url/token (requires --source)")
    ap.add_argument("--library", default="local-docs", help="one-off target library id")
    ap.add_argument("--path", default="", help="one-off output path under the library content/ directory")
    ap.add_argument("--category", default="未分类", help="one-off category")
    ap.add_argument("--title", default="", help="optional title override (one-off or config)")
    ap.add_argument("--dry-run", action="store_true", help="fetch and convert but do not write files")
    args = ap.parse_args()

    try:
        if args.url:
            if not args.source:
                raise ImportFailure("使用 --url 一次性导入时必须同时指定 --source feishu|gdocs")
            entries = [{
                "id": f"adhoc-{args.source}",
                "source": args.source,
                "url": args.url,
                "library": args.library,
                "path": args.path,
                "category": args.category,
                "title": args.title,
                "enabled": True,
            }]
        else:
            entries = load_config(Path(args.config))
    except ImportFailure as e:
        print(json.dumps({"ok": False, "error": str(e)}, ensure_ascii=False, indent=2))
        sys.exit(2)

    if args.list:
        listing = [
            {
                "id": e["id"],
                "source": e["source"],
                "library": e.get("library"),
                "path": e.get("path") or "(自动生成)",
                "url": e.get("url"),
                "enabled": bool(e.get("enabled", True)),
            }
            for e in entries
        ]
        print(json.dumps({"ok": True, "count": len(listing), "documents": listing}, ensure_ascii=False, indent=2))
        return

    only = {x.strip() for chunk in args.only for x in chunk.split(",") if x.strip()}
    selected: list[dict] = []
    for entry in entries:
        if only and entry["id"] not in only:
            continue
        if not entry.get("enabled", True) and not (only and entry["id"] in only):
            continue
        if args.source and not args.url and entry["source"] != args.source:
            continue
        selected.append(entry)
    if only:
        missing = only - {e["id"] for e in entries}
        if missing:
            print(json.dumps({"ok": False, "error": f"配置中不存在这些文档 id：{', '.join(sorted(missing))}"}, ensure_ascii=False, indent=2))
            sys.exit(2)
    if not selected:
        print(json.dumps({"ok": False, "error": "没有匹配的文档可导入；用 --list 查看 sources.json 中的配置"}, ensure_ascii=False, indent=2))
        sys.exit(1)

    results: list[dict] = []
    errors: list[dict] = []
    for entry in selected:
        try:
            results.append(import_entry(entry, dry_run=args.dry_run))
        except Exception as e:  # noqa: BLE001
            errors.append({"id": entry.get("id"), "source": entry.get("source"), "error": str(e)})
    summary = {
        "ok": not errors,
        "dryRun": bool(args.dry_run),
        "imported": results,
        "errors": errors,
        "hint": "内容已写入 content 目录；重新打包发布后客户端检查更新即可看到。",
    }
    print(json.dumps(summary, ensure_ascii=False, indent=2))
    sys.exit(0 if not errors else 1)


if __name__ == "__main__":
    main()