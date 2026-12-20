"""Fetch a content bundle described by manifest.json and swap it in atomically.

Usage:
  python sync.py --manifest dist/manifest.json --content content [--force]
  python sync.py --manifest https://github.com/<owner>/<repo>/releases/latest/download/manifest.json --content content

Manifest can be a local file path or an http(s) URL. The bundle is downloaded to a
temporary file, checked against its SHA-256, extracted into a sibling temp folder,
then swapped with the live content directory; failures leave the old version intact.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import sqlite3
import sys
import tempfile
import urllib.parse
import urllib.request
import zipfile
from pathlib import Path

import gdocs_client
import search_core

SUPPORTED_SCHEMA = 1
USER_AGENT = "local-docs/0.1 (+https://github.com/)"


def _is_http(src: str) -> bool:
    return src.startswith(("http://", "https://"))


def _read_url(url: str, timeout: int = 30) -> bytes:
    req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        return resp.read()


def load_manifest(src: str) -> tuple[dict, str]:
    """Return (manifest, base) where base is a URL prefix or local directory."""
    if _is_http(src):
        data = json.loads(_read_url(src).decode("utf-8"))
        base = src.rsplit("/", 1)[0] + "/"
        return data, base
    p = Path(src).resolve()
    return json.loads(p.read_text(encoding="utf-8")), str(p.parent)


def _resolve(base: str, name: str) -> tuple[str, bool]:
    if _is_http(name):
        return name, True
    if _is_http(base):
        return urllib.parse.urljoin(base, name), True
    return str(Path(base) / name), False


def _download(src: str, dest: Path) -> None:
    if _is_http(src):
        req = urllib.request.Request(src, headers={"User-Agent": USER_AGENT})
        with urllib.request.urlopen(req, timeout=120) as resp, dest.open("wb") as out:
            shutil.copyfileobj(resp, out)
    else:
        p = Path(src)
        if not p.is_file():
            raise FileNotFoundError(f"bundle not found: {src}")
        shutil.copyfile(p, dest)


def _sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def _safe_extract(zf: zipfile.ZipFile, target: Path) -> int:
    count = 0
    target_resolved = target.resolve()
    for info in zf.infolist():
        if info.is_dir():
            continue
        name = info.filename.replace("\\", "/")
        if name.startswith("/") or ".." in Path(name).parts or ":" in name.split("/")[0]:
            raise ValueError(f"unsafe path in bundle: {info.filename}")
        dest = (target / name).resolve()
        if not str(dest).startswith(str(target_resolved) + os.sep):
            raise ValueError(f"unsafe path in bundle: {info.filename}")
        dest.parent.mkdir(parents=True, exist_ok=True)
        with zf.open(info) as src, dest.open("wb") as out:
            shutil.copyfileobj(src, out)
        count += 1
    return count


def _local_matches_manifest(content_dir: Path, manifest: dict) -> bool:
    """True when the local content directory exactly matches the manifest file list."""
    if not content_dir.is_dir():
        return False
    try:
        expected: dict[str, str] = {}
        for item in manifest.get("files") or []:
            rel = str(item.get("path") or "").replace("\\", "/")
            sha = str(item.get("sha256") or "").lower()
            if not rel or not sha:
                return False
            if rel.startswith("/") or ".." in Path(rel).parts or ":" in rel.split("/")[0]:
                return False
            expected[rel] = sha
        actual: set[str] = set()
        for p in content_dir.rglob("*"):
            if not p.is_file():
                continue
            rel_parts = p.relative_to(content_dir).parts
            if any(part.startswith(".") for part in rel_parts):
                continue
            actual.add(p.relative_to(content_dir).as_posix())
        expected_set = set(expected)
        for entry in gdocs_client.load_client_imports(content_dir):
            try:
                rel = gdocs_client.normalize_rel_path(entry["path"])
            except gdocs_client.GdocsError:
                continue
            if rel not in expected_set:
                actual.discard(rel)
        if actual != expected_set:
            return False
        for rel, sha in expected.items():
            if _sha256_file(content_dir / rel) != sha:
                return False
        return True
    except OSError:
        return False


def _local_index_current(db_path: Path, version: str, tokenizer: str, index_info: dict) -> bool:
    """Cheap check whether the local SQLite index already matches this manifest."""
    if not db_path.is_file():
        return False
    try:
        conn = sqlite3.connect(str(db_path), timeout=5)
        try:
            meta = {r[0]: r[1] for r in conn.execute("SELECT key,value FROM meta")}
            if meta.get("tokenizer") != tokenizer or meta.get("content_version") != version:
                return False
            if "docs" in index_info and conn.execute("SELECT COUNT(*) FROM docs").fetchone()[0] != int(index_info["docs"]):
                return False
            if "sections" in index_info and conn.execute("SELECT COUNT(*) FROM sections").fetchone()[0] != int(index_info["sections"]):
                return False
            return True
        finally:
            conn.close()
    except (sqlite3.Error, OSError, TypeError, ValueError):
        return False


def _validate_prebuilt_db(manifest: dict, version: str, tokenizer: str, stage_db: Path) -> None:
    """Validate a downloaded prebuilt SQLite DB before it can replace the live index."""
    info = manifest.get("index") or {}
    schema_version = int(info.get("schemaVersion") or 0)
    if schema_version != search_core.INDEX_SCHEMA_VERSION:
        raise ValueError(f"unsupported prebuilt index schemaVersion: {info.get('schemaVersion')!r}")
    if str(info.get("contentVersion") or version) != version:
        raise ValueError("prebuilt index contentVersion does not match manifest")
    conn = sqlite3.connect(str(stage_db), timeout=10)
    try:
        quick = conn.execute("PRAGMA quick_check").fetchone()
        if not quick or quick[0] != "ok":
            raise ValueError(f"prebuilt index failed SQLite integrity check: {quick[0] if quick else 'empty'}")
        tables = {r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type IN ('table','view')")}
        missing = {"docs", "sections", "sections_fts", "meta"} - tables
        if missing:
            raise ValueError(f"prebuilt index is missing tables: {sorted(missing)}")
        meta = {r[0]: r[1] for r in conn.execute("SELECT key,value FROM meta")}
        if meta.get("tokenizer") != tokenizer:
            raise ValueError(f"prebuilt index tokenizer mismatch: {meta.get('tokenizer')!r} != {tokenizer!r}")
        if meta.get("content_version") != version:
            raise ValueError("prebuilt index meta content_version does not match manifest")
        conn.execute("INSERT INTO sections_fts(sections_fts) VALUES('integrity-check')")
        docs = conn.execute("SELECT COUNT(*) FROM docs").fetchone()[0]
        sections = conn.execute("SELECT COUNT(*) FROM sections").fetchone()[0]
        if "docs" in info and int(info["docs"]) != docs:
            raise ValueError(f"prebuilt index doc count mismatch: {docs} != {info['docs']}")
        if "sections" in info and int(info["sections"]) != sections:
            raise ValueError(f"prebuilt index section count mismatch: {sections} != {info['sections']}")
        expected_paths = {
            str(f.get("path")).replace("\\", "/")
            for f in manifest.get("files", [])
            if str(f.get("path") or "").lower().endswith((".md", ".markdown"))
        }
        db_paths = {r[0] for r in conn.execute("SELECT path FROM docs")}
        if db_paths != expected_paths:
            raise ValueError("prebuilt index document list does not match manifest")
    finally:
        conn.close()


def _sync_db_source_stats(db_path: Path, content_dir: Path) -> None:
    """Point prebuilt index rows at extracted file stats so startup reindex is a no-op."""
    content_root = content_dir.resolve()
    conn = sqlite3.connect(str(db_path), timeout=10)
    try:
        rows = conn.execute("SELECT id,path FROM docs").fetchall()
        updates = []
        for doc_id, rel in rows:
            fp = (content_root / str(rel)).resolve()
            try:
                fp.relative_to(content_root)
            except ValueError:
                raise ValueError(f"prebuilt index contains unsafe document path: {rel}") from None
            if not fp.is_file():
                raise ValueError(f"prebuilt index references missing document: {rel}")
            st = fp.stat()
            updates.append((st.st_mtime_ns, st.st_size, doc_id))
        conn.executemany("UPDATE docs SET source_mtime=?, source_size=? WHERE id=?", updates)
        conn.commit()
    finally:
        conn.close()


def _install_prebuilt_index(
    manifest: dict, base: str, version: str, content_dir: Path, db_path: Path, tmp_root: Path
) -> dict:
    """Download, verify and atomically install manifest['index'] into db_path."""
    info = manifest.get("index")
    if not isinstance(info, dict) or not info.get("file"):
        return {"installed": False}
    tokenizer = str(info.get("tokenizer") or search_core.TOKENIZER_VERSION)
    if tokenizer != search_core.TOKENIZER_VERSION:
        raise ValueError(f"unsupported prebuilt index tokenizer: {tokenizer!r}")
    expected_sha = str(info.get("sha256") or "").lower()
    if not expected_sha:
        raise ValueError("manifest index info is incomplete")
    src, _ = _resolve(base, str(info["file"]))
    downloaded = tmp_root / "prebuilt-index.db"
    _download(src, downloaded)
    if _sha256_file(downloaded).lower() != expected_sha:
        raise ValueError("sha256 mismatch for prebuilt index")
    if info.get("size") is not None and downloaded.stat().st_size != int(info["size"]):
        raise ValueError("size mismatch for prebuilt index")

    db_path = Path(db_path)
    db_path.parent.mkdir(parents=True, exist_ok=True)
    stage_db = db_path.parent / f".{db_path.name}.new-{os.getpid()}"
    backup_db = db_path.parent / f".{db_path.name}.old-{os.getpid()}"
    try:
        if backup_db.exists():
            backup_db.unlink()
        if stage_db.exists():
            stage_db.unlink()
        shutil.copyfile(downloaded, stage_db)
        _validate_prebuilt_db(manifest, version, tokenizer, stage_db)
        _sync_db_source_stats(stage_db, content_dir)
        if db_path.exists():
            db_path.replace(backup_db)
        try:
            stage_db.replace(db_path)
        except Exception:
            if backup_db.exists() and not db_path.exists():
                backup_db.replace(db_path)
            raise
        if backup_db.exists():
            backup_db.unlink()
        return {"installed": True, "bytes": db_path.stat().st_size}
    finally:
        if stage_db.exists():
            stage_db.unlink()
        if backup_db.exists() and db_path.exists():
            backup_db.unlink()


def current_version(content_dir: Path) -> str | None:
    marker = Path(content_dir) / ".content-version"
    if marker.is_file():
        try:
            return marker.read_text(encoding="utf-8").strip()
        except OSError:
            return None
    return None


def sync_manifest(
    src: str,
    content_dir: str | Path,
    force: bool = False,
    db_path: str | Path | None = None,
) -> dict:
    content_dir = Path(content_dir).resolve()
    manifest, base = load_manifest(src)
    schema = manifest.get("schemaVersion")
    if schema != SUPPORTED_SCHEMA:
        raise ValueError(f"unsupported manifest schemaVersion: {schema!r} (this client supports {SUPPORTED_SCHEMA})")
    version = str(manifest.get("contentVersion") or "").strip()
    if not version:
        raise ValueError("manifest is missing contentVersion")
    current = current_version(content_dir)
    parent = content_dir.parent
    parent.mkdir(parents=True, exist_ok=True)
    tmp_root = Path(tempfile.mkdtemp(prefix=".localdocs-dl-", dir=str(parent)))
    stage = parent / f".{content_dir.name}.new-{os.getpid()}"
    backup = parent / f".{content_dir.name}.old-{os.getpid()}"
    try:
        index_info = manifest.get("index")
        has_prebuilt_index = isinstance(index_info, dict) and bool(index_info.get("file"))

        if not force and current == version and _local_matches_manifest(content_dir, manifest):
            index_installed = False
            index_error = None
            if db_path is not None and has_prebuilt_index:
                target_db = Path(db_path)
                tokenizer = str(index_info.get("tokenizer") or search_core.TOKENIZER_VERSION)
                if not _local_index_current(target_db, version, tokenizer, index_info):
                    try:
                        res = _install_prebuilt_index(
                            manifest, base, version, content_dir, target_db, tmp_root
                        )
                        index_installed = bool(res.get("installed"))
                    except Exception as e:  # noqa: BLE001
                        index_error = str(e)
            result = {
                "ok": True,
                "updated": False,
                "contentVersion": version,
                "message": "content up to date; prebuilt index installed"
                if index_installed else "up to date",
                "indexInstalled": index_installed,
            }
            if index_error:
                result["indexError"] = index_error
            return result

        bundle = manifest.get("bundle") or {}
        bundle_name = bundle.get("file")
        expected_sha = str(bundle.get("sha256") or "").lower()
        if not bundle_name or not expected_sha:
            raise ValueError("manifest bundle info is incomplete")
        bundle_src, _ = _resolve(base, bundle_name)
        expected_files = {f["path"]: f.get("sha256") for f in manifest.get("files", []) if f.get("path")}

        bundle_tmp = tmp_root / "bundle.zip"
        _download(bundle_src, bundle_tmp)
        actual_sha = _sha256_file(bundle_tmp)
        if actual_sha != expected_sha:
            raise ValueError(f"sha256 mismatch for bundle: expected {expected_sha}, got {actual_sha}")

        if stage.exists():
            shutil.rmtree(stage)
        stage.mkdir(parents=True)
        with zipfile.ZipFile(bundle_tmp) as zf:
            count = _safe_extract(zf, stage)
        if count != len(expected_files):
            raise ValueError(f"bundle file count mismatch: bundle={count}, manifest={len(expected_files)}")
        # verify per-file hashes
        for rel, want in expected_files.items():
            if not want:
                continue
            fp = stage / rel
            if not fp.is_file():
                raise ValueError(f"bundle is missing file listed in manifest: {rel}")
            if _sha256_file(fp) != want.lower():
                raise ValueError(f"sha256 mismatch for file: {rel}")
        gdocs_client.preserve_client_imports(
            content_dir, stage, {str(p).replace("\\", "/") for p in expected_files}
        )
        (stage / ".content-version").write_text(version + "\n", encoding="utf-8")

        if backup.exists():
            shutil.rmtree(backup)
        if content_dir.exists():
            content_dir.rename(backup)
        try:
            stage.rename(content_dir)
        except Exception:
            if backup.exists() and not content_dir.exists():
                backup.rename(content_dir)
            raise
        if backup.exists():
            shutil.rmtree(backup, ignore_errors=True)

        index_installed = False
        index_error = None
        if db_path is not None and has_prebuilt_index:
            try:
                res = _install_prebuilt_index(
                    manifest, base, version, content_dir, Path(db_path), tmp_root
                )
                index_installed = bool(res.get("installed"))
            except Exception as e:  # noqa: BLE001
                index_error = str(e)

        result = {
            "ok": True,
            "updated": True,
            "contentVersion": version,
            "previousVersion": current,
            "files": count,
            "bundleBytes": bundle.get("size"),
            "indexInstalled": index_installed,
            "message": f"updated to {version}",
        }
        if index_error:
            result["indexError"] = index_error
        return result
    finally:
        shutil.rmtree(tmp_root, ignore_errors=True)
        if stage.exists():
            shutil.rmtree(stage, ignore_errors=True)


def main() -> None:
    ap = argparse.ArgumentParser(description="Download/update local docs from a manifest URL or path")
    ap.add_argument("--manifest", required=True)
    ap.add_argument("--content", default="content")
    ap.add_argument("--db", default=None, help="optional SQLite index path to install the prebuilt index into")
    ap.add_argument("--force", action="store_true")
    args = ap.parse_args()
    try:
        result = sync_manifest(args.manifest, args.content, args.force, db_path=args.db)
        print(json.dumps(result, ensure_ascii=False, indent=2))
        sys.exit(0)
    except Exception as e:  # noqa: BLE001
        print(json.dumps({"ok": False, "error": str(e)}, ensure_ascii=False, indent=2))
        sys.exit(1)


if __name__ == "__main__":
    main()