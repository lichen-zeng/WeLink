"""Enroll one native account from an owner-provided credential or an existing wx-cli handoff."""

from __future__ import annotations

import hashlib
import os
import plistlib
from pathlib import Path

from . import keychain
from .storage import (SQLITE_HEADER, HistoryError, header, key_config, locate,
                      required_databases, verify_credentials)


def installation(app: Path | None):
    bundles = [app.expanduser()] if app else [
        folder / name for folder in (Path("/Applications"), Path.home() / "Applications")
        for name in ("WeChat.app", "Weixin.app")]
    for bundle in bundles:
        try:
            with (bundle / "Contents/Info.plist").open("rb") as f:
                info = plistlib.load(f)
        except (FileNotFoundError, plistlib.InvalidFileException):
            continue
        if isinstance(info, dict) and info.get("CFBundleIdentifier") == "com.tencent.xinWeChat":
            return {"path": str(bundle.resolve()), "version": info.get("CFBundleShortVersionString"),
                    "build": info.get("CFBundleVersion")}
    if app:
        raise HistoryError("app_not_found", "The selected bundle does not identify itself as WeChat for Mac.")
    return None


def wx_cli_config():
    return Path(os.getenv("WECHAT_CLI_CONFIG") or os.getenv("WX_MCP_CONFIG") or "~/.config/wxcli/config.json").expanduser()


def wx_cli_credentials(path: Path, root: Path) -> dict:
    # Account reference and record validation follow the MIT-licensed r266 wx-cli keystore.
    if not path.expanduser().is_file():
        raise HistoryError("provider_missing", "No wx-cli handoff configuration exists at the selected path.")
    cfg = key_config(path)
    db_root, wxid = cfg.get("db_root"), cfg.get("wxid")
    if not (isinstance(db_root, str) and Path(db_root).is_absolute()
            and (Path(db_root) / "db_storage").resolve() == root
            and isinstance(wxid, str) and wxid.strip()):
        raise HistoryError("provider_account", "The wx-cli configuration does not identify the selected account directory.")
    if cfg.get("keys"):
        return {"keys": cfg["keys"]}
    if cfg.get("key_store") != "keychain":
        return {}
    reference = hashlib.sha256((db_root.strip() + "\0" + wxid.strip()).encode()).hexdigest()
    if cfg.get("key_store_ref") != reference:
        raise HistoryError("provider_account", "The wx-cli Keychain reference does not match its account.")
    record = keychain.read("com.r266.wechat-cli.runtime-keys.v1", reference, interactive=True)
    if record is None:
        return {}
    if record.get("schema_version") != 1 or record.get("db_root") != db_root or record.get("wxid") != wxid:
        raise HistoryError("provider_account", "The wx-cli Keychain record does not match the selected account.")
    return {"keys": record["keys"]} if record.get("keys") else {}


def selected_source(source: Path | None, *, interactive=False):
    if source is not None:
        return source, None
    profile = keychain.active(interactive=interactive)
    return Path(profile["source"]) if profile else None, profile


def saved_credentials(root: Path, profile: dict | None, *, interactive=False):
    if profile is None:
        profile = keychain.active(interactive=interactive)
    return profile["credentials"] if profile.get("source") == str(root.resolve()) else {}


def initialize(source: Path | None = None, *, app: Path | None = None, credentials: dict | None = None,
               provider: Path | None = None):
    if credentials is not None and provider is not None:
        raise HistoryError("credential_input", "Choose either a supplied credential or a wx-cli handoff.")
    source, profile = selected_source(source, interactive=True)
    root = locate(source).resolve()
    messages, metadata = required_databases(root)
    info = {"application": installation(app), "account_directory": str(root.parent), "source": str(root),
            "message_shards": len(messages), "metadata_databases": len(metadata)}
    files = messages + metadata
    headers = {file: header(file) for file in files}
    if provider is not None:
        credentials = wx_cli_credentials(provider, root)
    elif credentials is None and any(value != SQLITE_HEADER for value in headers.values()):
        credentials = saved_credentials(root, profile, interactive=True)
        default_provider = wx_cli_config()
        if not credentials and default_provider.is_file():
            credentials = wx_cli_credentials(default_provider, root)
    try:
        verified = verify_credentials(root, files, credentials or {})
    except HistoryError as exc:
        if exc.code != "key_required":
            raise
        raise HistoryError("provisioning_required",
                           "No database credential is available for this account. A provisioned wx-cli handoff, "
                           "an account passphrase, or a complete database key map is required.", details=info) from None
    if required_databases(root) != (messages, metadata) or any(header(p) != first for p, first in headers.items()):
        raise HistoryError("source_busy", "The required databases or their encryption salts changed. Retry welink init.")
    keychain.save(root, verified)
    return {**info, "access": "unlocked" if verified else "plaintext",
            "verified_databases": len(files), "storage": "macos_keychain"}
