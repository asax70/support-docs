"""Tests for rich Markdown rendering, local assets, and content validation."""

from __future__ import annotations

import base64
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
from http.server import ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

import assets  # noqa: E402
import main as app_main  # noqa: E402
import search_core  # noqa: E402
import validate  # noqa: E402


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


class RichRenderTest(unittest.TestCase):
    def test_rich_markdown_matches_rust_golden_fixture(self):
        md = (ROOT / "src-tauri" / "tests" / "fixtures" / "rich.md").read_text(encoding="utf-8")
        expected = (ROOT / "src-tauri" / "tests" / "fixtures" / "rich.html").read_text(encoding="utf-8").rstrip("\n")
        self.assertEqual(search_core.render_markdown(md, "guide/intro.md"), expected)

    def test_duplicate_heading_anchors_match_toc_and_escapes_render(self):
        md = "## 重复\n\nA \\- B \\_c\\_\n\n## 重复\n"
        parsed = search_core.parse_document("x.md", md)
        anchors = [s.anchor for s in parsed.sections if s.heading]
        self.assertEqual(anchors, ["重复", "重复-1"])
        html = search_core.render_markdown(md, "x.md")
        self.assertIn('id="sec-重复"', html)
        self.assertIn('id="sec-重复-1"', html)
        self.assertIn("A - B _c_", html)

    def test_plain_text_strips_new_blocks(self):
        md = "> [!TIP]\n> 提示文字\n\n- [x] 已完成\n\n引用[^1]\n\n[^1]: 脚注内容\n"
        plain = search_core.markdown_to_plain(md)
        self.assertIn("提示文字", plain)
        self.assertIn("已完成", plain)
        self.assertIn("脚注内容", plain)
        self.assertNotIn("[!TIP]", plain)
        self.assertNotIn("[x]", plain)
        self.assertNotIn("[^1]", plain)

    def test_invalid_image_paths_and_schemes_are_not_rendered(self):
        md = "![ok](https://example.com/a.png)\n\n![bad](../../secret.png)\n\n[危险](javascript:alert(1))\n"
        html = search_core.render_markdown(md, "guide/doc.md")
        self.assertIn('src="https://example.com/a.png"', html)
        self.assertIn("bad", html)
        self.assertNotIn("secret.png", html.split("</p>")[1])
        self.assertIn("危险", html)
        self.assertNotIn("javascript:alert", html)


class AssetApiTest(unittest.TestCase):
    def setUp(self):
        self.prev_config = dict(app_main.CONFIG)
        self.td = Path(tempfile.mkdtemp(prefix="localdocs-asset-pytest-"))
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
        shutil.rmtree(self.td, ignore_errors=True)

    def test_asset_endpoint_serves_images_and_blocks_traversal(self):
        res = http_json(
            self.base, "POST", "/api/libraries",
            {"id": "asset-test", "name": "资源测试库", "description": "", "manifest": ""},
            expect=201,
        )
        self.assertTrue(res["ok"])
        content = self.td / "libraries" / "asset-test" / "content"
        (content / "assets").mkdir(parents=True)
        (content / "guide").mkdir(parents=True)
        png = b"fake-png-bytes"
        (content / "assets" / "pic.png").write_bytes(png)
        (content / "secret.txt").write_text("secret", encoding="utf-8")
        (content / "guide" / "doc.md").write_text(
            "---\ntitle: 图片文档\ncategory: 测试\n---\n\n# 图片文档\n\n![图](../assets/pic.png)\n",
            encoding="utf-8",
        )
        reindex = http_json(self.base, "POST", "/api/reindex?library=asset-test")
        self.assertTrue(reindex["ok"])
        doc = http_json(
            self.base, "GET",
            "/api/doc?library=asset-test&path=" + urllib.parse.quote("guide/doc.md"),
        )
        self.assertTrue(doc["ok"])
        self.assertIn('data-asset-path="assets/pic.png"', doc["html"])

        asset = http_json(
            self.base, "GET",
            "/api/asset?library=asset-test&path=" + urllib.parse.quote("assets/pic.png"),
        )
        self.assertTrue(asset["ok"])
        self.assertEqual(asset["mime"], "image/png")
        self.assertEqual(asset["size"], len(png))
        self.assertEqual(base64.b64decode(asset["base64"]), png)

        for bad in ("../libraries.json", "secret.txt", "assets/missing.png"):
            err = http_json(
                self.base, "GET",
                "/api/asset?library=asset-test&path=" + urllib.parse.quote(bad),
                expect=400,
            )
            self.assertFalse(err["ok"])

    def test_asset_loader_rejects_escape_and_hidden(self):
        root = self.td / "content"
        (root / "assets").mkdir(parents=True)
        (root / "assets" / "a.svg").write_text("<svg/>", encoding="utf-8")
        self.assertEqual(assets.load_asset(root, "assets/a.svg")[0], "image/svg+xml")
        with self.assertRaises(assets.AssetError):
            assets.load_asset(root, "../outside.png")
        with self.assertRaises(assets.AssetError):
            assets.load_asset(root, ".hidden/a.png")

    def test_validator_reports_missing_and_unsafe_images(self):
        content = self.td / "validate-content"
        (content / "assets").mkdir(parents=True)
        (content / "assets" / "ok.png").write_bytes(b"x")
        (content / "good.md").write_text(
            "---\ntitle: 好\ndescription: d\ncategory: 入门\nupdated: 2026-12-20\n---\n\n"
            "![ok](assets/ok.png) `![示例](assets/demo.png)`\n",
            encoding="utf-8",
        )
        report = validate.validate_content_dir(content)
        self.assertEqual(report["errors"], [])
        (content / "bad.md").write_text(
            "---\ntitle: 坏\n---\n\n![missing](assets/none.png)\n![escape](../../x.png)\n",
            encoding="utf-8",
        )
        report2 = validate.validate_content_dir(content)
        self.assertEqual(len(report2["errors"]), 2)
        self.assertTrue(any("图片不存在" in e for e in report2["errors"]))
        self.assertTrue(any("图片路径无效" in e for e in report2["errors"]))
        self.assertTrue(any("缺少推荐字段" in w for w in report2["warnings"]))


if __name__ == "__main__":
    unittest.main()