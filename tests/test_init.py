import hashlib
import json
import os
import plistlib
import secrets
import subprocess
import sys
import tempfile
import unittest
from contextlib import closing
from pathlib import Path
from unittest.mock import patch

from keychain_fixture import disposable_keychain
from test_history import FRIEND, ROOM, T, create_shard, open_db, source_fingerprints
from welink import enrollment, keychain, storage


@unittest.skipUnless(sys.platform == "darwin", "macOS Keychain integration")
class InitTests(unittest.TestCase):
    def setUp(self):
        vault = disposable_keychain()
        self.chain = vault.__enter__()
        self.addCleanup(vault.__exit__, None, None, None)
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name)
        self.accounts = self.tmp / "xwechat_files"
        self.root = self.accounts / "wxid_fixture_1234" / "db_storage"
        self.app = self.tmp / "WeChat.app"
        contents = self.app / "Contents"
        contents.mkdir(parents=True)
        (contents / "Info.plist").write_bytes(plistlib.dumps({
            "CFBundleIdentifier": "com.tencent.xinWeChat", "CFBundleShortVersionString": "4.2.1",
            "CFBundleVersion": "270604"}))
        self.keys = {}
        for i in (0, 2):
            relative = f"message/message_{i}.db"
            value = self.keys[relative] = secrets.token_hex(32)
            create_shard(self.root / relative, ROOM, [ROOM, FRIEND],
                         [(1, 100 + i, 1, i, 2, T + i, f"fixture event {i}", 0)], key=f"x'{value}'".encode())
        for relative, table in [(storage.CONTACT_DB, "contact"), (storage.SESSION_DB, "SessionTable")]:
            value = self.keys[relative] = secrets.token_hex(32)
            with closing(open_db(self.root / relative, f"x'{value}'".encode())) as db:
                db.execute(f"CREATE TABLE {table}(username TEXT)")
                db.commit()
        self.config = self.tmp / "wx-cli.json"

    def run_cli(self, *args, input_text=None, error=None):
        env = dict(os.environ)
        for name in ("WELINK_SOURCE", "WELINK_KEY_FILE"):
            env.pop(name, None)
        env["WECHAT_CLI_CONFIG"] = str(self.config)
        result = subprocess.run([str(Path(sys.executable).with_name("welink")), *map(str, args)], cwd=self.tmp,
                                input=input_text, text=True, capture_output=True, env=env)
        for secret in self.keys.values():
            self.assertFalse(secret in result.stdout or secret in result.stderr, "Credential leaked in CLI output")
        self.assertEqual(result.returncode, 1 if error else 0, result.stderr)
        if error:
            self.assertEqual(result.stdout, "")
            details = json.loads(result.stderr)["error"]
            self.assertEqual(details["code"], error)
            return details
        self.assertEqual(result.stderr, "")
        return json.loads(result.stdout)

    def test_enroll_query_and_failed_refresh(self):
        before = source_fingerprints(self.root)
        with patch.object(storage, "LIVE_ROOT", self.accounts):
            with patch.dict(os.environ, WECHAT_CLI_CONFIG=str(self.config)):
                with self.assertRaises(storage.HistoryError) as missing:
                    enrollment.initialize(app=self.app)
        self.assertEqual(missing.exception.code, "provisioning_required")
        self.assertEqual(missing.exception.details["message_shards"], 2)
        self.assertEqual(keychain.active(), {})
        keys = self.tmp / "keys.json"
        keys.write_text(json.dumps({"db_keys": self.keys, "unrelated": "omit this field"}))
        result = self.run_cli("init", "--source", self.accounts, "--app", self.app, "--key-file", keys)
        self.assertEqual((result["verified_databases"], result["application"]["build"]), (4, "270604"))
        keys.unlink()
        self.assertEqual(keychain.active()["credentials"], {"db_keys": self.keys})
        self.assertEqual(self.run_cli("status")["access"], "unlocked")
        self.assertEqual(self.run_cli("chats", "list")["items"][0]["id"], ROOM)
        other = self.accounts / "second_account" / "db_storage"
        create_shard(other / "message/message_0.db", FRIEND, [FRIEND], [], key=secrets.token_bytes(32))
        self.run_cli("--source", other, "chats", "list", error="key_required")
        self.run_cli("init", "--source", self.accounts, "--app", self.app, error="account_selection")
        for relative in ("message/message_2.db", storage.CONTACT_DB, storage.SESSION_DB):
            incomplete = self.keys.copy()
            del incomplete[relative]
            failure = self.run_cli("init", "--app", self.app, "--key-stdin",
                                   input_text=json.dumps({"db_keys": incomplete}), error="key_file")
            self.assertIn(relative, failure["message"])
        wrong = {**self.keys, storage.SESSION_DB: secrets.token_hex(32)}
        self.run_cli("init", "--app", self.app, "--key-stdin",
                     input_text=json.dumps({"db_keys": wrong}), error="unlock_failed")
        hits = self.run_cli("messages", "search", "--keyword", "fixture", "--chat", ROOM)["items"]
        self.assertEqual([m["content"] for m in hits], ["fixture event 0", "fixture event 2"])
        self.assertEqual(source_fingerprints(self.root), before)

    def test_wx_cli_authorized_handoff(self):
        import Security as sec

        db_root = str(self.root.parent.resolve())
        wxid = "wxid_fixture"
        reference = hashlib.sha256((db_root + "\0" + wxid).encode()).hexdigest()
        salts = {storage.header(self.root / path).hex(): value for path, value in self.keys.items()}
        record = {"db_root": db_root, "wxid": wxid, "schema_version": 1,
                  "keys": salts, "image_key": "unused-fixture"}
        cfg = {"schema_version": 3, "db_root": db_root, "wxid": wxid, "key_store": "keychain",
               "key_store_ref": reference}
        self.config.write_text(json.dumps(cfg))
        args = ("init", "--source", self.root, "--app", self.app)
        self.run_cli(*args, error="provisioning_required")
        service = "com.r266.wechat-cli.runtime-keys.v1"
        payload = json.dumps(record).encode()
        # The upstream Go implementation writes a legacy generic password using this exact API.
        status, _ = sec.SecKeychainAddGenericPassword(self.chain, len(service), service.encode(),
                                                      len(reference), reference.encode(), len(payload), payload, None)
        self.assertEqual(status, 0)
        self.config.write_text(json.dumps({**cfg, "key_store_ref": "0" * 64}))
        self.run_cli(*args, "--from-wx-cli", error="provider_account")
        self.assertEqual(keychain.active(), {})
        self.config.write_text(json.dumps(cfg))
        with patch.object(sec, "SecItemCopyMatching", return_value=(sec.errSecUserCanceled, None)):
            with self.assertRaises(storage.HistoryError) as refused:
                enrollment.initialize(self.root, app=self.app, provider=self.config)
        self.assertEqual(refused.exception.code, "keychain_access_required")
        self.assertEqual(keychain.active(), {})
        self.assertEqual(self.run_cli(*args)["verified_databases"], 4)
        self.assertEqual(keychain.active()["credentials"], {"keys": salts})
        self.assertTrue(keychain.read(service, reference, interactive=False) == record)
        self.config.unlink()
        self.assertEqual(self.run_cli("messages", "recent", "--chat", ROOM, "--limit", "1")["items"][0]["type"], "text")

    def test_account_passphrase_and_atomic_replacement(self):
        password = secrets.token_bytes(32)
        second = self.accounts / "second_account" / "db_storage"
        create_shard(second / "message/message_0.db", FRIEND, [FRIEND], [], key=password)
        self.run_cli("--source", self.root, "init", "--app", self.app, "--key-stdin",
                     input_text=json.dumps(self.keys))
        self.run_cli("init", "--source", second, "--app", self.app, "--key-stdin", input_text=password.hex())
        self.assertEqual(keychain.active()["source"], str(second.resolve()))
        self.assertTrue(keychain.active()["credentials"] == {"passphrase_hex": password.hex()})
        self.assertEqual(self.run_cli("chats", "list")["items"][0]["id"], FRIEND)
        self.run_cli("--source", self.root, "chats", "list", error="key_required")
