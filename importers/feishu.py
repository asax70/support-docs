"""Fetch specified Feishu / Lark documents via the Open Platform Docx API.

Credentials (environment variables):
  FEISHU_APP_ID + FEISHU_APP_SECRET   -> tenant_access_token (recommended for a bot/app)
  FEISHU_ACCESS_TOKEN                 -> static tenant/user token override
  FEISHU_API_BASE                     -> optional, default https://open.feishu.cn
                                         (use https://open.larksuite.com for Lark)

Only the documents explicitly listed in sources.json (or passed on the CLI) are fetched.
"""

from __future__ import annotations

import os
import re
import urllib.parse

from .base import ImportFailure, request_json

BLOCK_FIELD = {
    1: "page",
    2: "text",
    3: "heading1",
    4: "heading2",
    5: "heading3",
    6: "heading4",
    7: "heading5",
    8: "heading6",
    9: "heading7",
    10: "heading8",
    11: "heading9",
    12: "bullet",
    13: "ordered",
    14: "code",
    15: "quote",
    17: "todo",
    19: "callout",
}

HEADING_LEVEL = {3: 2, 4: 3, 5: 4, 6: 5, 7: 6, 8: 6, 9: 6, 10: 6, 11: 6}
LIST_TYPES = (12, 13, 17)
DIVIDER = 22
IMAGE = 27
TABLE = 31
TABLE_CELL = 32
QUOTE_CONTAINER = 34
EMBEDDED_TYPES = (18, 21, 23, 26, 29, 30)


def api_base() -> str:
    return (os.environ.get("FEISHU_API_BASE") or "https://open.feishu.cn").rstrip("/")


def parse_feishu_url(url_or_token: str) -> tuple[str, str]:
    """Return (kind, token) where kind is 'docx' or 'wiki'."""
    text = (url_or_token or "").strip()
    if not text:
        raise ImportFailure("飞书文档 url 不能为空")
    m = re.search(r"/(docx|wiki)/([A-Za-z0-9]+)", text)
    if m:
        return m.group(1), m.group(2)
    if re.fullmatch(r"[A-Za-z0-9]+", text):
        return "docx", text
    raise ImportFailure(
        f"无法从链接中识别飞书文档：{text}（支持 /docx/<id> 或 /wiki/<id> 链接）"
    )


def _get_access_token(base: str) -> str:
    static = (
        os.environ.get("FEISHU_ACCESS_TOKEN")
        or os.environ.get("FEISHU_USER_ACCESS_TOKEN")
        or os.environ.get("LARK_ACCESS_TOKEN")
    )
    if static:
        return static.strip()
    app_id = os.environ.get("FEISHU_APP_ID") or ""
    app_secret = os.environ.get("FEISHU_APP_SECRET") or ""
    if not app_id or not app_secret:
        raise ImportFailure(
            "缺少飞书凭证：请设置 FEISHU_APP_ID 和 FEISHU_APP_SECRET，或直接设置 FEISHU_ACCESS_TOKEN"
        )
    data = request_json(
        "POST",
        f"{base}/open-apis/auth/v3/tenant_access_token/internal",
        body={"app_id": app_id, "app_secret": app_secret},
    )
    if data.get("code") != 0 or not data.get("tenant_access_token"):
        raise ImportFailure(f"获取飞书访问令牌失败：{data.get('msg') or data}")
    return str(data["tenant_access_token"])


def _api_get(base: str, path: str, token: str, params: dict | None = None) -> dict:
    url = base + path
    if params:
        url += "?" + urllib.parse.urlencode(params)
    data = request_json("GET", url, headers={"Authorization": f"Bearer {token}"})
    if data.get("code") not in (0, None):
        raise ImportFailure(f"飞书 API 错误 {data.get('code')}：{data.get('msg') or data}")
    return data.get("data") or {}


def _rich_text(elements: list) -> str:
    parts: list[str] = []
    for el in elements or []:
        if not isinstance(el, dict):
            continue
        if "text_run" in el:
            run = el.get("text_run") or {}
            text = str(run.get("content") or "")
            style = run.get("text_element_style") or {}
            if not text:
                continue
            if style.get("inline_code"):
                text = f"`{text}`"
            bold = bool(style.get("bold"))
            italic = bool(style.get("italic"))
            if bold and italic:
                text = f"***{text}***"
            elif bold:
                text = f"**{text}**"
            elif italic:
                text = f"*{text}*"
            link = style.get("link")
            if isinstance(link, dict):
                url = link.get("url") or ""
            else:
                url = link or ""
            if url:
                url = urllib.parse.unquote(str(url))
                text = f"[{text}]({url})"
            parts.append(text)
        elif "mention_doc" in el:
            doc = el.get("mention_doc") or {}
            title = str(doc.get("title") or "文档")
            url = urllib.parse.unquote(str(doc.get("url") or ""))
            parts.append(f"[{title}]({url})" if url else title)
        elif "equation" in el:
            eq = el.get("equation") or {}
            parts.append(str(eq.get("content") or eq.get("text") or ""))
        elif "mention_user" in el:
            user = el.get("mention_user") or {}
            parts.append("@" + str(user.get("name") or user.get("user_id") or "用户"))
        elif "file" in el:
            parts.append("[附件]")
    return "".join(parts)


def convert_blocks(items: list[dict]) -> tuple[str, str]:
    """Convert Feishu docx blocks to (title, markdown body)."""
    blocks = {b.get("block_id"): b for b in items if isinstance(b, dict) and b.get("block_id")}
    if not blocks:
        return "", ""

    def block_type(block: dict) -> int:
        return int(block.get("block_type") or 0)

    def plain_text(block: dict) -> str:
        field = BLOCK_FIELD.get(block_type(block))
        if not field:
            return ""
        payload = block.get(field) or {}
        return _rich_text(payload.get("elements") or [])

    def collect_plain(block: dict | None, depth: int = 0) -> str:
        if not block or depth > 24:
            return ""
        parts: list[str] = []
        text = plain_text(block).strip()
        if text:
            parts.append(text)
        for cid in block.get("children") or []:
            cell = collect_plain(blocks.get(cid), depth + 1)
            if cell:
                parts.append(cell)
        return " ".join(parts)

    def join_children(block: dict, depth: int) -> str:
        parts = []
        for cid in block.get("children") or []:
            rendered = render_block(cid, depth)
            if rendered.strip():
                parts.append(rendered)
        return "\n\n".join(parts)

    def indent_text(text: str, spaces: int) -> str:
        pad = " " * spaces
        return "\n".join((pad + line) if line else line for line in text.splitlines())

    def render_block(block_id: str, depth: int = 0) -> str:
        block = blocks.get(block_id)
        if not block:
            return ""
        t = block_type(block)
        field = BLOCK_FIELD.get(t)
        payload = block.get(field) or {} if field else {}
        children = block.get("children") or []

        if t == 1:
            return join_children(block, depth)
        if t in HEADING_LEVEL:
            text = _rich_text(payload.get("elements") or []).strip()
            if not text:
                return ""
            level = HEADING_LEVEL[t]
            return f"{'#' * level} {text}"
        if t == 2:
            text = _rich_text(payload.get("elements") or []).strip("\n")
            return text.strip()
        if t in LIST_TYPES:
            text = _rich_text(payload.get("elements") or []).strip()
            if not text:
                return ""
            indent = "  " * depth
            if t == 17:
                done = bool((payload.get("style") or {}).get("done"))
                line = f"{indent}- [{'x' if done else ' '}] {text}"
            elif t == 12:
                line = f"{indent}- {text}"
            else:
                line = f"{indent}1. {text}"
            sub_lines = []
            for cid in children:
                child = blocks.get(cid)
                if not child:
                    continue
                if block_type(child) in LIST_TYPES:
                    sub = render_block(cid, depth + 1)
                else:
                    sub = indent_text(render_block(cid, depth + 1), (depth + 1) * 2)
                if sub.strip():
                    sub_lines.append(sub)
            return line + ("\n" + "\n".join(sub_lines) if sub_lines else "")
        if t == 14:
            content = "".join(
                str((e.get("text_run") or {}).get("content") or "")
                for e in (payload.get("elements") or [])
                if isinstance(e, dict)
            )
            content = content.rstrip("\n")
            if not content.strip():
                return ""
            return f"```\n{content}\n```"
        if t == 15:
            text = _rich_text(payload.get("elements") or []).rstrip()
            if not text:
                return ""
            return "\n".join(("> " + line) if line else ">" for line in text.splitlines())
        if t == 19 or t == QUOTE_CONTAINER:
            body = join_children(block, depth)
            if not body:
                return ""
            if t == QUOTE_CONTAINER:
                return "\n".join(("> " + line) if line else ">" for line in body.splitlines())
            return body
        if t == DIVIDER:
            return "---"
        if t == IMAGE:
            return "*[图片]*"
        if t == TABLE:
            cells = [
                blocks.get(cid)
                for cid in children
                if blocks.get(cid) and block_type(blocks.get(cid)) == TABLE_CELL
            ]
            if not cells:
                return join_children(block, depth)
            prop = block.get("property") or {}
            try:
                cols = max(1, int(prop.get("column_size") or 0))
            except (TypeError, ValueError):
                cols = 1
            if cols == 1 and len(cells) > 1 and prop.get("column_size") is None:
                cols = len(cells)
            rows = [cells[i:i + cols] for i in range(0, len(cells), cols)]
            rendered_rows: list[list[str]] = []
            for row in rows:
                vals = [collect_plain(cell).replace("|", "／").strip() for cell in row]
                while len(vals) < cols:
                    vals.append("")
                rendered_rows.append(vals)
            width = max(len(r) for r in rendered_rows)
            rendered_rows = [r + [""] * (width - len(r)) for r in rendered_rows]
            header = rendered_rows[0]
            lines = [
                "| " + " | ".join(header) + " |",
                "| " + " | ".join(["---"] * width) + " |",
            ]
            for row in rendered_rows[1:]:
                lines.append("| " + " | ".join(row) + " |")
            return "\n".join(lines)
        if t in EMBEDDED_TYPES:
            if children:
                return join_children(block, depth)
            return "*[嵌入内容未导入]*"
        if children:
            return join_children(block, depth)
        if field:
            text = _rich_text(payload.get("elements") or []).strip()
            return text
        return ""

    root = next((b for b in items if b.get("block_type") == 1), None)
    if root is None:
        root = next((b for b in blocks.values() if b.get("parent_id") not in blocks), items[0])
    title = ""
    if root.get("block_type") == 1:
        title = _rich_text((root.get("page") or {}).get("elements") or []).strip()
    body = join_children(root, 0)
    body = re.sub(r"\n{3,}", "\n\n", body).strip()
    return title, body


def fetch_document(url_or_token: str, title_override: str | None = None) -> dict:
    base = api_base()
    token = _get_access_token(base)
    kind, token_value = parse_feishu_url(url_or_token)

    if kind == "wiki":
        node_data = _api_get(
            base,
            "/open-apis/wiki/v2/spaces/get_node",
            token,
            {"token": token_value, "obj_type": "wiki"},
        )
        node = node_data.get("node") or {}
        obj_type = node.get("obj_type") or ""
        if obj_type and obj_type != "docx":
            raise ImportFailure(f"暂只支持飞书云文档(docx)，该 wiki 节点类型为：{obj_type}")
        doc_id = str(node.get("obj_token") or "")
        if not doc_id:
            raise ImportFailure("无法从 wiki 节点解析出文档 id")
    else:
        doc_id = token_value

    title = ""
    revision = ""
    try:
        meta = _api_get(base, f"/open-apis/docx/v1/documents/{urllib.parse.quote(doc_id, safe='')}", token)
        document = meta.get("document") or {}
        title = str(document.get("title") or "")
        revision = str(document.get("revision_id") or "")
    except ImportFailure:
        # Metadata is optional; block listing will surface real permission errors.
        pass

    items: list[dict] = []
    page_token = ""
    while True:
        params = {"page_size": "500", "document_revision_id": "-1"}
        if page_token:
            params["page_token"] = page_token
        data = _api_get(
            base,
            f"/open-apis/docx/v1/documents/{urllib.parse.quote(doc_id, safe='')}/blocks",
            token,
            params,
        )
        batch = data.get("items") or []
        items.extend(batch)
        if not data.get("has_more"):
            break
        page_token = str(data.get("page_token") or "")
        if not page_token or not batch:
            break

    page_title, body = convert_blocks(items)
    final_title = (title_override or title or page_title or "未命名文档").strip()
    return {
        "title": final_title,
        "body": body,
        "source_id": doc_id,
        "source_url": url_or_token.strip(),
        "revision": revision,
    }