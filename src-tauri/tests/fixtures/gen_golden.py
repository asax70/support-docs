"""Regenerate tests/fixtures/golden.json from the Python reference implementation."""
from __future__ import annotations

import json
import sys
import tempfile
from dataclasses import asdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT))

import search_core  # noqa: E402

FIX = Path(__file__).resolve().parent


def main() -> None:
    raw = (FIX / "sample.md").read_text(encoding="utf-8")
    parsed = search_core.parse_document("sample.md", raw)
    meta, body = search_core.parse_frontmatter(raw)

    with tempfile.TemporaryDirectory() as td:
        conn = search_core.connect(Path(td) / "docs.db")
        search_core.index_content(conn, FIX / "content", content_version="v1", index_origin="local")
        searches = {}
        for q, limit, offset in [
            ("中文搜索", 8, 0),
            ("搜索", 8, 0),
            ("SearchTest", 8, 0),
            ("search guide", 8, 0),
            ("single", 8, 0),
            ("不存在的词汇", 8, 0),
            ("中", 8, 0),
            ("", 8, 0),
            ("索引 BM25", 1, 0),
        ]:
            res = search_core.search(conn, q, limit=limit, offset=offset)
            res.pop("elapsedMs", None)
            searches[f"{q}|{limit}|{offset}"] = res
        docs = search_core.list_docs(conn)
        doc = search_core.get_doc(conn, "dev.md")
        status = search_core.status(conn)
        conn.close()

    tokens = search_core.tokenize("搜索中文 support_docs 2026 单字")
    hl_text = "前言支持加粗与内联代码，还有 SearchTest search 以及中文搜索和重复词语。"
    highlights = {
        "text": hl_text,
        "tokens": ["搜索", "search", "searchtest", "中文"],
        "result": search_core.highlight_html(hl_text, ["搜索", "search", "searchtest", "中文"]),
        "none": search_core.highlight_html(hl_text, ["missing"]),
        "long": search_core.highlight_html("测试 " * 80 + "目标词", ["目标词"]),
    }

    golden = {
        "tokens": tokens,
        "meta": meta,
        "plain": search_core.markdown_to_plain(body),
        "render": search_core.render_markdown(body),
        "parsed": {
            "path": parsed.path,
            "title": parsed.title,
            "description": parsed.description,
            "category": parsed.category,
            "updated": parsed.updated,
            "body": parsed.body,
            "sections": [asdict(s) for s in parsed.sections],
        },
        "slugify": [
            search_core.slugify("中文 标题!", 0),
            search_core.slugify("Hello World", 1),
            search_core.slugify("!!!", 4),
        ],
        "highlights": highlights,
        "searches": searches,
        "docs": docs,
        "doc": doc,
        "status": {
            "docs": status["docs"],
            "sections": status["sections"],
            "meta_keys": sorted(status["meta"].keys()),
        },
    }
    (FIX / "golden.json").write_text(
        json.dumps(golden, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    print("wrote", FIX / "golden.json")


if __name__ == "__main__":
    main()