"""Fetch specified Google Docs documents via the Google Docs API (stdlib only).

Credentials (environment variables, choose one):
  GOOGLE_ACCESS_TOKEN          -> short-lived OAuth2 access token
  GOOGLE_SERVICE_ACCOUNT_FILE  -> path to a service-account JSON key (also honors
                                  GOOGLE_APPLICATION_CREDENTIALS)
  GOOGLE_API_KEY               -> API key, only works for documents shared publicly

Only documents explicitly listed in sources.json (or passed on the CLI) are fetched.
"""

from __future__ import annotations

import base64
import hashlib
import json
import os
import re
import time
import urllib.parse
from pathlib import Path

from .base import ImportFailure, request_json

SCOPES = "https://www.googleapis.com/auth/documents.readonly"
TOKEN_URL = "https://oauth2.googleapis.com/token"
DOCS_API = "https://docs.googleapis.com/v1/documents"
HEADING_STYLE = {
    "HEADING_1": 2,
    "HEADING_2": 3,
    "HEADING_3": 4,
    "HEADING_4": 5,
    "HEADING_5": 6,
    "HEADING_6": 6,
}
ORDERED_GLYPHS = {
    "DECIMAL",
    "ZERO_DECIMAL",
    "UPPER_ALPHA",
    "ALPHA",
    "UPPER_ROMAN",
    "ROMAN",
}


def parse_gdoc_url(url_or_id: str) -> str:
    text = (url_or_id or "").strip()
    if not text:
        raise ImportFailure("Google 文档 url 不能为空")
    m = re.search(r"/document/(?:u/\d+/)?d/([A-Za-z0-9_-]+)", text)
    if m:
        return m.group(1)
    if re.fullmatch(r"[A-Za-z0-9_-]+", text):
        return text
    raise ImportFailure(f"无法从链接中识别 Google 文档 id：{text}")


# --------------------------------------------------------------------------- #
# Service-account JWT (RS256) without third-party dependencies
# --------------------------------------------------------------------------- #
def _b64url(data: bytes) -> str:
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode("ascii")


def _der_read(data: bytes, offset: int) -> tuple[int, bytes, int]:
    if offset >= len(data):
        raise ValueError("truncated DER")
    tag = data[offset]
    offset += 1
    if offset >= len(data):
        raise ValueError("truncated DER length")
    first = data[offset]
    offset += 1
    if first & 0x80:
        n = first & 0x7F
        if n == 0 or offset + n > len(data):
            raise ValueError("bad DER length")
        length = int.from_bytes(data[offset:offset + n], "big")
        offset += n
    else:
        length = first
    if offset + length > len(data):
        raise ValueError("truncated DER value")
    return tag, data[offset:offset + length], offset + length


def _der_children(data: bytes) -> list[tuple[int, bytes]]:
    out: list[tuple[int, bytes]] = []
    i = 0
    while i < len(data):
        tag, value, i = _der_read(data, i)
        out.append((tag, value))
    return out


def _rsa_key_numbers(pem: str) -> tuple[int, int]:
    """Return (modulus, private_exponent) from an unencrypted RSA PEM private key."""
    lines = [ln.strip() for ln in pem.strip().splitlines() if ln.strip() and not ln.startswith("-----")]
    der = base64.b64decode("".join(lines))
    tag, seq, _ = _der_read(der, 0)
    if tag != 0x30:
        raise ValueError("not a DER SEQUENCE")
    kids = _der_children(seq)
    if len(kids) >= 3 and kids[2][0] == 0x04:
        # PKCS#8 PrivateKeyInfo -> octet string wraps PKCS#1 RSAPrivateKey
        tag, inner, _ = _der_read(kids[2][1], 0)
        if tag != 0x30:
            raise ValueError("bad PKCS#8 private key")
        kids = _der_children(inner)
    # PKCS#1: version, modulus(n), publicExponent(e), privateExponent(d), ...
    if len(kids) < 4 or kids[1][0] != 0x02 or kids[3][0] != 0x02:
        raise ValueError("unsupported RSA private key format")
    n = int.from_bytes(kids[1][1], "big")
    d = int.from_bytes(kids[3][1], "big")
    return n, d


def _rs256_sign(signing_input: bytes, private_key_pem: str) -> bytes:
    n, d = _rsa_key_numbers(private_key_pem)
    key_len = (n.bit_length() + 7) // 8
    digest = hashlib.sha256(signing_input).digest()
    # DigestInfo prefix for SHA-256 (RFC 8017)
    prefix = bytes.fromhex("3031300d060960864801650304020105000420")
    t = prefix + digest
    ps = b"\xff" * (key_len - len(t) - 3)
    em = b"\x00\x01" + ps + b"\x00" + t
    sig_int = pow(int.from_bytes(em, "big"), d, n)
    return sig_int.to_bytes(key_len, "big")


def _service_account_token(key_file: str) -> str:
    path = Path(key_file)
    if not path.is_absolute():
        path = Path.cwd() / path
    if not path.is_file():
        raise ImportFailure(f"找不到 Google 服务账号密钥文件：{path}")
    try:
        info = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as e:
        raise ImportFailure(f"无法读取 Google 服务账号密钥：{e}") from None
    client_email = str(info.get("client_email") or "")
    private_key = str(info.get("private_key") or "")
    if not client_email or not private_key:
        raise ImportFailure("Google 服务账号密钥缺少 client_email 或 private_key")
    now = int(time.time())
    header = {"alg": "RS256", "typ": "JWT"}
    claims = {
        "iss": client_email,
        "scope": SCOPES,
        "aud": TOKEN_URL,
        "iat": now,
        "exp": now + 3600,
    }
    signing_input = (
        _b64url(json.dumps(header, separators=(",", ":")).encode("utf-8"))
        + "."
        + _b64url(json.dumps(claims, separators=(",", ":")).encode("utf-8"))
    ).encode("ascii")
    try:
        signature = _rs256_sign(signing_input, private_key)
    except Exception as e:  # noqa: BLE001
        raise ImportFailure(f"Google 服务账号私钥签名失败：{e}") from None
    assertion = signing_input.decode("ascii") + "." + _b64url(signature)
    data = request_json(
        "POST",
        TOKEN_URL,
        form={"grant_type": "urn:ietf:params:oauth:grant-type:jwt-bearer", "assertion": assertion},
    )
    token = data.get("access_token")
    if not token:
        raise ImportFailure(f"获取 Google 访问令牌失败：{data}")
    return str(token)


def _auth_headers() -> dict[str, str]:
    token = os.environ.get("GOOGLE_ACCESS_TOKEN") or ""
    if token.strip():
        return {"Authorization": f"Bearer {token.strip()}"}
    key_file = os.environ.get("GOOGLE_SERVICE_ACCOUNT_FILE") or os.environ.get("GOOGLE_APPLICATION_CREDENTIALS") or ""
    if key_file.strip():
        token = _service_account_token(key_file.strip())
        return {"Authorization": f"Bearer {token}"}
    api_key = os.environ.get("GOOGLE_API_KEY") or ""
    if api_key.strip():
        return {"x-goog-api-key": api_key.strip()}
    raise ImportFailure(
        "缺少 Google 凭证：请设置 GOOGLE_ACCESS_TOKEN、GOOGLE_SERVICE_ACCOUNT_FILE 或 GOOGLE_API_KEY 之一"
    )


# --------------------------------------------------------------------------- #
# Docs JSON -> Markdown
# --------------------------------------------------------------------------- #
def _styled_text(text: str, style: dict) -> str:
    if not text:
        return ""
    if style.get("bold") and style.get("italic"):
        text = f"***{text}***"
    elif style.get("bold"):
        text = f"**{text}**"
    elif style.get("italic"):
        text = f"*{text}*"
    link = style.get("link") or {}
    if isinstance(link, dict) and link.get("url"):
        text = f"[{text}]({link.get('url')})"
    return text


def _inline_text(elements: list) -> str:
    parts: list[str] = []
    for el in elements or []:
        if not isinstance(el, dict):
            continue
        if "textRun" in el:
            run = el.get("textRun") or {}
            content = str(run.get("content") or "").replace("\n", " ")
            parts.append(_styled_text(content, run.get("textStyle") or {}))
        elif "inlineObjectElement" in el:
            parts.append("*[图片]*")
        elif "footnoteReference" in el:
            parts.append("")
        elif "richLink" in el:
            rich = el.get("richLink") or {}
            url = ((rich.get("richLinkProperties") or {}).get("uri")) or ""
            parts.append(url)
    return "".join(parts)


def _list_ordered(lists: dict, list_id: str, level: int) -> bool:
    props = (lists.get(list_id) or {}).get("listProperties") or {}
    levels = props.get("nestingLevels") or []
    if 0 <= level < len(levels):
        glyph = str(levels[level].get("glyphType") or "")
        return glyph in ORDERED_GLYPHS
    return False


def _render_paragraph(para: dict, lists: dict, doc_title: str) -> str:
    text = _inline_text(para.get("elements") or []).strip()
    if not text:
        return ""
    named = str((para.get("paragraphStyle") or {}).get("namedStyleType") or "NORMAL_TEXT")
    if named == "TITLE":
        if text.strip() == doc_title.strip():
            return ""
        return text
    if named == "SUBTITLE":
        return f"*{text}*"
    if named in HEADING_STYLE:
        return f"{'#' * HEADING_STYLE[named]} {text}"
    bullet = para.get("bullet")
    if isinstance(bullet, dict):
        level = int(bullet.get("nestingLevel") or 0)
        list_id = str(bullet.get("listId") or "")
        ordered = _list_ordered(lists, list_id, level)
        prefix = "1. " if ordered else "- "
        return "  " * max(0, level) + prefix + text
    return text


def _render_table(table: dict, lists: dict, doc_title: str) -> str:
    rows: list[list[str]] = []
    for tr in table.get("tableRows") or []:
        row: list[str] = []
        for cell in tr.get("tableCells") or []:
            parts: list[str] = []
            for el in cell.get("content") or []:
                if not isinstance(el, dict):
                    continue
                if "paragraph" in el:
                    t = _render_paragraph(el.get("paragraph") or {}, lists, doc_title)
                    if t:
                        parts.append(t)
                elif "table" in el:
                    nested = _render_table(el.get("table") or {}, lists, doc_title)
                    if nested:
                        parts.append(nested.replace("\n", " "))
            row.append(" ".join(parts).replace("\n", " ").replace("|", "／").strip())
        rows.append(row)
    if not rows:
        return ""
    width = max(len(r) for r in rows)
    rows = [r + [""] * (width - len(r)) for r in rows]
    lines = [
        "| " + " | ".join(rows[0]) + " |",
        "| " + " | ".join(["---"] * width) + " |",
    ]
    for row in rows[1:]:
        lines.append("| " + " | ".join(row) + " |")
    return "\n".join(lines)


def convert_document(doc: dict) -> tuple[str, str]:
    title = str(doc.get("title") or "").strip() or "未命名文档"
    lists = doc.get("lists") or {}
    blocks: list[str] = []
    for el in (doc.get("body") or {}).get("content") or []:
        if not isinstance(el, dict):
            continue
        if "paragraph" in el:
            rendered = _render_paragraph(el.get("paragraph") or {}, lists, title)
        elif "table" in el:
            rendered = _render_table(el.get("table") or {}, lists, title)
        else:
            rendered = ""
        if rendered.strip():
            blocks.append(rendered.strip())
    body = re.sub(r"\n{3,}", "\n\n", "\n\n".join(blocks)).strip()
    return title, body


def fetch_document(url_or_id: str, title_override: str | None = None) -> dict:
    doc_id = parse_gdoc_url(url_or_id)
    headers = _auth_headers()
    api_base = (os.environ.get("GOOGLE_DOCS_API_BASE") or DOCS_API).rstrip("/")
    url = f"{api_base}/{urllib.parse.quote(doc_id, safe='')}"
    doc = request_json("GET", url, headers=headers)
    title, body = convert_document(doc)
    final_title = (title_override or title or "未命名文档").strip()
    return {
        "title": final_title,
        "body": body,
        "source_id": doc_id,
        "source_url": url_or_id.strip(),
        "revision": str(doc.get("revisionId") or ""),
    }