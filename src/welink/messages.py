"""Public records and decoding of WeChat 4.x message content."""

from __future__ import annotations

import hashlib
import re
import xml.etree.ElementTree as ET
from dataclasses import asdict, dataclass, field
from datetime import datetime, timezone

try:
    from compression import zstd
except ImportError:  # Python 3.10–3.13
    from backports import zstd


# Table routing, packed types and the WCDB compression marker are adapted
# from pandorafuture/wx-cli. See licenses/wx-cli-MIT.txt.
def table_hash(username: str) -> str:
    return hashlib.md5(username.encode("utf-8"), usedforsecurity=False).hexdigest()


@dataclass
class Chat:
    id: str
    name: str
    kind: str
    nickname: str | None = None
    remark: str | None = None
    alias: str | None = None
    last_session_time: int | None = None

    def names(self):
        return [s for s in (self.id, self.name, self.nickname, self.remark, self.alias) if s]


@dataclass
class Message:
    id: str
    chat_id: str
    timestamp: int
    sender_id: str | None
    sender_name: str | None
    type: str
    content: str | None
    position: tuple[int, int, int, int]
    server_id: str | None = None
    raw_type: str | None = None
    metadata: dict = field(default_factory=dict)

    def public(self):
        record = asdict(self)
        del record["position"]
        record["time"] = datetime.fromtimestamp(self.timestamp, timezone.utc).isoformat()
        return record

    def matches(self, needle: str) -> bool:
        fields = [self.content, self.metadata.get("url"), self.metadata.get("filename")]
        quote = self.metadata.get("quote", {})
        fields.extend((quote.get("content"), quote.get("sender")))
        return any(needle in value.casefold() for value in fields if isinstance(value, str))


TYPES = {
    1: "text", 3: "image", 34: "voice", 37: "friend_request", 42: "contact_card",
    43: "video", 47: "sticker", 48: "location", 49: "app", 50: "call",
    62: "video", 10000: "system", 10002: "recall",
}
APP_TYPES = {
    3: "music", 4: "video_link", 5: "link", 6: "file", 19: "forwarded",
    33: "mini_program", 36: "mini_program", 51: "channels", 57: "quote",
    62: "nudge", 2000: "transfer", 2001: "red_packet",
}
MAX_CONTENT = 16 * 1024 * 1024


def decode_content(value, marker):
    if value is None:
        return None, None
    if isinstance(value, bytes):
        if marker == 4 or value.startswith(b"\x28\xb5\x2f\xfd"):
            try:
                decoder = zstd.ZstdDecompressor()
                value = decoder.decompress(value, MAX_CONTENT + 1)
                if len(value) > MAX_CONTENT or not decoder.eof:
                    return None, "incomplete_or_oversized_zstd"
            except zstd.ZstdError:
                return None, "invalid_zstd"
        try:
            return value.decode("utf-8"), None
        except UnicodeDecodeError:
            return None, "unsupported_binary_content"
    return str(value), None


def describe(raw_type: int, body: str | None):
    base = raw_type & 0xFFFFFFFF
    subtype = (raw_type >> 32) & 0xFFFFFFFF
    kind = TYPES.get(base, "unknown")
    meta = {"subtype": subtype} if subtype else {}
    if base == 49:
        kind = APP_TYPES.get(subtype, "app")
    if not body or base == 1 or not body.lstrip().startswith("<"):
        return kind, body, meta
    if len(body) > MAX_CONTENT or re.search(r"<!\s*(DOCTYPE|ENTITY)", body, re.I):
        meta["content_status"] = "unsupported_xml"
        return kind, None, meta
    try:
        root = ET.fromstring(body)
    except ET.ParseError:
        meta["content_status"] = "invalid_xml"
        return kind, None, meta
    app = root if root.tag == "appmsg" else root.find(".//appmsg")
    if app is not None:
        subtype_text = app.findtext("type", "")
        if re.fullmatch(r"[0-9]{1,10}", subtype_text.strip()):
            subtype = int(subtype_text)
            meta["subtype"] = subtype
        kind = APP_TYPES.get(subtype, kind)
        title, description = app.findtext("title"), app.findtext("des")
        url = app.findtext("url")
        if url:
            meta["url"] = url
        if kind == "file" and title:
            meta["filename"] = title
            size = app.findtext("appattach/totallen", "").strip()
            if size.isascii() and size.isdigit() and len(size) <= 18:
                meta["size_bytes"] = int(size)
        quote = app.find("refermsg")
        if quote is not None:
            ref = {k: quote.findtext(v) for k, v in
                   (("server_id", "svrid"), ("sender", "displayname"), ("sender_id", "fromusr"), ("content", "content"))
                   if quote.findtext(v)}
            nested_title = quote.findtext("content/.//appmsg/title")
            if nested_title:
                ref["content"] = nested_title
            meta["quote"] = ref
        return kind, "\n".join(dict.fromkeys(x for x in (title, description) if x)) or None, meta
    if base in (10000, 10002):
        kind = {"revokemsg": "recall", "pat": "nudge"}.get(root.get("type"), kind)
        for tag in ("replacemsg", "plain", "content", "template"):
            text = root.findtext(".//" + tag)
            if text:
                return kind, text, meta
    media_tag = {3: "img", 34: "voicemsg", 43: "videomsg", 47: "emoji"}.get(base)
    if media_tag:
        media = root if root.tag == media_tag else root.find(".//" + media_tag)
        if media is not None:
            for attr in ("md5", "length", "width", "height", "playlength", "voicelength"):
                if media.get(attr):
                    meta[attr] = media.get(attr)
    if base == 48:
        location = root if root.tag == "location" else root.find(".//location")
        if location is not None:
            return kind, location.get("poiname") or location.get("label"), meta
    return kind, None, meta
