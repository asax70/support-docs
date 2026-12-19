"""Pack a content directory into a release bundle + manifest.

Usage:
  python pack.py --content content --out dist [--version 2026.12.18]

Outputs:
  dist/docs-bundle.zip
  dist/docs.db          (prebuilt SQLite FTS5 index)
  dist/manifest.json
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import time
import zipfile
from datetime import datetime, timezone
from pathlib import Path

import search_core


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def collect_files(content_dir: Path) -> list[Path]:
    seen = set()
    result = []
    for p in sorted(content_dir.rglob("*")):
        if not p.is_file():
            continue
        rel = p.relative_to(content_dir)
        if any(part.startswith(".") for part in rel.parts):
            continue
        if p.suffix.lower() in (".md", ".markdown", ".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg", ".json", ".txt"):
            if rel.as_posix() in seen:
                continue
            seen.add(rel.as_posix())
            result.append(p)
    return result


def pack(content_dir: Path, out_dir: Path, version: str | None = None) -> dict:
    content_dir = Path(content_dir).resolve()
    out_dir = Path(out_dir).resolve()
    out_dir.mkdir(parents=True, exist_ok=True)
    if not version:
        version = time.strftime("%Y.%m.%d-%H%M%S")
    files = collect_files(content_dir)
    if not files:
        raise SystemExit(f"no content files found under {content_dir}")

    bundle_path = out_dir / "docs-bundle.zip"
    tmp_bundle = out_dir / "docs-bundle.zip.tmp"
    entries = []
    with zipfile.ZipFile(tmp_bundle, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
        for f in files:
            rel = f.relative_to(content_dir).as_posix()
            data = f.read_bytes()
            zf.writestr(rel, data)
            entry = {
                "path": rel,
                "sha256": sha256_bytes(data),
                "size": len(data),
            }
            if f.suffix.lower() in (".md", ".markdown"):
                text = data.decode("utf-8", errors="replace")
                doc = search_core.parse_document(rel, text)
                entry["title"] = doc.title
                entry["category"] = doc.category
            entries.append(entry)
    tmp_bundle.replace(bundle_path)

    # Build a ready-to-use SQLite FTS5 index alongside the bundle. Clients can
    # install it directly after hash validation and fall back to local indexing.
    db_path = out_dir / "docs.db"
    tmp_db = out_dir / f".docs.db.tmp-{os.getpid()}"
    try:
        if tmp_db.exists():
            tmp_db.unlink()
        conn = search_core.connect(tmp_db)
        try:
            search_core.index_content(
                conn, content_dir, content_version=version, index_origin="prebuilt"
            )
            st = search_core.status(conn)
        finally:
            conn.close()
        tmp_db.replace(db_path)
    finally:
        if tmp_db.exists():
            tmp_db.unlink()
    index_meta = {
        "schemaVersion": search_core.INDEX_SCHEMA_VERSION,
        "file": db_path.name,
        "sha256": sha256_file(db_path),
        "size": db_path.stat().st_size,
        "tokenizer": search_core.TOKENIZER_VERSION,
        "contentVersion": version,
        "docs": st.get("docs", 0),
        "sections": st.get("sections", 0),
    }

    generated = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    manifest = {
        "schemaVersion": 1,
        "contentVersion": version,
        "generatedAt": generated,
        "bundle": {
            "file": bundle_path.name,
            "sha256": sha256_file(bundle_path),
            "size": bundle_path.stat().st_size,
        },
        "index": index_meta,
        "files": entries,
    }
    manifest_path = out_dir / "manifest.json"
    manifest_path.write_text(json.dumps(manifest, ensure_ascii=False, indent=2), encoding="utf-8")
    return manifest


def main() -> None:
    ap = argparse.ArgumentParser(description="Pack markdown content into a release bundle + manifest")
    ap.add_argument("--content", default="libraries/local-docs/content")
    ap.add_argument("--out", default="dist")
    ap.add_argument("--version", default=None)
    args = ap.parse_args()
    manifest = pack(Path(args.content), Path(args.out), args.version)
    print(json.dumps({
        "contentVersion": manifest["contentVersion"],
        "files": len(manifest["files"]),
        "bundle": manifest["bundle"]["file"],
        "bundleBytes": manifest["bundle"]["size"],
        "bundleSha256": manifest["bundle"]["sha256"],
        "index": manifest["index"]["file"],
        "indexBytes": manifest["index"]["size"],
        "indexDocs": manifest["index"]["docs"],
        "indexSections": manifest["index"]["sections"],
    }, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()