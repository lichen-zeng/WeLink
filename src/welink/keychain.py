"""Read an explicitly scoped Keychain item and atomically save the active WeLink account."""

from __future__ import annotations

import json
import os
import sys

from .storage import HistoryError

SERVICE = "io.github.lichen-zeng.welink"
ACCOUNT = "active-database-v1"


def _security():
    try:
        import Security
    except ImportError:
        raise HistoryError("keychain_unavailable", "Install WeLink with its macOS Keychain dependency.") from None
    return Security


def _check(status, sec):
    if status == 0:
        return
    if status in (sec.errSecInteractionNotAllowed, sec.errSecUserCanceled, sec.errSecAuthFailed):
        raise HistoryError("keychain_access_required", "Unlock the selected Keychain and authorize access in a local Terminal.")
    raise HistoryError("keychain_unavailable", f"macOS Keychain returned OSStatus {status}.")


def _item(service, account, *, adding=False, interactive=True):
    sec = _security()
    query = {sec.kSecClass: sec.kSecClassGenericPassword, sec.kSecAttrService: service, sec.kSecAttrAccount: account}
    filename = os.environ.get("WELINK_KEYCHAIN")
    if filename:
        status, chain = sec.SecKeychainOpen(os.fsencode(filename), None)
        _check(status, sec)
        if adding:
            query[sec.kSecUseKeychain] = chain
        else:
            query[sec.kSecMatchSearchList] = [chain]
    if not interactive:
        query[sec.kSecUseAuthenticationUI] = sec.kSecUseAuthenticationUIFail
    return query


def read(service, account, *, interactive):
    sec = _security()
    query = _item(service, account, interactive=interactive)
    query[sec.kSecReturnData] = True
    status, data = sec.SecItemCopyMatching(query, None)
    if status == sec.errSecItemNotFound:
        return None
    _check(status, sec)
    try:
        record = json.loads(bytes(data))
    except (ValueError, RecursionError):
        record = None
    if not isinstance(record, dict):
        raise HistoryError("keychain_record", "The selected Keychain item has an invalid format.")
    return record


def active(*, interactive=False):
    if sys.platform != "darwin":
        return {}
    profile = read(SERVICE, ACCOUNT, interactive=interactive)
    if profile is None:
        return {}
    if not (isinstance(profile.get("source"), str) and os.path.isabs(profile["source"])
            and isinstance(profile.get("credentials"), dict)):
        raise HistoryError("keychain_record", "The WeLink Keychain item is invalid. Enroll the account again.")
    return profile


def save(root, credentials):
    sec = _security()
    record = {"source": str(root), "credentials": credentials}
    data = json.dumps(record, separators=(",", ":")).encode()
    new = _item(SERVICE, ACCOUNT, adding=True)
    new[sec.kSecValueData] = data
    status, _ = sec.SecItemAdd(new, None)
    if status == sec.errSecDuplicateItem:
        status = sec.SecItemUpdate(_item(SERVICE, ACCOUNT), {sec.kSecValueData: data})
    _check(status, sec)
