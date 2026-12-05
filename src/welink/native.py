"""Read session, contact and message tables from a WeChat 4.x account."""

from __future__ import annotations

import heapq
import re
from collections import defaultdict
from datetime import datetime
from pathlib import Path

from .messages import Chat, Message, decode_content, describe, table_hash
from .storage import CONTACT_DB, SESSION_DB, Databases, HistoryError, SHARD_NAME, shards


def _columns(db, table):
    # Callers supply fixed schema names or a locally constructed MD5 table name.
    return {row[1].lower() for row in db.execute(f'PRAGMA table_info("{table}")')}


def _optional(columns, *names):
    return [name if name.lower() in columns else f"NULL AS {name}" for name in names]


class NativeHistory:
    def __init__(self, databases: Databases):
        self.databases = databases
        root = databases.root
        files = shards(root)
        if not files:
            raise HistoryError("unsupported_schema", "No message/message_N.db shards in this source.")
        self.contacts: dict[str, tuple] = {}
        self.room_names = {}
        self.tables: dict[str, list] = defaultdict(list)
        sessions: dict[str, int | None] = {}
        known_ids = set()
        for file in files:
            db = databases.open(file)
            number = int(SHARD_NAME.fullmatch(file.name)[1])
            for (name,) in db.execute("SELECT name FROM sqlite_master WHERE type='table'"):
                match = re.fullmatch(r"Msg_([a-f0-9]{32})", name, re.I)
                if match:
                    self.tables[match[1].lower()].append((number, db))
            cols = _columns(db, "Name2Id")
            if "user_name" in cols:
                known_ids.update(r[0] for r in db.execute("SELECT user_name FROM Name2Id") if r[0])
        contact_file = root / CONTACT_DB
        if contact_file.is_file():
            db = databases.open(contact_file)
            cols = _columns(db, "contact")
            if "username" not in cols:
                raise HistoryError("unsupported_schema", "contact.db has no recognized contact table.")
            fields = _optional(cols, "nick_name", "remark", "alias", "small_head_url", "big_head_url")
            for row in db.execute("SELECT username, " + ", ".join(fields) + " FROM contact"):
                if row[0]:
                    self.contacts[row[0]] = tuple(row[1:])
            known_ids.update(self.contacts)
            if {"chat_room_name", "user_name", "display_name"} <= _columns(db, "chat_room"):
                self.room_names = {(room, user): display for room, user, display in
                                   db.execute("SELECT chat_room_name, user_name, display_name FROM chat_room") if display}
        session_file = root / SESSION_DB
        if session_file.is_file():
            db = databases.open(session_file)
            cols = _columns(db, "SessionTable")
            if "username" not in cols:
                raise HistoryError("unsupported_schema", "session.db has no recognized SessionTable.")
            time = next((c for c in ("sort_timestamp", "last_timestamp") if c in cols), "NULL")
            sessions = {r[0]: r[1] for r in db.execute(f"SELECT username, {time} FROM SessionTable") if r[0]}
            known_ids.update(sessions)
        if not self.tables and not sessions:
            raise HistoryError("unsupported_schema", "No recognized conversations or Msg_<md5> tables.")
        by_hash = {table_hash(s): s for s in known_ids}
        ids = set(sessions)
        ids.update(by_hash.get(h, "table:" + h) for h in self.tables)
        self.chats = {}
        for chat_id in sorted(ids):
            nick, remark, alias, *_ = self.contacts.get(chat_id, (None,) * 5)
            kind = "group" if chat_id.endswith("@chatroom") else "private"
            if chat_id.startswith("table:"):
                kind = "unknown"
            elif chat_id.startswith("gh_"):
                kind = "official_account"
            self.chats[chat_id] = Chat(chat_id, remark or nick or alias or chat_id, kind, nick, remark, alias, sessions.get(chat_id))

    @staticmethod
    def _hash(chat):
        return chat.id[6:] if chat.id.startswith("table:") else table_hash(chat.id)

    def _rows(self, chat, number, db, since=None, until=None, reverse=False, boundary=None, local_id=None):
        digest = self._hash(chat)
        table = "Msg_" + digest
        cols = _columns(db, table)
        if not {"local_id", "local_type", "create_time", "message_content"} <= cols:
            raise HistoryError("unsupported_schema", "A message table lacks the ID, type, timestamp or content column.")
        sequence = "COALESCE(m.sort_seq, m.local_id)" if "sort_seq" in cols else "m.local_id"
        optional = _optional(cols, "server_id", "WCDB_CT_message_content", "compress_content")
        join, sender = "", "NULL"
        if "real_sender_id" in cols and "user_name" in _columns(db, "Name2Id"):
            join = " LEFT JOIN Name2Id AS n ON n.rowid=m.real_sender_id"
            sender = "n.user_name"
        terms, params = [], []
        for value, expression in ((since, "m.create_time >= ?"), (until, "m.create_time < ?"), (local_id, "m.local_id = ?")):
            if value is not None:
                terms.append(expression)
                params.append(value)
        if boundary is not None:
            operator = "<" if reverse else ">"
            terms.append(f"(m.create_time, {sequence}, ?, m.local_id) {operator} (?, ?, ?, ?)")
            params.extend((number, *boundary))
        where = " WHERE " + " AND ".join(terms) if terms else ""
        order = "DESC" if reverse else "ASC"
        sql = (f'SELECT m.local_id, m.local_type, m.create_time, m.message_content, {sequence}, {sender}, '
               f'{", ".join(optional)} FROM "{table}" AS m{join}{where} '
               f'ORDER BY m.create_time {order}, {sequence} {order}, m.local_id {order}')
        for local, raw_type, timestamp, data, seq, sender_id, server, marker, compressed in db.execute(sql, params):
            body, issue = decode_content(data or compressed, marker)
            mapped_sender = sender_id
            if chat.kind == "group" and body:
                prefix, split, rest = body.partition(":\n")
                if split and (prefix == sender_id or re.fullmatch(r"wxid_[\w-]+", prefix)
                              or (sender_id in (None, chat.id) and prefix in self.contacts)):
                    sender_id, body = prefix, rest
            if chat.kind == "group" and sender_id == chat.id:
                sender_id = None
            kind, body, meta = describe(raw_type, body)
            if issue:
                meta["content_status"] = issue
            if mapped_sender and mapped_sender != sender_id:
                meta["mapped_sender_id"] = mapped_sender
            nick, remark, alias, small, large = self.contacts.get(sender_id, (None,) * 5)
            group_name = self.room_names.get((chat.id, sender_id))
            for key, value in (("sender_nickname", nick), ("sender_remark", remark),
                               ("group_nickname", group_name), ("sender_avatar", small or large)):
                if value:
                    meta[key] = value
            if kind == "file" and meta.get("filename"):
                self._file_reference(timestamp, meta)
            yield Message(f"m:{digest}:{number}:{local}", chat.id, timestamp, sender_id,
                          group_name or remark or nick or alias or sender_id, kind, body, (timestamp, seq, number, local),
                          str(server) if server else None, str(raw_type), meta)

    def _file_reference(self, timestamp, meta):
        name = meta["filename"]
        if Path(name).name != name or name in (".", "..") or "\x00" in name:
            return
        month = datetime.fromtimestamp(timestamp).strftime("%Y-%m")
        root = self.databases.root.parent / "msg/file"
        path = root / month / name
        try:
            if path.resolve().is_relative_to(root.resolve()) and path.is_file():
                if "size_bytes" not in meta or path.stat().st_size == meta["size_bytes"]:
                    meta["local_path_candidate"] = str(path)
        except (OSError, RuntimeError):
            pass  # An unavailable attachment still has a timeline entry.

    def stream(self, chat, since=None, until=None, reverse=False, boundary=None):
        streams = (self._rows(chat, n, db, since, until, reverse, boundary)
                   for n, db in self.tables.get(self._hash(chat), ()))
        return heapq.merge(*streams, key=lambda m: m.position, reverse=reverse)

    def anchor(self, chat, message_id):
        match = re.fullmatch(r"m:([a-f0-9]{32}):([0-9]+):([0-9]+)", message_id)
        if match and match[1] == self._hash(chat) and len(match[2]) <= 10 and len(match[3]) <= 19:
            for n, db in self.tables.get(match[1], ()):
                if n == int(match[2]) and int(match[3]) < (1 << 63):
                    return next(self._rows(chat, n, db, local_id=int(match[3])), None)
        return None
