"""Tests for the Python client-side Google Docs importer and API parity."""

from __future__ import annotations

import json
import os
import shutil
import sys
import tempfile
import threading
import unittest
import urllib.error
import urllib.parse
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

import gdocs_client  # noqa: E402
import main as app_main  # noqa: E402
import sync as syncer  # noqa: E402

DOC_OK = "1AbCdEfGhIjKlMnOpQrStUvWxYz0001"
DOC_PRIVATE = "1AbCdEfGhIjKlMnOpQrStUvWxYz0002"


class MockGdocsHandler(BaseHTTPRequestHandler):
    hits = 0

    def log_message(self, fmt, *args):  # noqa: A003
        pass

    def do_GET(self):  # noqa: N802
        if DOC_PRIVATE in self.path:
            body = b"<!DOCTYPE html><html><body>Sign in - Google Accounts</body></html>"
            ctype = "text/html; charset=utf-8"
            self.send_response(200)
            self.send_header("Content-Type", ctype)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        if DOC_OK in self.path:
            cls = type(self)
            idx = cls.hits
            cls.hits += 1
            texts = [
                "# 测试文档\n\n第一版：苹果橘子\n\n![][image1]\n\n[image1]: <data:image/png;base64,AAAA>\n",
                "# 测试文档\n\n第二版：钢琴月亮\n",
                "# 测试文档\n\n合并测试：银河隧道\n",
            ]
            body = texts[idx if idx < len(texts) else 2].encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "text/markdown; charset=utf-8")
            self.send_header(
                "Content-Disposition",
                "attachment; filename*=UTF-8''%E6%B5%8B%E8%AF%95%E6%96%87%E6%A1%A3.md",
            )
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        body = b"not found"
        self.send_response(404)
        self.send_header("Content-Type", "text/plain; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def http_json(base: str, method: str, path: str, body: dict | None = None, expect: int = 200):
    data = None
    headers = {}
    if body is not None:
        data = json.dumps(body, ensure_ascii=False).encode("utf-8")
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(base + path, data=data, headers=headers, method=method)
    try:
        with urllib.request.urlopen(req, timeout=20) as resp:
            status = resp.status
            raw = resp.read()
    except urllib.error.HTTPError as e:
        status = e.code
        raw = e.read()
    assert status == expect, f"{method} {path}: status={status} body={raw[:500]!r}"
    return json.loads(raw.decode("utf-8"))


class GdocsClientTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.mock_server = ThreadingHTTPServer(("127.0.0.1", 0), MockGdocsHandler)
        cls.mock_thread = threading.Thread(target=cls.mock_server.serve_forever, daemon=True)
        cls.mock_thread.start()
        cls.mock_base = f"http://127.0.0.1:{cls.mock_server.server_address[1]}/document/d"

    @classmethod
    def tearDownClass(cls):
        cls.mock_server.shutdown()
        cls.mock_server.server_close()

    def setUp(self):
        MockGdocsHandler.hits = 0
        self.prev_env = os.environ.get("SUPPORTDOCS_GDOCS_EXPORT_BASE")
        os.environ["SUPPORTDOCS_GDOCS_EXPORT_BASE"] = self.mock_base
        self.prev_config = dict(app_main.CONFIG)
        self.td = Path(tempfile.mkdtemp(prefix="localdocs-pytest-"))
        shutil.copytree(ROOT / "dist", self.td / "dist")
        app_main.CONFIG.update({
            "libraries_dir": self.td / "libraries",
            "registry": self.td / "libraries.json",
            "web": ROOT / "web",
            "manifest_override": str(self.td / "dist" / "manifest.json"),
            "content_override": None,
            "db_override": None,
        })
        app_main.LIB_LOCKS.clear()
        app_main.INDEX_INFO.clear()
        manifest = json.loads((self.td / "dist" / "manifest.json").read_text(encoding="utf-8"))
        self.want_docs = int(manifest["index"]["docs"])
        self.want_sections = int(manifest["index"]["sections"])

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), app_main.Handler)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.base = f"http://127.0.0.1:{self.server.server_address[1]}"

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()
        app_main.CONFIG.clear()
        app_main.CONFIG.update(self.prev_config)
        app_main.LIB_LOCKS.clear()
        app_main.INDEX_INFO.clear()
        if self.prev_env is None:
            os.environ.pop("SUPPORTDOCS_GDOCS_EXPORT_BASE", None)
        else:
            os.environ["SUPPORTDOCS_GDOCS_EXPORT_BASE"] = self.prev_env
        shutil.rmtree(self.td, ignore_errors=True)

    def test_parse_and_sanitize(self):
        self.assertEqual(gdocs_client.parse_doc_id(DOC_OK), DOC_OK)
        self.assertEqual(
            gdocs_client.parse_doc_id(f"https://docs.google.com/document/u/0/d/{DOC_OK}/edit?usp=sharing"),
            DOC_OK,
        )
        self.assertEqual(
            gdocs_client.parse_doc_id(f"https://drive.google.com/file/d/{DOC_OK}/view"),
            DOC_OK,
        )
        with self.assertRaises(gdocs_client.GdocsError):
            gdocs_client.parse_doc_id("https://docs.google.com/document/d/e/2PACX/pub")
        raw = "\ufeff\r\n# **标题**\r\n\r\n![][image1] 正文\r\n\r\n[image1]: <data:image/png;base64,AAAA>\r\n"
        cleaned = gdocs_client.sanitize_google_markdown(raw)
        self.assertNotIn("data:image", cleaned)
        self.assertIn("*[图片]* 正文", cleaned)
        self.assertTrue(cleaned.startswith("# **标题**"))

    def test_api_import_update_and_manifest_preservation(self):
        created = http_json(
            self.base, "POST", "/api/libraries",
            {"id": "t-imports", "name": "导入测试库", "description": "", "manifest": ""},
            expect=201,
        )
        self.assertTrue(created["ok"])

        imported = http_json(
            self.base, "POST", "/api/import/gdocs?library=t-imports",
            {"url": f"https://docs.google.com/document/u/0/d/{DOC_OK}/edit?usp=sharing", "category": "", "title": ""},
        )
        self.assertTrue(imported["ok"])
        self.assertFalse(imported["updated"])
        self.assertEqual(imported["doc"]["title"], "测试文档")
        self.assertEqual(imported["doc"]["path"], "导入/测试文档.md")
        self.assertEqual(imported["doc"]["category"], "导入")
        self.assertEqual(imported["index"]["docs"], 1)
        saved = (self.td / "libraries" / "t-imports" / "content" / "导入" / "测试文档.md").read_text(encoding="utf-8")
        self.assertIn('title: "测试文档"', saved)
        self.assertIn('source: "gdocs"', saved)
        self.assertIn(f'source_id: "{DOC_OK}"', saved)
        self.assertIn("*[图片]*", saved)
        self.assertNotIn("data:image", saved)

        def search(lib: str, q: str):
            qs = urllib.parse.urlencode({"q": q, "limit": 10, "offset": 0, "library": lib})
            return http_json(self.base, "GET", f"/api/search?{qs}")

        self.assertGreater(search("t-imports", "苹果橘子")["total"], 0)

        # Re-import updates the same file and index entry.
        again = http_json(
            self.base, "POST", "/api/import/gdocs?library=t-imports",
            {"url": DOC_OK},
        )
        self.assertTrue(again["updated"])
        self.assertEqual(again["doc"]["path"], "导入/测试文档.md")
        self.assertEqual(again["index"]["docs"], 1)
        saved2 = (self.td / "libraries" / "t-imports" / "content" / "导入" / "测试文档.md").read_text(encoding="utf-8")
        self.assertIn("钢琴月亮", saved2)
        self.assertNotIn("苹果橘子", saved2)
        self.assertGreater(search("t-imports", "钢琴月亮")["total"], 0)
        self.assertEqual(search("t-imports", "苹果橘子")["total"], 0)

        # Private HTML doc and non-Google links fail with Chinese guidance.
        private = http_json(
            self.base, "POST", "/api/import/gdocs?library=t-imports",
            {"url": f"https://docs.google.com/document/d/{DOC_PRIVATE}/edit"},
            expect=400,
        )
        self.assertFalse(private["ok"])
        self.assertIn("知道链接的任何人可查看", private["error"])
        bad = http_json(
            self.base, "POST", "/api/import/gdocs?library=t-imports",
            {"url": "https://example.com/document/d/abcdefghijklmnop"},
            expect=400,
        )
        self.assertIn("不是 Google 文档", bad["error"])

        # Manifest-backed library keeps client-imported docs through updates.
        upd = http_json(self.base, "POST", "/api/update?library=local-docs")
        self.assertTrue(upd["updated"])
        local_import = http_json(
            self.base, "POST", "/api/import/gdocs?library=local-docs",
            {"url": DOC_OK, "category": "抓取文档"},
        )
        self.assertTrue(local_import["ok"])
        self.assertEqual(local_import["doc"]["path"], "抓取文档/测试文档.md")
        self.assertEqual(local_import["index"]["docs"], self.want_docs + 1)
        status = http_json(self.base, "GET", "/api/status?library=local-docs")
        self.assertEqual(status["docs"], self.want_docs + 1)
        self.assertEqual(status["sections"], local_import["index"]["sections"])
        self.assertGreater(search("local-docs", "银河隧道")["total"], 0)

        upd2 = http_json(self.base, "POST", "/api/update?library=local-docs")
        self.assertTrue(upd2["ok"])
        content_dir = self.td / "libraries" / "local-docs" / "content"
        local_file = content_dir / "抓取文档" / "测试文档.md"
        self.assertTrue(local_file.is_file())
        self.assertTrue((content_dir / gdocs_client.CLIENT_IMPORTS_FILE).is_file())
        self.assertGreater(search("local-docs", "银河隧道")["total"], 0)
        status2 = http_json(self.base, "GET", "/api/status?library=local-docs")
        self.assertEqual(status2["docs"], self.want_docs + 1)

        # Forced manifest reinstall preserves local imports too.
        db_path = self.td / "libraries" / "local-docs" / "docs.db"
        forced = syncer.sync_manifest(str(self.td / "dist" / "manifest.json"), content_dir, force=True, db_path=db_path)
        self.assertTrue(forced["updated"])
        self.assertTrue(local_file.is_file())
        self.assertTrue((content_dir / gdocs_client.CLIENT_IMPORTS_FILE).is_file())
        info = app_main.reindex_library(app_main.get_library("local-docs"))
        self.assertEqual(info["docs"], self.want_docs + 1)
        self.assertGreater(search("local-docs", "银河隧道")["total"], 0)


if __name__ == "__main__":
    unittest.main(verbosity=2)