"""Read timestamped TXT/ZIP exports produced by WeChat for Mac."""

from __future__ import annotations

import mimetypes
import re
from datetime import datetime
from pathlib import Path, PurePosixPath
from zipfile import BadZipFile, ZipFile

from .messages import Chat, Message, table_hash
from .storage import HistoryError


TITLES = {"聊天记录.txt", "聊天記錄.txt", "chat history.txt", "chat_history.txt"}
MAX_TEXT = 64 * 1024 * 1024
ENTRY = re.compile(
    r"^[·•]([^\n]+)\n(\d{4})[年/-](\d{1,2})[月/-](\d{1,2})日?[ \t]+"
    r"(\d{1,2}):(\d{2})(?::(\d{2}))?[ \t]*$", re.M
)
LABELS = {
    "图片": "image", "image": "image", "视频": "video", "video": "video",
    "语音": "voice", "voice": "voice", "表情": "sticker", "动画表情": "sticker",
    "文件": "file", "file": "file", "链接": "link", "link": "link", "位置": "location",
    "聊天记录": "forwarded", "chat history": "forwarded", "引用": "quote",
    "公众号": "article", "视频号": "channels", "系统消息": "system", "拍一拍": "nudge",
}


def _read_export(path):
    members = {}
    if path.suffix.lower() == ".zip":
        try:
            with ZipFile(path) as archive:
                entries = archive.infolist()
                transcripts = [i for i in entries if PurePosixPath(i.filename).name.casefold() in TITLES
                               and "__MACOSX" not in PurePosixPath(i.filename).parts]
                if not transcripts:
                    raise HistoryError("unsupported_export", "ZIP has no WeChat chat transcript.")
                depth = min(len(PurePosixPath(i.filename).parts) for i in transcripts)
                top = [i for i in transcripts if len(PurePosixPath(i.filename).parts) == depth]
                if len(top) != 1:
                    raise HistoryError("unsupported_export", "ZIP contains multiple candidate transcripts at the same level.")
                if top[0].file_size > MAX_TEXT:
                    raise HistoryError("unsupported_export", "Transcript exceeds 64 MiB. Select a smaller export.")
                with archive.open(top[0]) as stream:
                    data = stream.read(MAX_TEXT + 1)
                for entry in entries:
                    member = PurePosixPath(entry.filename)
                    if not entry.is_dir() and not member.is_absolute() and ".." not in member.parts:
                        members.setdefault(member.name, []).append(str(member))
        except (BadZipFile, RuntimeError, NotImplementedError):
            raise HistoryError("unsupported_export", "Cannot read this WeChat export ZIP.") from None
    else:
        with path.open("rb") as stream:
            data = stream.read(MAX_TEXT + 1)
    if len(data) > MAX_TEXT:
        raise HistoryError("unsupported_export", "Transcript exceeds 64 MiB. Select a smaller export.")
    try:
        return data.decode("utf-8-sig").replace("\r\n", "\n"), members
    except UnicodeDecodeError:
        raise HistoryError("unsupported_export", "Expected a UTF-8 WeChat transcript.") from None


class TranscriptHistory:
    def __init__(self, path: Path):
        if path.is_file():
            files = [path] if path.suffix.lower() in (".txt", ".zip") else []
        else:
            files = sorted(p for p in path.iterdir() if p.is_file() and p.suffix.lower() in (".txt", ".zip"))
        if not files:
            raise HistoryError("source_missing", "Expected a db_storage folder or timestamped WeChat TXT/ZIP exports.")
        self.files = {}
        self.chats = {}
        self._last_chat = None
        self._last_messages = []
        for file in files:
            chat_id = "export:" + table_hash(file.name)
            name = file.parent.name if file.name.casefold() in TITLES else file.stem
            self.chats[chat_id] = Chat(chat_id, name, "unknown")
            self.files[chat_id] = file

    def _messages(self, chat):
        if chat.id == self._last_chat:
            return self._last_messages
        text, members = _read_export(self.files[chat.id])
        entries = list(ENTRY.finditer(text))
        if not entries:
            raise HistoryError("unsupported_export", "No WeChat sender and timestamp headers found in the transcript.")
        items = []
        for i, match in enumerate(entries):
            sender, year, month, day, hour, minute, second = match.groups()
            try:
                timestamp = int(datetime(*map(int, (year, month, day, hour, minute, second or "0"))).timestamp())
            except (ValueError, OSError, OverflowError):
                raise HistoryError("unsupported_export", "The transcript contains an invalid timestamp.") from None
            end = entries[i + 1].start() if i + 1 < len(entries) else len(text)
            body = text[match.end():end].strip("\n")
            label = re.match(r"^\[([^\]\n]+)\]\s*(.*)", body)
            kind = LABELS.get(label[1].casefold(), "text") if label else "text"
            meta = {"time_precision": "second" if second else "minute"}
            if label and kind in ("image", "video", "file", "voice") and label[2]:
                filename = PurePosixPath(label[2].strip()).name
                meta["filename"] = filename
                if len(members.get(filename, ())) == 1:
                    meta["archive_member"] = members[filename][0]
            elif "/" in body and "\n" not in body:
                reference = body.strip()
                filename = PurePosixPath(reference).name
                if reference in members.get(filename, ()):
                    media_type, _ = mimetypes.guess_type(filename)
                    category = (media_type or "").partition("/")[0]
                    kind = category if category in ("image", "video") else "file"
                    meta.update(filename=filename, archive_member=reference)
            items.append(Message(f"{chat.id}:{i + 1}", chat.id, timestamp, None, sender.strip(), kind,
                                 body, (timestamp, i + 1, 0, i + 1), metadata=meta))
        self._last_messages = sorted(items, key=lambda m: m.position)
        self._last_chat = chat.id
        return self._last_messages

    def stream(self, chat, since=None, until=None, reverse=False, boundary=None):
        messages = self._messages(chat)
        if reverse:
            messages = reversed(messages)
        return (m for m in messages if (since is None or m.timestamp >= since)
                and (until is None or m.timestamp < until)
                and (boundary is None or (m.position < boundary if reverse else m.position > boundary)))

    def anchor(self, chat, message_id):
        return next((m for m in self._messages(chat) if m.id == message_id), None)
