"""Validate a Support Docs content repository.

Examples:
  python validate.py
  python validate.py --content path/to/content
  python validate.py --libraries path/to/libraries --registry libraries.json --json
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

import assets
import search_core

ROOT = Path(__file__).resolve().parent
LIBRARY_ID_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_-]*$")
MARKDOWN_EXT = {".md", ".markdown"}


def validate_content_dir(content_dir: Path) -> dict:
    content_dir = Path(content_dir)
    errors: list[str] = []
    warnings: list[str] = []
    files_checked = 0
    if not content_dir.is_dir():
        return {
            "content": str(content_dir),
            "filesChecked": 0,
            "errors": [f"内容目录不存在: {content_dir}"],
            "warnings": [],
        }
    for path in sorted(content_dir.rglob("*")):
        if not path.is_file():
            continue
        rel = path.relative_to(content_dir).as_posix()
        if any(part.startswith(".") for part in rel.split("/")):
            continue
        files_checked += 1
        if path.suffix.lower() not in MARKDOWN_EXT:
            if path.suffix.lower() not in assets.IMAGE_MIME:
                warnings.append(f"{rel}: 非 Markdown/图片文件，客户端会打包但不会渲染")
            continue
        try:
            raw = path.read_text(encoding="utf-8")
        except Exception as e:  # noqa: BLE001
            errors.append(f"{rel}: 无法按 UTF-8 读取: {e}")
            continue
        meta, body = search_core.parse_frontmatter(raw)
        # Ignore syntax examples inside fenced code blocks and inline code spans.
        scan_lines: list[str] = []
        in_fence = False
        for line in body.splitlines():
            if search_core.FENCE_RE.match(line):
                in_fence = not in_fence
                continue
            if not in_fence:
                scan_lines.append(re.sub(r"`[^`\n]*`", "", line))
        scan_body = "\n".join(scan_lines)
        if not meta:
            warnings.append(f"{rel}: 缺少 frontmatter（推荐 title/description/category/updated）")
        else:
            for key in ("title", "description", "category", "updated"):
                if not str(meta.get(key) or "").strip():
                    warnings.append(f"{rel}: frontmatter 缺少推荐字段 {key}")
        for m in search_core.IMAGE_RE.finditer(scan_body):
            url, _title = search_core._split_dest(m.group(2))
            if not url or assets.is_external_image_url(url) or assets.is_safe_data_image(url):
                if url.lower().startswith("javascript:"):
                    errors.append(f"{rel}: 图片地址使用了不支持的协议: {url}")
                continue
            rel_asset = assets.normalize_image_path(rel, url)
            if not rel_asset:
                errors.append(f"{rel}: 图片路径无效或类型不支持: {url}")
                continue
            target = content_dir / Path(*rel_asset.split("/"))
            if not target.is_file():
                errors.append(f"{rel}: 图片不存在: {rel_asset}")
        for m in search_core.LINK_RE.finditer(scan_body):
            url, _title = search_core._split_dest(m.group(2))
            if not url or assets.is_external_image_url(url) or url.startswith(("#", "mailto:")):
                continue
            doc_link = assets.normalize_doc_link_path(rel, url)
            if doc_link:
                target_rel, _anchor = doc_link
                if not (content_dir / Path(*target_rel.split("/"))).is_file():
                    warnings.append(f"{rel}: 文档链接目标不存在: {target_rel}")
    return {
        "content": str(content_dir),
        "filesChecked": files_checked,
        "errors": errors,
        "warnings": warnings,
    }


def validate_registry(libraries_dir: Path, registry_path: Path) -> dict:
    reports: list[dict] = []
    errors: list[str] = []
    warnings: list[str] = []
    registry_path = Path(registry_path)
    if not registry_path.is_file():
        return {"errors": [f"注册表不存在: {registry_path}"], "warnings": [], "libraries": []}
    try:
        registry = json.loads(registry_path.read_text(encoding="utf-8"))
    except Exception as e:  # noqa: BLE001
        return {"errors": [f"注册表不是有效 JSON: {e}"], "warnings": [], "libraries": []}
    libs = registry.get("libraries") if isinstance(registry, dict) else None
    if not isinstance(libs, list) or not libs:
        return {"errors": ["注册表缺少非空的 libraries 数组"], "warnings": [], "libraries": []}
    seen: set[str] = set()
    for idx, entry in enumerate(libs):
        if not isinstance(entry, dict):
            errors.append(f"libraries[{idx}] 不是对象")
            continue
        lib_id = str(entry.get("id") or "").strip()
        if not lib_id or not LIBRARY_ID_RE.match(lib_id):
            errors.append(f"libraries[{idx}]: 非法 id: {lib_id!r}")
            continue
        if lib_id in seen:
            errors.append(f"libraries[{idx}]: 重复 id: {lib_id}")
            continue
        seen.add(lib_id)
        if not str(entry.get("name") or "").strip():
            errors.append(f"{lib_id}: 缺少 name")
        manifest = str(entry.get("manifest") or "").strip()
        if manifest and not re.match(r"^https://", manifest) and not (ROOT / manifest).is_file():
            warnings.append(f"{lib_id}: 本地 manifest 不存在: {manifest}")
        content_dir = Path(libraries_dir) / lib_id / "content"
        reports.append({"id": lib_id, **validate_content_dir(content_dir)})
    return {"errors": errors, "warnings": warnings, "libraries": reports}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="校验 Support Docs 内容仓库")
    parser.add_argument("--content", help="校验单个 content 目录")
    parser.add_argument("--libraries", default=str(ROOT / "libraries"), help="libraries 目录")
    parser.add_argument("--registry", default=str(ROOT / "libraries.json"), help="libraries.json 路径")
    parser.add_argument("--json", action="store_true", help="输出 JSON")
    args = parser.parse_args(argv)

    if args.content:
        result = validate_content_dir(Path(args.content))
        reports = [result]
        errors = result["errors"]
        warnings = result["warnings"]
        files_checked = result["filesChecked"]
    else:
        result = validate_registry(Path(args.libraries), Path(args.registry))
        reports = result["libraries"]
        errors = list(result["errors"])
        warnings = list(result["warnings"])
        files_checked = 0
        for rep in reports:
            errors.extend(f"[{rep['id']}] {e}" for e in rep["errors"])
            warnings.extend(f"[{rep['id']}] {w}" for w in rep["warnings"])
            files_checked += rep["filesChecked"]

    if args.json:
        print(json.dumps({
            "ok": not errors,
            "filesChecked": files_checked,
            "errors": errors,
            "warnings": warnings,
            "libraries": reports,
        }, ensure_ascii=False, indent=2))
    else:
        for line in errors:
            print(f"ERROR {line}")
        for line in warnings:
            print(f"WARN  {line}")
        print(f"检查 {files_checked} 个文件：{len(errors)} 个错误，{len(warnings)} 个警告")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())