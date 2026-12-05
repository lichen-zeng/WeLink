"""The welink command-line entry point."""

from __future__ import annotations

import argparse
import json
import math
import os
import sqlite3
import sys
from datetime import datetime
from importlib.metadata import version
from pathlib import Path

from sqlcipher3 import dbapi2 as cipher

from . import core
from .storage import HistoryError


def _error(code, message):
    print(json.dumps({"error": {"code": code, "message": message}}, ensure_ascii=False), file=sys.stderr)


class Parser(argparse.ArgumentParser):
    def error(self, message):
        _error("usage", message)
        self.exit(2)


def _time(value):
    try:
        parsed = datetime.fromisoformat(value[:-1] + "+00:00" if value.endswith("Z") else value)
        return math.ceil(parsed.timestamp())
    except (ValueError, OSError, OverflowError):
        raise argparse.ArgumentTypeError("use an ISO date or timestamp, optionally with a UTC offset") from None


def _pagination(parser):
    parser.add_argument("--limit", type=int, default=50, help="maximum items per page, 1–200 (default 50)")
    parser.add_argument("--offset", type=int, default=0, help="skip this many matching items (default 0)")


def parser():
    root = Parser(prog="welink", description="Read local WeChat history. Every successful query returns JSON.",
                  epilog="Try: welink status, then welink chats list. Use welink messages --help for timeline queries.")
    root.add_argument("--version", action="version", version=version("welink"))
    root.add_argument("--source", type=Path, default=os.getenv("WELINK_SOURCE"),
                      help="account/db_storage, transcript ZIP/TXT, or export folder (default: WELINK_SOURCE or local WeChat)")
    root.add_argument("--key-file", type=Path, default=os.getenv("WELINK_KEY_FILE"),
                      help="local account passphrase file (hex) or database key map (JSON); default: WELINK_KEY_FILE")
    groups = root.add_subparsers(dest="group", required=True)
    groups.add_parser("status", help="inspect source files and verify any supplied key against all encrypted chat databases")
    chat_cmds = groups.add_parser("chats", help="list conversations or find their exact IDs").add_subparsers(dest="command", required=True)
    _pagination(chat_cmds.add_parser("list", help="list available conversations"))
    find = chat_cmds.add_parser("search", help="find IDs, nicknames, aliases or remarks by substring")
    find.add_argument("keyword")
    _pagination(find)
    msg_cmds = groups.add_parser("messages", help="read, search or locate messages in timeline order").add_subparsers(dest="command", required=True)
    for name, help_text in (("get", "read oldest matches first"), ("recent", "read the latest page in chronological order"),
                            ("search", "search decoded content for a literal, case-insensitive keyword")):
        sub = msg_cmds.add_parser(name, help=help_text)
        sub.add_argument("--chat", required=name != "search", help="exact ID or name; omit for an all-chat keyword search")
        if name == "search":
            sub.add_argument("--keyword", required=True, help="literal keyword, including Chinese or emoji")
        sub.add_argument("--since", type=_time, help="inclusive ISO date/time; local timezone unless offset supplied")
        sub.add_argument("--until", type=_time, help="exclusive ISO date/time; local timezone unless offset supplied")
        _pagination(sub)
    around = msg_cmds.add_parser("context", help="return messages before and after an exact result ID")
    around.add_argument("--chat", required=True, help="exact ID or name")
    around.add_argument("--id", required=True, help="message ID from a previous result")
    for name in ("before", "after"):
        around.add_argument("--" + name, type=int, default=5, help=f"number of messages {name} the anchor (0–100)")
    return root


def main(argv=None):
    args = parser().parse_args(argv)
    try:
        if args.group == "status":
            result = core.status(args.source, args.key_file)
        else:
            with core.open_history(args.source, args.key_file) as history:
                if args.group == "chats":
                    result = core.chats(history, getattr(args, "keyword", ""), args.limit, args.offset)
                elif args.command == "context":
                    result = core.context(history, chat=args.chat, message_id=args.id, before=args.before, after=args.after)
                else:
                    result = core.messages(history, chat=args.chat, since=args.since, until=args.until,
                                           keyword=getattr(args, "keyword", None), recent=args.command == "recent",
                                           limit=args.limit, offset=args.offset)
        print(json.dumps(result, ensure_ascii=False))
        return 0
    except HistoryError as exc:
        _error(exc.code, str(exc))
    except BrokenPipeError:
        return 0
    except PermissionError:
        _error("permission_denied", "Cannot read this source or create its private temporary snapshot.")
    except (OSError, sqlite3.Error, cipher.Error) as exc:
        # Keep source paths, SQL parameters and message bodies out of error reports.
        _error("source_error", f"Could not read the selected history ({type(exc).__name__}).")
    return 1
