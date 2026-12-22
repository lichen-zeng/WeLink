"""Run the local dev build without printing messages, identifiers, paths or secrets."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys


def main():
    root = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--full", action="store_true", help="also scan all known message shards")
    args = parser.parse_args()
    binary = root / "target" / "release" / ("welink.exe" if os.name == "nt" else "welink")
    if not binary.is_file():
        sys.exit("Build the local CLI first with cargo build --release --locked")
    if any((d / "config.json").exists() for d in (root, binary.parent)):
        sys.exit("Unexpected local config.json. Check the configuration before testing.")
    env = os.environ.copy()
    env.pop("WELINK_DAEMON_MODE", None)
    env.pop("WELINK_BACKEND", None)

    def run(command, backend="direct", extra=()):
        result = subprocess.run(
            [binary, "--backend", backend, command, "--json", *extra],
            cwd=root, env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=90,
        )
        if result.returncode:
            sys.exit(f"{command} ({backend}) failed, exit {result.returncode}")
        return json.loads(result.stdout)

    report = run("capabilities")
    print(json.dumps(report, ensure_ascii=False), flush=True)
    checks = [("sessions", "sessions", "auto", []), ("timeline", "messages", "direct", [])]
    if args.full:
        checks.append(("timeline", "messages", "auto", ["--full"]))
    for command, field, backend, flags in checks:
        data = run(command, backend, ["-n", "1", "--with-meta", *flags])
        meta = data["meta"]
        actual = meta["execution_backend"]
        print(json.dumps({
            "command": command, "full": bool(flags), "backend": actual,
            "rows": len(data[field]), "shards_scanned": meta.get("shards_scanned"),
            "partial": meta.get("partial"), "partial_reason": meta.get("partial_reason"),
            "elapsed_ms": meta.get("elapsed_ms"),
        }), flush=True)
        if backend == "direct" and actual != "direct":
            sys.exit("Forced direct backend was not used")
        if not data[field]:
            sys.exit("No rows available to verify this query")
    if not report["capabilities"]["direct_query_verified"]:
        sys.exit("Direct database check incomplete")


if __name__ == "__main__":
    try:
        main()
    except (OSError, subprocess.TimeoutExpired, ValueError, KeyError, TypeError) as error:
        sys.exit(f"Test failed: {type(error).__name__}")
