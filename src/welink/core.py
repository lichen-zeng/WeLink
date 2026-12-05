"""Interface-independent conversation and timeline queries."""

from __future__ import annotations

import heapq
import sys
from contextlib import ExitStack, contextmanager
from dataclasses import asdict
from functools import partial
from itertools import islice
from pathlib import Path

from .enrollment import saved_credentials, selected_source
from .native import NativeHistory
from .storage import (LIVE_ROOT, SQLITE_HEADER, Databases, HistoryError, account_stores, header,
                      key_config, locate, required_databases, verify_credentials)
from .transcript import TranscriptHistory


def _is_native(path):
    return path.is_dir() and (path.name == "db_storage" or (path / "message").is_dir())


def status(source: Path | None = None, key_file: Path | None = None):
    source, profile = selected_source(source)
    candidate = source.expanduser() if source is not None else LIVE_ROOT
    if candidate.name == "xwechat_files" and candidate.is_dir():
        accounts = account_stores(candidate)
        if len(accounts) > 1:
            return {"source_kind": "wechat_accounts", "accounts": [str(p.resolve()) for p in accounts]}
    path = locate(source)
    if not _is_native(path):
        reader = TranscriptHistory(path)
        return {"source_kind": "wechat_transcript", "exports": len(reader.chats)}
    files, metadata = required_databases(path)
    protected_shards = [p for p in files if header(p) != SQLITE_HEADER]
    protected = protected_shards + [p for p in metadata if header(p) != SQLITE_HEADER]
    access = "key_required" if protected else "plaintext_headers"
    if protected:
        config = key_config(key_file) if key_file is not None else saved_credentials(path, profile)
        if config:
            verify_credentials(path, protected, config)
            access = "unlocked"
    wals = [Path(str(p) + "-wal") for p in files]
    return {"source_kind": "wechat_database", "message_shards": len(files),
            "non_plaintext_shards": len(protected_shards), "shards_with_wal": sum(p.is_file() for p in wals),
            "access": access}


@contextmanager
def open_history(source: Path | None = None, key_file: Path | None = None):
    source, profile = selected_source(source)
    path = locate(source)
    with ExitStack() as stack:
        if _is_native(path):
            config = key_config(key_file) if key_file is not None else partial(saved_credentials, path, profile)
            yield NativeHistory(Databases(path, config, stack))
        else:
            yield TranscriptHistory(path)


def _check_page(limit, offset):
    if not 1 <= limit <= 200 or not 0 <= offset <= sys.maxsize - 201:
        raise HistoryError("invalid_range", "Use a limit from 1 to 200 and a nonnegative offset.")


def _page(items, limit, offset):
    page = list(islice(items, offset, offset + limit + 1))
    return page[:limit], offset + limit if len(page) > limit else None


def chats(history, keyword="", limit=50, offset=0):
    _check_page(limit, offset)
    needle = keyword.casefold()
    matched = (chat for chat in history.chats.values() if any(needle in n.casefold() for n in chat.names()))
    ordered = sorted(matched, key=lambda c: (-(c.last_session_time or 0), c.name.casefold(), c.id))
    page, following = _page(ordered, limit, offset)
    return {"items": [asdict(c) for c in page], "next_offset": following}


def resolve_chat(history, selector):
    if selector in history.chats:
        return history.chats[selector]
    matches = [c for c in history.chats.values() if selector.casefold() in [s.casefold() for s in c.names()]]
    if len(matches) == 1:
        return matches[0]
    if matches:
        raise HistoryError("ambiguous_chat", "Multiple chats have that name. Use chats search and select an exact ID.")
    raise HistoryError("chat_not_found", "No exact chat ID or name matches. Use chats search to find its ID.")


def messages(history, *, chat=None, keyword=None, since=None, until=None, recent=False, limit=50, offset=0):
    if since is not None and until is not None and since >= until:
        raise HistoryError("invalid_range", "--until must be later than --since.")
    _check_page(limit, offset)
    if keyword is not None and not keyword.strip():
        raise HistoryError("empty_keyword", "Enter a nonempty search term.")
    needle = keyword.casefold() if keyword is not None else None

    def matched(conversation):
        stream = history.stream(conversation, since, until, reverse=recent)
        return (m for m in stream if needle is None or m.matches(needle))

    if chat is not None:
        ordered = matched(resolve_chat(history, chat))
    elif needle is not None:
        # Scan one conversation at a time; keep only candidates needed for this page.
        size = offset + limit + 1
        candidates = (m for c in history.chats.values() for m in islice(matched(c), size))
        select = heapq.nlargest if recent else heapq.nsmallest
        ordered = select(size, candidates, key=lambda m: (m.position, m.chat_id))
    else:
        raise HistoryError("chat_required", "Select a conversation with --chat.")
    page, following = _page(ordered, limit, offset)
    if recent:
        page.reverse()
    return {"items": [m.public() for m in page], "next_offset": following}


def context(history, *, chat, message_id, before=5, after=5):
    if not (0 <= before <= 100 and 0 <= after <= 100):
        raise HistoryError("invalid_range", "Use 0 to 100 messages on either side of the anchor.")
    conversation = resolve_chat(history, chat)
    anchor = history.anchor(conversation, message_id)
    if anchor is None:
        raise HistoryError("message_not_found", "The message ID does not identify an event in this chat.")
    earlier = list(islice(history.stream(conversation, reverse=True, boundary=anchor.position), before))
    later = islice(history.stream(conversation, boundary=anchor.position), after)
    return {"anchor_id": anchor.id, "items": [m.public() for m in [*reversed(earlier), anchor, *later]]}
