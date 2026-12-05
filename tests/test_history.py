import hashlib
import json
import os
import secrets
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from contextlib import closing
from datetime import datetime, timezone
from pathlib import Path
from unittest.mock import patch
from zipfile import ZipFile

from keychain_fixture import disposable_keychain
from sqlcipher3 import dbapi2 as cipher

from welink import core, storage
from welink.messages import decode_content, describe, zstd
from welink.storage import HistoryError


ROOM = "lab@chatroom"
FRIEND = "sample_friend"
T = int(datetime(2026, 12, 1, tzinfo=timezone.utc).timestamp())


def name(chat):
    return "Msg_" + hashlib.md5(chat.encode()).hexdigest()


def open_db(path, key=None):
    path.parent.mkdir(parents=True, exist_ok=True)
    if key is None:
        return sqlite3.connect(path)
    db = cipher.connect(str(path))
    db.set_key(key)
    return db


def create_shard(path, chat, senders, rows, key=None):
    with closing(open_db(path, key)) as db:
        db.execute("CREATE TABLE Name2Id(user_name TEXT)")
        db.executemany("INSERT INTO Name2Id VALUES (?)", [(s,) for s in senders])
        db.execute(f"CREATE TABLE {name(chat)} (local_id INTEGER PRIMARY KEY, server_id INTEGER, "
                   "local_type INTEGER, sort_seq INTEGER, real_sender_id INTEGER, create_time INTEGER, "
                   "message_content, WCDB_CT_message_content INTEGER)")
        db.executemany(f"INSERT INTO {name(chat)} VALUES (?,?,?,?,?,?,?,?)", rows)
        db.commit()


def source_fingerprints(root):
    return {p.relative_to(root): (p.stat().st_mtime_ns, hashlib.sha256(p.read_bytes()).hexdigest())
            for p in root.rglob("*") if p.is_file()}


def cli(*args, **env):
    return subprocess.run([str(Path(sys.executable).with_name("welink")), *map(str, args)],
                          capture_output=True, text=True, env={**os.environ, **env})


class TimelineTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name) / "db_storage"
        with closing(open_db(self.root / "contact/contact.db")) as c:
            c.execute("CREATE TABLE contact(username TEXT, nick_name TEXT, remark TEXT, alias TEXT)")
            c.executemany("INSERT INTO contact VALUES (?,?,?,?)", [
                (ROOM, "Reading Group", "课程群", None), ("sample_member", "Lin", "林同学", "Lin"),
                (FRIEND, "A friend", "课程群", None)])
            c.commit()
        with closing(open_db(self.root / "session/session.db")) as c:
            c.execute("CREATE TABLE SessionTable(username TEXT, sort_timestamp INTEGER)")
            c.execute("INSERT INTO SessionTable VALUES (?,?)", (ROOM, T))
            c.commit()
        quote = '<msg><appmsg><type>57</type><title>收到</title><refermsg><svrid>81001</svrid><displayname>Lin</displayname><content>参考材料</content></refermsg></appmsg></msg>'
        create_shard(self.root / "message/message_0.db", ROOM, [ROOM, "sample_member"], [
            (1, 81001, 1, 10, 2, T, "sample_member:\n请周四交期末作业 📝", 0),
            (2, 81002, 3, 20, 2, T, '<msg><img/></msg>', 0),
            (3, 81003, 30001, 50, None, T + 20, bytes([255]), 0)])
        create_shard(self.root / "message/message_1.db", ROOM, ["sample_member", ROOM], [
            (1, 81004, 1, 20, 1, T, zstd.compress("不是周四，改到周五".encode()), 4),
            (2, 9007199254740995, (57 << 32) + 49, 30, 1, T + 2, quote, 0),
            (3, 81006, 10000, 60, None, T + 86400, "A member joined", 0)])
        create_shard(self.root / "message/message_4.db", FRIEND, [FRIEND], [
            (1, 91001, 1, 1, 1, T - 10, "字面量 100%_done", 0)])

    def test_discovery_senders_and_chronology(self):
        original = source_fingerprints(self.root)
        with core.open_history(self.root.parent) as h:
            self.assertEqual([c["id"] for c in core.chats(h, "课程")["items"]], [ROOM, FRIEND])
            with self.assertRaisesRegex(HistoryError, "Multiple chats"):
                core.messages(h, chat="课程群")
            rows = core.messages(h, chat="Reading Group")["items"]
            self.assertEqual([r["type"] for r in rows], ["text", "image", "text", "quote", "unknown", "system"])
            self.assertEqual([r["sender_name"] for r in rows[:4]], ["林同学"] * 4)
            self.assertEqual(rows[0]["content"], "请周四交期末作业 📝")
            self.assertEqual(rows[3]["server_id"], "9007199254740995")
            self.assertEqual(rows[4]["metadata"]["content_status"], "unsupported_binary_content")
            self.assertEqual(len({r["id"] for r in rows}), 6)
        self.assertEqual(source_fingerprints(self.root), original)

    def test_time_search_recent_pages_and_context(self):
        with core.open_history(self.root) as h:
            hits = core.messages(h, chat=ROOM, keyword="周五", since=T, until=T + 1)["items"]
            self.assertEqual(len(hits), 1)
            anchor = hits[0]["id"]
            around = core.context(h, chat=ROOM, message_id=anchor, before=1, after=1)["items"]
            self.assertEqual([r["type"] for r in around], ["image", "text", "quote"])
            self.assertEqual(around[2]["metadata"]["quote"]["server_id"], "81001")
            self.assertEqual(core.messages(h, keyword="%_")["items"][0]["chat_id"], FRIEND)
            self.assertEqual(core.messages(h, keyword="参考材料")["items"][0]["type"], "quote")
            parts = [core.messages(h, chat=ROOM, recent=True, limit=2, offset=i) for i in (0, 2, 4)]
            self.assertEqual([p["next_offset"] for p in parts], [2, 4, None])
            self.assertEqual([r for p in reversed(parts) for r in p["items"]], core.messages(h, chat=ROOM)["items"])
            with self.assertRaisesRegex(HistoryError, "does not identify"):
                core.context(h, chat=FRIEND, message_id=anchor)
            with self.assertRaises(HistoryError):
                core.messages(h, chat=ROOM, since=T, until=T)

    def test_schema_drift_and_unknown_chat_table(self):
        other = self.root / "message/message_5.db"
        with closing(open_db(other)) as db:
            db.execute(f"CREATE TABLE {name('orphan')} (local_id INTEGER PRIMARY KEY, local_type, create_time, message_content)")
            db.execute(f"INSERT INTO {name('orphan')} VALUES (1, 1, ?, 'older layout')", (T,))
            db.commit()
        with core.open_history(self.root) as h:
            chat = next(c for c in h.chats.values() if c.id.startswith("table:"))
            item = core.messages(h, chat=chat.id)["items"][0]
            self.assertIsNone(item["sender_id"])
            self.assertEqual(item["content"], "older layout")
        with closing(open_db(other)) as db:
            db.execute(f"ALTER TABLE {name('orphan')} RENAME COLUMN local_type TO changed")
        with core.open_history(self.root) as h, self.assertRaisesRegex(HistoryError, "lacks"):
            core.messages(h, chat=chat.id)

    def test_quoted_article_sender_prefix_and_file_reference(self):
        file = self.root / "message/message_2.db"
        folder = self.root.parent / "msg/file" / datetime.fromtimestamp(T).strftime("%Y-%m")
        folder.mkdir(parents=True)
        (folder / "sample.pdf").write_bytes(b"fixture")
        xml = '<msg><appmsg><title>sample.pdf</title><type>6</type><appattach><totallen>7</totallen></appattach></appmsg></msg>'
        quote = ('<msg><appmsg><type>57</type><title>reply</title><refermsg><fromusr>sample_member</fromusr>'
                 '<content><msg><appmsg><title>Article in the group</title></appmsg></msg></content></refermsg></appmsg></msg>')
        create_shard(file, ROOM, [ROOM, "sample_member"], [
            (1, 11, 1, 70, 2, T, "wxid_other_member:\nAgenda", 0),
            (2, 12, 49, 71, 2, T, xml, 0), (3, 13, 49, 72, 2, T, quote, 0)])
        with core.open_history(self.root) as h:
            rows = core.messages(h, chat=ROOM, since=T, until=T + 1)["items"][-3:]
            self.assertEqual(rows[0]["sender_id"], "wxid_other_member")
            self.assertEqual(rows[0]["metadata"]["mapped_sender_id"], "sample_member")
            self.assertTrue((folder / "sample.pdf").samefile(rows[1]["metadata"]["local_path_candidate"]))
            self.assertEqual(rows[2]["metadata"]["quote"]["content"], "Article in the group")
            self.assertEqual(len(core.messages(h, keyword="article in the group")["items"]), 1)

    def test_cli_agent_question_and_errors(self):
        result = cli("chats", "search", "Reading", WELINK_SOURCE=str(self.root))
        self.assertEqual(result.returncode, 0, result.stderr)
        chat = json.loads(result.stdout)["items"][0]["id"]
        def query(*args):
            result = cli("--source", self.root, "messages", *args, "--chat", chat)
            self.assertEqual(result.returncode, 0, result.stderr)
            return json.loads(result.stdout)["items"]
        hit = query("search", "--keyword", "期末作业", "--since", "2026-12-01T00:00:00Z",
                    "--until", "2026-12-02T00:00:00+00:00")[0]
        context = query("context", "--id", hit["id"], "--before", "0", "--after", "2")
        self.assertIn("改到周五", context[-1]["content"])
        for args, code in [(("messages", "get", "--chat", chat, "--limit", "0"), "invalid_range"),
                           (("messages", "get", "--chat", chat, "--since", "tomorrow"), "usage"),
                           (("messages", "search", "--keyword", " "), "empty_keyword")]:
            failed = cli("--source", self.root, *args)
            self.assertNotEqual(failed.returncode, 0)
            self.assertEqual(failed.stdout, "")
            self.assertEqual(json.loads(failed.stderr)["error"]["code"], code)


class SourceTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        vault = disposable_keychain()
        vault.__enter__()
        cls.addClassCleanup(vault.__exit__, None, None, None)

    def test_salt_key_map_and_new_message_shard(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder) / "db_storage"
            key_file = Path(folder) / "config.json"
            keys = {}
            def add_shard(number, body):
                path = root / f"message/message_{number}.db"
                raw = secrets.token_hex(32)
                create_shard(path, ROOM, [ROOM, FRIEND], [(1, 11 + number, 1, 1, 2, T + number, body, 0)],
                             key=f"x'{raw}'".encode("ascii"))
                keys[storage.header(path).hex()] = raw

            add_shard(0, "first event")
            key_file.write_text(json.dumps({"schema_version": 2, "keys": keys}))
            self.assertEqual(core.status(root, key_file)["access"], "unlocked")
            add_shard(2, "later event")
            original = source_fingerprints(root)
            for args in [("status",), ("chats", "list"), ("messages", "recent", "--chat", ROOM)]:
                result = cli("--source", root, *args, WELINK_KEY_FILE=str(key_file))
                self.assertEqual(result.returncode, 1)
                error = json.loads(result.stderr)["error"]
                self.assertEqual(error["code"], "key_file")
                self.assertIn("message/message_2.db", error["message"])
                self.assertEqual(result.stdout, "")
                for secret in [*keys, *keys.values()]:
                    self.assertNotIn(secret, result.stderr)

            key_file.write_text(json.dumps({"schema_version": 2, "keys": keys}))
            result = cli("--source", root, "--key-file", key_file, "messages", "recent", "--chat", ROOM)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual([m["content"] for m in json.loads(result.stdout)["items"]], ["first event", "later event"])
            self.assertEqual(core.status(root, key_file)["access"], "unlocked")
            self.assertEqual(original, source_fingerprints(root))

    def test_hex_passphrase_and_encrypted_metadata(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder) / "db_storage"
            create_shard(root / "message/message_0.db", ROOM, [ROOM], [])
            password = b"\0" + secrets.token_bytes(31)
            key_file = Path(folder) / "passphrase.txt"
            key_file.write_bytes(password.hex().upper().encode("ascii") + b"\r\n")
            for relative, table in [(storage.CONTACT_DB, "contact"), (storage.SESSION_DB, "SessionTable")]:
                with closing(open_db(root / relative, password)) as db:
                    db.execute(f"CREATE TABLE {table}(username TEXT)")
                    db.commit()
            status = core.status(root)
            self.assertEqual((status["non_plaintext_shards"], status["access"]), (0, "key_required"))
            result = cli("--source", root, "status", WELINK_KEY_FILE=str(key_file))
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(json.loads(result.stdout)["access"], "unlocked")
            with core.open_history(root, key_file) as h:
                self.assertEqual(core.chats(h)["items"][0]["id"], ROOM)
            key_file.write_text(secrets.token_hex(32))
            result = cli("--source", root, "status", WELINK_KEY_FILE=str(key_file))
            self.assertEqual(result.returncode, 1)
            self.assertEqual(json.loads(result.stderr)["error"]["code"], "unlock_failed")
            self.assertEqual(result.stdout, "")

    def test_encrypted_live_wal_and_uncommitted_row(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder) / "db_storage"
            path = root / "message/message_0.db"
            password = b"\0" + secrets.token_bytes(31)
            create_shard(path, ROOM, [ROOM, FRIEND], [], key=password)
            keys = Path(folder) / "key.json"
            keys.write_text(json.dumps({"passphrase_hex": password.hex()}))
            with closing(open_db(path, password)) as writer:
                self.assertEqual(writer.execute("PRAGMA journal_mode=wal").fetchone()[0], "wal")
                writer.execute("PRAGMA wal_autocheckpoint=0")
                sql = f"INSERT INTO {name(ROOM)} VALUES (?,?,1,?,2,?,?,0)"
                writer.execute(sql, (1, 1, 1, T, "committed in WAL"))
                writer.commit()
                writer.execute(sql, (2, 2, 2, T + 1, "pending transaction"))
                original = source_fingerprints(root)
                self.assertEqual(core.status(root)["shards_with_wal"], 1)
                with core.open_history(root, keys) as h:
                    self.assertEqual([r["content"] for r in core.messages(h, chat=ROOM)["items"]], ["committed in WAL"])
                self.assertEqual(original, source_fingerprints(root))
                writer.rollback()
                writer.execute(sql, (2, 2, 2, T + 1, "committed later"))
                writer.commit()
                with core.open_history(root, keys) as h:
                    self.assertEqual(core.messages(h, chat=ROOM, recent=True, limit=1)["items"][0]["content"], "committed later")
            with path.open("rb") as file:
                salt = file.read(16)
            raw = hashlib.pbkdf2_hmac("sha512", password, salt, 256000, 32)
            keys.write_text(json.dumps({"db_keys": {"message/message_0.db": raw.hex()}}))
            with core.open_history(root, keys) as h:
                self.assertEqual(len(core.messages(h, chat=ROOM)["items"]), 2)
            for config, code in [(None, "key_required"), ({"passphrase_hex": "z" * 64}, "key_file"),
                                 ({"passphrase_hex": secrets.token_hex(32)}, "unlock_failed")]:
                args = ["--source", root, "chats", "list"]
                if config:
                    keys.write_text(json.dumps(config))
                    args[0:0] = ["--key-file", keys]
                result = cli(*args)
                self.assertEqual(result.returncode, 1)
                self.assertEqual(json.loads(result.stderr)["error"]["code"], code)
                self.assertNotIn(password.hex(), result.stderr)

    def test_changed_snapshot_is_retried(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "file"
            path.write_bytes(b"first")
            copy = storage._copy_file
            def racing_copy(src, dst):
                copy(src, dst)
                if src.read_bytes() == b"first":
                    src.write_bytes(b"second version")
            with storage.ExitStack() as stack, patch.object(storage, "_copy_file", racing_copy):
                copied = storage._snapshot(path, stack)
                self.assertEqual(copied.read_bytes(), b"second version")
            self.assertFalse(copied.exists())

    def test_multiple_accounts_need_an_explicit_selection(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder) / "xwechat_files"
            for user in ("account-a", "account-b"):
                (root / user / "db_storage").mkdir(parents=True)
            self.assertEqual(len(core.status(root)["accounts"]), 2)
            with self.assertRaisesRegex(HistoryError, "Select one account"):
                storage.locate(root)

    def test_upstream_zstd_fixture(self):
        # Published synthetic SQL from pandorafuture/wx-cli, under its MIT license.
        fixture = Path(__file__).parent / "fixtures/wx-cli-zstd.sql"
        with closing(sqlite3.connect(":memory:")) as db:
            db.execute("CREATE TABLE fixture_messages(sort_seq, server_id, local_type, sender, talker, create_time, message_content, wcdb_ct)")
            db.executescript(fixture.read_text())
            raw_type, data, marker = db.execute("SELECT local_type, message_content, wcdb_ct FROM fixture_messages").fetchone()
        body, issue = decode_content(data, marker)
        kind, text, metadata = describe(raw_type, body)
        self.assertIsNone(issue)
        self.assertEqual(kind, "link")
        self.assertIn("Test Article Link", text)
        self.assertEqual(metadata["url"], "https://example.com/test-article")

    def test_export_multiline_context_and_attachments(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "课程群.zip"
            with ZipFile(path, "w") as f:
                f.writestr("聊天记录.txt", "·同学甲\n2026年12月1日 09:00\n第一行\n第二行\n\n"
                           "·同学乙\n2026年12月1日 09:00\n[图片] sample.jpg\n\n"
                           "·同学甲\n2026年12月1日 09:01\n[聊天记录]\n    ·嵌套\n    2026年12月1日 09:00\n    原文")
                f.writestr("聊天记录内的图片、视频和文件/sample.jpg", b"synthetic")
            with core.open_history(Path(folder)) as h:
                rows = core.messages(h, chat="课程群")["items"]
                self.assertEqual(len(rows), 3)
                self.assertEqual(rows[0]["content"], "第一行\n第二行")
                self.assertIsNone(rows[0]["sender_id"])
                self.assertEqual(rows[1]["metadata"]["archive_member"], "聊天记录内的图片、视频和文件/sample.jpg")
                self.assertEqual(rows[2]["type"], "forwarded")
                self.assertEqual(core.context(h, chat="课程群", message_id=rows[1]["id"])["items"], rows)
            unsupported = Path(folder) / "other.txt"
            unsupported.write_text("not a timestamped chat")
            with core.open_history(unsupported) as h, self.assertRaisesRegex(HistoryError, "timestamp"):
                core.messages(h, chat="other")

    def test_export_member_as_message_body(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "sample.zip"
            with ZipFile(path, "w") as archive:
                archive.writestr("聊天记录.txt", "·A\n2026年12月1日 09:00\nimages/photo.png\n\n"
                                 "·B\n2026年12月1日 09:01\nother/photo.png")
                archive.writestr("images/photo.png", b"fixture")
            with core.open_history(path) as h:
                first, second = core.messages(h, chat="sample")["items"]
                self.assertEqual((first["type"], first["metadata"]["archive_member"]), ("image", "images/photo.png"))
                self.assertEqual((second["type"], second["content"]), ("text", "other/photo.png"))


if __name__ == "__main__":
    unittest.main()
