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

from . import core, enrollment
from .storage import HistoryError, key_config, parse_credentials


def _error(code, message, details=None):
    error = {"code": code, "message": message}
    if details is not None:
        error["details"] = details
    print(json.dumps({"error": error}, ensure_ascii=False), file=sys.stderr)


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
                  epilog="Start with welink init --help to enroll an encrypted account, then use welink chats list.")
    root.add_argument("--version", action="version", version=version("welink"))
    root.add_argument("--source", type=Path, default=os.getenv("WELINK_SOURCE"),
                      help="account/db_storage, transcript ZIP/TXT, or export folder (default: WELINK_SOURCE, enrolled account, or local WeChat)")
    root.add_argument("--key-file", type=Path,
                      help="local account passphrase file (hex) or database key map (JSON); default: WELINK_KEY_FILE")
    groups = root.add_subparsers(dest="group", required=True)
    init = groups.add_parser("init", help="verify and save a native account for automatic queries",
                             description="Enroll from a local credential or a provisioned wx-cli account. "
                                         "By default, reuse the active account or check wx-cli's config. "
                                         "macOS may ask you to authorize access to Keychain.")
    init.add_argument("--source", type=Path, default=argparse.SUPPRESS, help="account directory or its db_storage")
    init.add_argument("--app", type=Path, help="WeChat application bundle if installed in a nonstandard location")
    inputs = init.add_mutually_exclusive_group()
    inputs.add_argument("--key-file", type=Path, default=argparse.SUPPRESS, help="private credential file to enroll")
    inputs.add_argument("--key-stdin", action="store_true", help="read a portable credential from a pipe")
    inputs.add_argument("--from-wx-cli", nargs="?", const=enrollment.wx_cli_config(), type=Path, metavar="CONFIG",
                        help="import the selected account from wx-cli's default or specified config")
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
    command = parser()
    args = command.parse_args(argv)
    other_input = args.group == "init" and (args.key_stdin or args.from_wx_cli is not None)
    if other_input and args.key_file:
        command.error("choose one credential input")
    if not other_input and args.key_file is None and os.getenv("WELINK_KEY_FILE"):
        args.key_file = Path(os.environ["WELINK_KEY_FILE"])
    try:
        if args.group == "init":
            credentials = key_config(args.key_file) if args.key_file is not None else None
            if args.key_stdin:
                if sys.stdin.isatty():
                    raise HistoryError("key_file", "Pipe the credential on stdin or use a private --key-file.")
                credentials = parse_credentials(sys.stdin.read())
            result = enrollment.initialize(args.source, app=args.app, credentials=credentials, provider=args.from_wx_cli)
        elif args.group == "status":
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
        _error(exc.code, str(exc), exc.details)
    except BrokenPipeError:
        return 0
    except PermissionError:
        _error("permission_denied", "Cannot read this source or create its private temporary snapshot.")
    except (OSError, sqlite3.Error, cipher.Error) as exc:
        # Keep source paths, SQL parameters and message bodies out of error reports.
        _error("source_error", f"Could not read the selected history ({type(exc).__name__}).")
    return 1
