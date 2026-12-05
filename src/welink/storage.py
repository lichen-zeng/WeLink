"""Discover WeChat stores and open stable, private copies of SQLite databases."""

from __future__ import annotations

import ctypes
import json
import os
import re
import shutil
import sqlite3
import sys
from contextlib import ExitStack
from pathlib import Path
from tempfile import TemporaryDirectory

from sqlcipher3 import dbapi2 as cipher


class HistoryError(Exception):
    def __init__(self, code: str, message: str):
        super().__init__(message)
        self.code = code


LIVE_ROOT = Path.home() / "Library/Containers/com.tencent.xinWeChat/Data/Documents/xwechat_files"
SQLITE_HEADER = b"SQLite format 3\0"
SHARD_NAME = re.compile(r"message_([0-9]+)\.db\Z")
CONTACT_DB = "contact/contact.db"
SESSION_DB = "session/session.db"
HEX_KEY = re.compile(r"[0-9a-fA-F]{64}")
LOCKED_MESSAGE = ("Encrypted WeChat history. Supply a local --key-file, or select a readable "
                  "database snapshot or WeChat transcript with --source.")


def account_stores(root: Path) -> list[Path]:
    return sorted(p / "db_storage" for p in root.iterdir() if (p / "db_storage").is_dir())


def locate(source: Path | None) -> Path:
    if source is not None:
        path = source.expanduser().resolve()
        if path.is_file():
            return path
        if (path / "db_storage").is_dir():
            return path / "db_storage"
        if path.is_dir() and ((path / "message").is_dir() or path.name == "db_storage"):
            return path
        if not path.is_dir():
            raise HistoryError("source_missing", "The selected history source does not exist.")
        if path.name != "xwechat_files":
            return path
    else:
        path = LIVE_ROOT
    if not path.is_dir():
        raise HistoryError("source_missing", "Use --source to select a database folder or chat export.")
    roots = account_stores(path)
    if len(roots) != 1:
        raise HistoryError("account_selection", f"Found {len(roots)} account stores. Select one account's db_storage with --source.")
    return roots[0]


def shards(root: Path) -> list[Path]:
    folder = root / "message"
    if not folder.is_dir():
        return []
    files = [p for p in folder.iterdir() if SHARD_NAME.fullmatch(p.name) and p.is_file()]
    return sorted(files, key=lambda p: int(SHARD_NAME.fullmatch(p.name)[1]))


def header(path: Path) -> bytes:
    with path.open("rb") as file:
        data = file.read(16)
    if len(data) != 16:
        raise HistoryError("invalid_database", f"Incomplete database header in {path.name}.")
    return data


def key_config(path: Path | None) -> dict:
    if path is None:
        return {}
    try:
        contents = path.expanduser().read_text(encoding="utf-8").strip()
        if HEX_KEY.fullmatch(contents):
            return {"passphrase_hex": contents}
        value = json.loads(contents)
    except (OSError, ValueError):
        raise HistoryError("key_file", "Expected a local UTF-8 key file containing JSON or a 64-hex account passphrase.") from None
    if not isinstance(value, dict) or not value:
        raise HistoryError("key_file", "Expected an account passphrase or a database key map.")
    return value


def database_key(config: dict, relative: str, salt: bytes) -> bytes:
    password = config.get("passphrase_hex")
    if password is not None:
        if not isinstance(password, str) or not HEX_KEY.fullmatch(password):
            raise HistoryError("key_file", "passphrase_hex must encode exactly 32 bytes.")
        return bytes.fromhex(password)
    salt_hex = ""
    if "keys" in config and "db_keys" not in config:
        # r266-tech/wx-cli schema 2 indexes derived keys by the database header salt.
        salt_hex = salt.hex()
        keys = config["keys"]
        value = keys.get(salt_hex) if isinstance(keys, dict) else None
    else:
        keys = config.get("db_keys", config)
        value = keys.get(relative) if isinstance(keys, dict) else None
        if isinstance(value, dict):
            value = value.get("enc_key")
    if not isinstance(value, str) or not HEX_KEY.fullmatch(value):
        raise HistoryError("key_file", f"Missing or invalid 32-byte raw database key for {relative}.")
    return f"x'{value}{salt_hex}'".encode("ascii")


def _signature(path: Path):
    try:
        stat = path.stat()
        return stat.st_dev, stat.st_ino, stat.st_size, stat.st_mtime_ns, stat.st_ctime_ns
    except FileNotFoundError:
        return None


def _copy_file(source: Path, destination: Path):
    # APFS supports cheap independent copies even for large live message shards.
    if sys.platform == "darwin":
        clone = ctypes.CDLL(None).clonefile
        if clone(os.fsencode(source), os.fsencode(destination), 0) == 0:
            return
    shutil.copyfile(source, destination)


def _snapshot(source: Path, stack: ExitStack) -> Path:
    files = [source, Path(str(source) + "-wal"), Path(str(source) + "-journal")]
    for _ in range(3):
        with ExitStack() as attempt:
            folder = Path(attempt.enter_context(TemporaryDirectory(prefix="welink-read-")))
            before = [_signature(p) for p in files]
            if before[0] is None:
                raise HistoryError("source_missing", f"Database disappeared: {source.name}.")
            try:
                for path, fingerprint in zip(files, before):
                    if fingerprint is not None:
                        target = folder / path.name
                        _copy_file(path, target)
                        target.chmod(0o600)
            except FileNotFoundError:
                continue
            if before == [_signature(p) for p in files]:
                stack.enter_context(attempt.pop_all())
                return folder / source.name
    raise HistoryError("source_busy", f"{source.name} changed while taking its snapshot. Retry the query.")


class Databases:
    def __init__(self, root: Path, config: dict, stack: ExitStack):
        self.root = root
        self.config = config
        self.stack = stack
        self.connections: dict[Path, sqlite3.Connection | cipher.Connection] = {}

    def open(self, path: Path):
        if path in self.connections:
            return self.connections[path]
        if header(path) != SQLITE_HEADER and not self.config:
            raise HistoryError("key_required", LOCKED_MESSAGE)
        copy = _snapshot(path, self.stack)
        first = header(copy)
        driver = sqlite3 if first == SQLITE_HEADER else cipher
        # On our copy SQLite can rebuild its transient WAL index or recover a journal.
        db = driver.connect(copy.as_uri() + "?mode=rw", uri=True)
        self.stack.callback(db.close)
        if driver is cipher:
            db.execute("PRAGMA cipher_log_level=NONE")
            db.set_key(database_key(self.config, path.relative_to(self.root).as_posix(), first))
        db.execute("PRAGMA query_only=ON")
        db.execute("PRAGMA trusted_schema=OFF")
        try:
            db.execute("SELECT count(*) FROM sqlite_master").fetchone()
        except (sqlite3.DatabaseError, cipher.DatabaseError):
            code = "unlock_failed" if driver is cipher else "invalid_database"
            raise HistoryError(code, f"Cannot read {path.name}. Check the selected source, database key and format.") from None
        db.row_factory = driver.Row
        self.connections[path] = db
        return db
