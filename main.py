"""Local docs prototype server (stdlib only).

Each database ("library") lives in its own directory:
  libraries/<id>/content/   Markdown documents + .content-version
  libraries/<id>/docs.db    SQLite FTS index

The list of libraries and their manifest sources is configured in libraries.json.

Run:
  python main.py                     # http://127.0.0.1:8765
  python main.py --port 9000 --manifest dist/manifest.json
"""

from __future__ import annotations

import argparse
import base64
import json
import mimetypes
import os
import re
import shutil
import threading
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import assets
import gdocs_client
import search_core
import sync as syncer

mimetypes.add_type("font/ttf", ".ttf")
mimetypes.add_type("font/woff2", ".woff2")

ROOT = Path(__file__).resolve().parent
LIBRARY_ID_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_-]*$")
DEFAULT_LIBRARIES = [
    {
        "id": "local-docs",
        "name": "支持文档",
        "description": "支持文档的示例文档库",
        "manifest": "dist/manifest.json",
    },
    {
        "id": "regulations",
        "name": "相关规定",
        "description": "收录网络安全、网络信息内容治理、直播音视频、账号与未成年人保护等网信相关规定及违规内容细则。",
        "manifest": "https://github.com/asax70/support-docs/releases/latest/download/regulations-manifest.json",
    },
]

CONFIG: dict = {
    "libraries_dir": ROOT / "libraries",
    "registry": ROOT / "libraries.json",
    "web": ROOT / "web",
    "manifest_override": None,
    "content_override": None,
    "db_override": None,
}

_LOCKS_GUARD = threading.Lock()
LIB_LOCKS: dict[str, threading.RLock] = {}
INDEX_INFO: dict[str, dict] = {}
REGISTRY_LOCK = threading.RLock()


def _resolve_manifest(spec: str | None) -> str | None:
    if not spec:
        return None
    if spec.startswith(("http://", "https://")):
        return spec
    p = Path(spec)
    if not p.is_absolute():
        p = ROOT / p
    return str(p.resolve())


def load_libraries() -> list[dict]:
    """Read libraries.json and resolve per-library content/db directories."""
    reg = Path(CONFIG["registry"])
    raw = DEFAULT_LIBRARIES
    if reg.is_file():
        try:
            data = json.loads(reg.read_text(encoding="utf-8-sig"))
        except (OSError, json.JSONDecodeError) as e:
            raise ValueError(f"无法读取数据库配置 {reg}: {e}") from None
        if not isinstance(data, dict):
            raise ValueError(f"数据库配置 {reg} 的根节点必须是 JSON 对象")
        raw = data.get("libraries")
        if raw is None:
            raw = []
        if not isinstance(raw, list):
            raise ValueError(f"数据库配置 {reg} 缺少 libraries 数组")

    libraries: list[dict] = []
    seen: set[str] = set()
    for item in raw:
        if not isinstance(item, dict):
            raise ValueError(f"数据库配置 {reg} 中的每一项都必须是对象")
        lib_id = str(item.get("id") or "").strip()
        if not lib_id or not LIBRARY_ID_RE.match(lib_id):
            raise ValueError(f"无效的数据库 id：{lib_id!r}")
        if lib_id.lower() in seen:
            raise ValueError(f"数据库 id 重复：{lib_id}")
        seen.add(lib_id.lower())
        lib_dir = Path(CONFIG["libraries_dir"]) / lib_id
        lib = {
            "id": lib_id,
            "name": str(item.get("name") or lib_id),
            "description": str(item.get("description") or ""),
            "manifestSpec": str(item.get("manifest") or "").strip(),
            "manifest": _resolve_manifest(item.get("manifest")),
            "dir": lib_dir,
            "content": lib_dir / "content",
            "db": lib_dir / "docs.db",
        }
        libraries.append(lib)

    # Legacy single-library CLI overrides apply to the first library.
    if libraries:
        first = libraries[0]
        if CONFIG["manifest_override"]:
            first["manifest"] = _resolve_manifest(CONFIG["manifest_override"])
        if CONFIG["content_override"]:
            first["content"] = Path(CONFIG["content_override"]).resolve()
        if CONFIG["db_override"]:
            first["db"] = Path(CONFIG["db_override"]).resolve()
    return libraries


def _read_registry_entries() -> list[dict]:
    reg = Path(CONFIG["registry"])
    if not reg.is_file():
        return [dict(item) for item in DEFAULT_LIBRARIES]
    try:
        data = json.loads(reg.read_text(encoding="utf-8-sig"))
    except (OSError, json.JSONDecodeError) as e:
        raise ValueError(f"无法读取数据库配置 libraries.json：{e}") from None
    raw = data.get("libraries") if isinstance(data, dict) else None
    if not isinstance(raw, list):
        raise ValueError("libraries.json 缺少 libraries 数组")
    return [dict(item) for item in raw if isinstance(item, dict)]


def _write_registry_entries(entries: list[dict]) -> None:
    reg = Path(CONFIG["registry"])
    reg.parent.mkdir(parents=True, exist_ok=True)
    tmp = reg.with_name(reg.name + f".tmp-{os.getpid()}")
    payload = json.dumps({"libraries": entries}, ensure_ascii=False, indent=2) + "\n"
    tmp.write_text(payload, encoding="utf-8")
    tmp.replace(reg)


def _normalize_manifest_input(raw) -> str:
    spec = str(raw or "").strip()
    if not spec:
        return ""
    if spec.startswith(("http://", "https://")):
        return spec
    normalized = spec.replace("\\", "/")
    mp = Path(normalized)
    if mp.is_absolute() or ".." in mp.parts or ":" in normalized.split("/")[0]:
        raise ValueError("更新源 manifest 需填写 https 链接，或项目内的相对路径")
    return mp.as_posix()


def create_library(payload: dict) -> dict:
    """Register a new empty library and create its content directory + empty index."""
    if not isinstance(payload, dict):
        raise ValueError("请求体必须是 JSON 对象")
    lib_id = str(payload.get("id") or "").strip()
    name = str(payload.get("name") or "").strip() or lib_id
    description = str(payload.get("description") or "").strip()
    manifest_raw = str(payload.get("manifest") or "").strip()
    if not lib_id:
        raise ValueError("数据库 ID 不能为空")
    if len(lib_id) > 64 or not LIBRARY_ID_RE.match(lib_id):
        raise ValueError("数据库 ID 只能包含字母、数字、短横线和下划线，且必须以字母或数字开头（最长 64 个字符）")
    if len(name) > 80:
        raise ValueError("显示名称不能超过 80 个字符")
    if len(description) > 300:
        raise ValueError("描述不能超过 300 个字符")
    manifest = _normalize_manifest_input(manifest_raw)

    with REGISTRY_LOCK:
        entries = _read_registry_entries()
        if any(str(e.get("id") or "").lower() == lib_id.lower() for e in entries):
            raise ValueError(f"数据库 ID「{lib_id}」已存在")
        lib_dir = (Path(CONFIG["libraries_dir"]) / lib_id).resolve()
        libs_root = Path(CONFIG["libraries_dir"]).resolve()
        try:
            lib_dir.relative_to(libs_root)
        except ValueError:
            raise ValueError("非法的数据库 ID") from None
        if lib_dir.exists():
            raise ValueError(f"目录 libraries/{lib_id} 已存在，请更换数据库 ID")
        lib = {
            "id": lib_id,
            "name": name,
            "description": description,
            "manifestSpec": manifest,
            "manifest": _resolve_manifest(manifest),
            "dir": lib_dir,
            "content": lib_dir / "content",
            "db": lib_dir / "docs.db",
        }
        lib["content"].mkdir(parents=True, exist_ok=False)
        try:
            reindex_library(lib)
            entries.append({"id": lib_id, "name": name, "description": description, "manifest": manifest})
            _write_registry_entries(entries)
        except Exception:
            if lib_dir.exists():
                shutil.rmtree(lib_dir, ignore_errors=True)
            raise
        return library_summary(lib)


def update_library(lib: dict, payload: dict) -> dict:
    """Update an existing library's display name, description and manifest source."""
    if not isinstance(payload, dict):
        raise ValueError("请求体必须是 JSON 对象")
    name = str(payload.get("name") or "").strip()
    if not name:
        raise ValueError("显示名称不能为空")
    if len(name) > 80:
        raise ValueError("显示名称不能超过 80 个字符")
    description = str(payload.get("description") or "").strip()
    if len(description) > 300:
        raise ValueError("描述不能超过 300 个字符")
    manifest_raw = _normalize_manifest_input(payload.get("manifest"))

    with REGISTRY_LOCK:
        entries = _read_registry_entries()
        found = False
        for entry in entries:
            if str(entry.get("id") or "") == lib["id"]:
                entry["name"] = name
                entry["description"] = description
                entry["manifest"] = manifest_raw
                found = True
                break
        if not found:
            raise KeyError(lib["id"])
        _write_registry_entries(entries)
    updated = dict(lib)
    updated.update({
        "name": name,
        "description": description,
        "manifestSpec": manifest_raw,
        "manifest": _resolve_manifest(manifest_raw),
    })
    return library_summary(updated)


def delete_library(lib: dict) -> dict:
    """Remove a library from libraries.json and delete its local data directory."""
    with REGISTRY_LOCK:
        entries = _read_registry_entries()
        if len(entries) <= 1:
            raise ValueError("至少保留一个数据库，无法删除最后一个数据库")
        remaining = [e for e in entries if str(e.get("id") or "") != lib["id"]]
        if len(remaining) == len(entries):
            raise KeyError(lib["id"])
        lock = _lock_for(lib["id"])
        with lock:
            _write_registry_entries(remaining)
            cleanup_error = None
            lib_dir = Path(lib["dir"])
            if lib_dir.exists():
                try:
                    root = Path(CONFIG["libraries_dir"]).resolve()
                    target = lib_dir.resolve()
                    if target == root or root not in target.parents:
                        cleanup_error = "拒绝删除数据库目录之外的路径"
                    else:
                        shutil.rmtree(target)
                except OSError as e:
                    cleanup_error = str(e)
    out = {"ok": True, "library": lib["id"], "name": lib["name"]}
    if cleanup_error is not None:
        out["cleanupError"] = cleanup_error
    return out


def get_library(lib_id: str | None = None) -> dict:
    libraries = load_libraries()
    if not libraries:
        raise KeyError("__empty__")
    if not lib_id:
        return libraries[0]
    for lib in libraries:
        if lib["id"] == lib_id:
            return lib
    raise KeyError(lib_id)


def _lock_for(lib_id: str) -> threading.RLock:
    with _LOCKS_GUARD:
        lock = LIB_LOCKS.get(lib_id)
        if lock is None:
            lock = threading.RLock()
            LIB_LOCKS[lib_id] = lock
        return lock


def reindex_library(lib: dict) -> dict:
    lock = _lock_for(lib["id"])
    with lock:
        version = syncer.current_version(Path(lib["content"])) or ""
        db_path = Path(lib["db"])
        try:
            conn = search_core.connect(db_path)
        except Exception as first:  # noqa: BLE001
            # The SQLite index is derived data; rebuild from Markdown if the file is damaged.
            for extra in (db_path, Path(str(db_path) + "-wal"), Path(str(db_path) + "-shm")):
                try:
                    extra.unlink()
                except OSError:
                    pass
            try:
                conn = search_core.connect(db_path)
            except Exception as second:  # noqa: BLE001
                raise RuntimeError(f"无法重建索引（原索引可能已损坏：{first}）: {second}") from None
        try:
            info = search_core.index_content(
                conn, Path(lib["content"]), content_version=version, index_origin="local"
            )
            origin_row = conn.execute("SELECT value FROM meta WHERE key='index_origin'").fetchone()
            source = origin_row[0] if origin_row and origin_row[0] in ("prebuilt", "local") else "local"
        finally:
            conn.close()
        info = {"source": source, **info}
        INDEX_INFO[lib["id"]] = info
        return info


def library_summary(lib: dict) -> dict:
    # A damaged/unreadable index must not take down the whole library list.
    index_error = None
    with _lock_for(lib["id"]):
        try:
            conn = search_core.connect(lib["db"])
            try:
                st = search_core.status(conn)
            finally:
                conn.close()
        except Exception as e:  # noqa: BLE001
            st = {"docs": 0, "sections": 0, "meta": {}}
            index_error = str(e)
    meta = st.get("meta") or {}
    summary = {
        "id": lib["id"],
        "name": lib["name"],
        "description": lib["description"],
        "docs": st.get("docs", 0),
        "sections": st.get("sections", 0),
        "tokenizer": meta.get("tokenizer"),
        "indexedAt": meta.get("indexed_at"),
        "indexOrigin": meta.get("index_origin"),
        "indexContentVersion": meta.get("content_version"),
        "contentVersion": syncer.current_version(Path(lib["content"])),
        "manifestSpec": lib.get("manifestSpec") or "",
        "manifestConfigured": bool(lib["manifest"]),
        "lastIndex": INDEX_INFO.get(lib["id"]),
    }
    if index_error is not None:
        summary["indexError"] = index_error
    return summary


class Handler(BaseHTTPRequestHandler):
    server_version = "LocalDocs/0.2"

    def log_message(self, fmt, *args):  # quieter logs
        print(f"[http] {self.address_string()} {fmt % args}")

    # ---------- helpers ----------
    def _send(self, status: int, body: bytes, ctype: str, extra: dict | None = None):
        self.send_response(status)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Content-Type-Options", "nosniff")
        for k, v in (extra or {}).items():
            self.send_header(k, v)
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)

    def _json(self, status: int, obj: dict):
        body = json.dumps(obj, ensure_ascii=False).encode("utf-8")
        self._send(status, body, "application/json; charset=utf-8")

    def _error(self, status: int, message: str):
        self._json(status, {"ok": False, "error": message})

    def _library(self, qs: dict, body: dict | None = None) -> dict:
        lib_id = (qs.get("library") or [""])[0] if qs else ""
        if not lib_id and isinstance(body, dict):
            lib_id = str(body.get("library") or "")
        if not lib_id:
            lib_id = self.headers.get("X-Library-Id", "").strip()
        return get_library(lib_id or None)

    # ---------- GET ----------
    def do_GET(self):
        parsed = urllib.parse.urlparse(self.path)
        path = parsed.path
        qs = urllib.parse.parse_qs(parsed.query)
        try:
            if path.startswith("/api/"):
                return self._api_get(path, qs)
            return self._static(path)
        except KeyError as e:
            return self._error(404, f"未知数据库：{e.args[0]}")
        except ValueError as e:
            return self._error(500, f"配置错误：{e}")
        except BrokenPipeError:
            pass
        except Exception as e:  # noqa: BLE001
            return self._error(500, f"internal error: {e}")

    def _static(self, path: str):
        name = "index.html" if path in ("/", "/index.html") else path.lstrip("/")
        web_root = Path(CONFIG["web"]).resolve()
        try:
            file = (web_root / name).resolve()
            file.relative_to(web_root)
        except (ValueError, OSError):
            return self._error(404, "not found")
        if not file.is_file():
            return self._error(404, "not found")
        ctype = mimetypes.guess_type(file.name)[0] or "application/octet-stream"
        if ctype.startswith("text/") or ctype in ("application/javascript", "application/json"):
            ctype += "; charset=utf-8"
        self._send(200, file.read_bytes(), ctype)

    def _api_get(self, path: str, qs: dict):
        if path == "/api/libraries":
            libraries = load_libraries()
            summaries = [library_summary(lib) for lib in libraries]
            active = summaries[0]["id"] if summaries else ""
            return self._json(200, {"ok": True, "active": active, "libraries": summaries})

        if path == "/api/status":
            lib = self._library(qs)
            st = library_summary(lib)
            st["library"] = {"id": lib["id"], "name": lib["name"], "description": lib["description"]}
            st["manifestConfigured"] = bool(lib["manifest"])
            return self._json(200, {"ok": True, **st})

        if path == "/api/docs":
            lib = self._library(qs)
            with _lock_for(lib["id"]):
                conn = search_core.connect(lib["db"])
                try:
                    docs = search_core.list_docs(conn)
                finally:
                    conn.close()
            return self._json(200, {"ok": True, "library": lib["id"], "docs": docs})

        if path == "/api/doc":
            lib = self._library(qs)
            rel = (qs.get("path") or [""])[0]
            if not rel:
                return self._error(400, "missing path")
            with _lock_for(lib["id"]):
                conn = search_core.connect(lib["db"])
                try:
                    doc = search_core.get_doc(conn, rel)
                finally:
                    conn.close()
            if not doc:
                return self._error(404, "document not found")
            return self._json(200, {"ok": True, "library": lib["id"], **doc})

        if path == "/api/asset":
            lib = self._library(qs)
            rel = (qs.get("path") or [""])[0]
            if not rel:
                return self._error(400, "missing path")
            try:
                mime, data = assets.load_asset(Path(lib["content"]), rel)
            except assets.AssetError as e:
                return self._error(400, str(e))
            return self._json(
                200,
                {
                    "ok": True,
                    "library": lib["id"],
                    "path": rel,
                    "mime": mime,
                    "size": len(data),
                    "base64": base64.b64encode(data).decode("ascii"),
                },
            )

        if path == "/api/search":
            lib = self._library(qs)
            q = (qs.get("q") or [""])[0]
            try:
                limit = int((qs.get("limit") or ["10"])[0])
                offset = int((qs.get("offset") or ["0"])[0])
            except ValueError:
                return self._error(400, "limit/offset must be integers")
            with _lock_for(lib["id"]):
                conn = search_core.connect(lib["db"])
                try:
                    result = search_core.search(conn, q, limit=limit, offset=offset)
                finally:
                    conn.close()
            return self._json(200, {"ok": True, "library": lib["id"], **result})

        return self._error(404, "unknown api endpoint")

    # ---------- POST ----------
    def do_POST(self):
        parsed = urllib.parse.urlparse(self.path)
        path = parsed.path
        qs = urllib.parse.parse_qs(parsed.query)
        try:
            length = int(self.headers.get("Content-Length") or 0)
        except ValueError:
            return self._error(400, "invalid Content-Length header")
        if length < 0:
            return self._error(400, "invalid Content-Length header")
        if length > (1 << 20):
            return self._error(413, "request body too large")
        raw = self.rfile.read(length) if length else b""
        body = None
        if raw:
            try:
                body = json.loads(raw.decode("utf-8"))
            except (UnicodeDecodeError, json.JSONDecodeError):
                return self._error(400, "请求体必须是有效的 JSON")
        try:
            if path == "/api/libraries":
                try:
                    summary = create_library(body if isinstance(body, dict) else {})
                except ValueError as e:
                    return self._error(400, str(e))
                return self._json(201, {"ok": True, "library": summary})
            if path == "/api/libraries/update":
                try:
                    lib = self._library(qs, body)
                    summary = update_library(lib, body if isinstance(body, dict) else {})
                except KeyError as e:
                    return self._error(404, f"未知数据库：{e.args[0]}")
                except ValueError as e:
                    return self._error(400, str(e))
                return self._json(200, {"ok": True, "library": summary})
            if path == "/api/libraries/delete":
                try:
                    lib = self._library(qs, body)
                    result = delete_library(lib)
                except KeyError as e:
                    return self._error(404, f"未知数据库：{e.args[0]}")
                except ValueError as e:
                    return self._error(400, str(e))
                return self._json(200, result)
            if path == "/api/update":
                return self._api_update(qs, body)
            if path == "/api/import/gdocs":
                lib = self._library(qs, body)
                payload = body if isinstance(body, dict) else {}
                try:
                    with _lock_for(lib["id"]):
                        result = gdocs_client.import_from_payload(Path(lib["content"]), payload)
                        info = reindex_library(lib)
                except gdocs_client.GdocsError as e:
                    return self._error(400, str(e))
                result["library"] = lib["id"]
                result["libraryName"] = lib["name"]
                result["index"] = info
                return self._json(200, result)
            if path == "/api/reindex":
                lib = self._library(qs, body)
                info = reindex_library(lib)
                return self._json(200, {"ok": True, "library": lib["id"], "index": info})
            return self._error(404, "unknown api endpoint")
        except KeyError as e:
            return self._error(404, f"未知数据库：{e.args[0]}")
        except ValueError as e:
            return self._error(500, f"配置错误：{e}")
        except Exception as e:  # noqa: BLE001
            return self._error(500, f"internal error: {e}")

    def _api_update(self, qs: dict, body: dict | None = None):
        lib = self._library(qs, body)
        manifest = lib["manifest"]
        if not manifest:
            return self._error(400, f"数据库「{lib['name']}」未配置更新源：请在左侧「管理数据库」中填写该库的 manifest 路径或 URL")
        lock = _lock_for(lib["id"])
        with lock:
            try:
                result = syncer.sync_manifest(
                    manifest, Path(lib["content"]), db_path=Path(lib["db"])
                )
            except Exception as e:  # noqa: BLE001
                return self._json(400, {"ok": False, "error": f"更新失败：{e}"})
            if result.get("indexInstalled") and not gdocs_client.has_client_imports(Path(lib["content"])):
                conn = search_core.connect(lib["db"])
                try:
                    st = search_core.status(conn)
                finally:
                    conn.close()
                info = {
                    "source": "prebuilt",
                    "added": 0, "updated": 0, "removed": 0,
                    "docs": st.get("docs", 0), "sections": st.get("sections", 0), "ms": 0,
                }
                result["index"] = info
                INDEX_INFO[lib["id"]] = info
            else:
                result["index"] = reindex_library(lib)
            result.setdefault("contentVersion", syncer.current_version(Path(lib["content"])))
            result["libraryId"] = lib["id"]
            result["libraryName"] = lib["name"]
        return self._json(200, result)


def main():
    ap = argparse.ArgumentParser(description="Local docs prototype server")
    ap.add_argument("--host", default="127.0.0.1")
    ap.add_argument("--port", type=int, default=8765)
    ap.add_argument("--web", default=str(ROOT / "web"))
    ap.add_argument("--libraries", default=str(ROOT / "libraries"), help="directory holding each library's content and index")
    ap.add_argument("--registry", default=str(ROOT / "libraries.json"), help="JSON file listing libraries and their manifest sources")
    ap.add_argument("--manifest", default=None, help="override manifest path/URL for the first library (legacy convenience)")
    ap.add_argument("--content", default=None, help="legacy: override content dir for the first library")
    ap.add_argument("--db", default=None, help="legacy: override sqlite db path for the first library")
    args = ap.parse_args()

    CONFIG["web"] = Path(args.web).resolve()
    CONFIG["libraries_dir"] = Path(args.libraries).resolve()
    CONFIG["registry"] = Path(args.registry).resolve()
    CONFIG["manifest_override"] = args.manifest
    CONFIG["content_override"] = args.content
    CONFIG["db_override"] = args.db

    try:
        libraries = load_libraries()
    except ValueError as e:
        raise SystemExit(f"启动失败：{e}") from None
    print(f"[config] registry = {CONFIG['registry']}  libraries = {[l['id'] for l in libraries]}")
    for lib in libraries:
        Path(lib["content"]).mkdir(parents=True, exist_ok=True)
        info = reindex_library(lib)
        print(f"[index] {lib['id']}: {json.dumps(info, ensure_ascii=False)}  manifest={lib['manifest'] or '(none)'}")

    server = ThreadingHTTPServer((args.host, args.port), Handler)
    print(f"[server] http://{args.host}:{args.port}  libraries={CONFIG['libraries_dir']}")
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        print("\n[server] stopped")
    finally:
        server.server_close()


if __name__ == "__main__":
    main()