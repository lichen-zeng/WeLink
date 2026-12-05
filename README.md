# WeLink

Query locally persisted WeChat conversations from the shell. WeLink reads a Mac WeChat 4.x database snapshot using an existing key, a readable SQLite snapshot, or a WeChat TXT/ZIP transcript. Each query returns JSON. The Python query functions can also be called directly.

**Development build for macOS ARM64.** On WeChat 4.2.1 build 270604, discovery and read-only snapshots of the running app's six encrypted message shards were verified. Retrieving messages from this installation still requires an authorized key or readable history source. The release tag is pending. [Compatibility and verification](docs/compatibility.md)

## Install

Use Python 3.10 or newer. Python 3.14 was used on the target Mac.

```sh
python3.14 -m venv .venv
source .venv/bin/activate
python -m pip install .
welink --help
welink status
```

## Select a history source

**Local WeChat account.** With one account, WeLink discovers its `db_storage` folder automatically. For multiple accounts, `welink status` lists their paths. Select one with the global `--source` option or the `WELINK_SOURCE` environment variable.

**Encrypted databases.** Set `WELINK_KEY_FILE` to the path of a private JSON file you already control, outside the checkout. Restrict its permissions to your account. WeLink accepts either of these formats. The angle-bracket values below are placeholders.

```json
{"passphrase_hex":"<64 hex characters encoding the 32-byte account passphrase>"}
```

```json
{"db_keys":{"message/message_0.db":"<64 hex characters encoding this database's raw key>"}}
```

For per-file keys, supply entries for each numbered message shard and for `contact/contact.db` and `session/session.db` when present. Use the relative path from `db_storage`. The account passphrase field takes binary database credentials encoded as hex. The reader uses SQLCipher's v4 profile and takes key material through its in-process API.

**Readable databases or transcripts.** Point `--source` at a directory containing `message/message_N.db`, or at an existing WeChat TXT/ZIP chat export. A folder containing one export per conversation also works. Each export is a separate timeline, named from its filename or the enclosing folder for `聊天记录.txt`. Transcript timestamps use the Mac's local timezone. Exported sender names and message IDs have different precision from native records. [Source formats](docs/compatibility.md)

```sh
welink --source "/path/to/db_storage" chats list
welink --source "/path/to/课程群.zip" messages recent --chat "课程群"
```

## Query a conversation

```sh
welink chats list --limit 20
welink chats search "课程"
welink messages get --chat "课程群" --since 2026-12-01 --until 2026-12-05
welink messages recent --chat "课程群" --limit 50
welink messages search --chat "课程群" --keyword "期末作业"
welink messages search --keyword "期末作业" --limit 10
welink messages context --chat "课程群" --id "<id from a result>" --before 3 --after 5
```

For an agent answering “When is the assignment due?”, find the conversation, search for the assignment, then read context around the hit. A later reply may change the answer. If two chats share a name, pass the exact chat ID returned by `chats search`.

- **Order and paging.** Each message page runs oldest to newest. `recent` selects the latest page first. Pass `next_offset` back as `--offset` with the same query to continue. A null value marks the last page. Pages default to 50 items and allow up to 200. Each invocation takes a new snapshot, so a changing source can shift offsets.
- **Time and search.** `--since` includes its boundary. `--until` excludes it. Dates mean local midnight, and ISO timestamps may specify a UTC offset. Results include Unix seconds and an ISO UTC time. Search is a literal, case-insensitive substring match on decoded text, URLs, filenames and quoted text. All-chat searches scan the available history.
- **Context and identity.** Message IDs identify the source chat, shard and local row, or the entry in a specific transcript. Pass the returned ID unchanged to `context`. Large WeChat server IDs are strings to retain their full precision. Unknown events stay in the timeline. Missing sender or content fields are null.
- **JSON and errors.** A page contains `items` and `next_offset`. Context returns `anchor_id` and `items`. Failures write a JSON `error` with a machine-readable `code` and a `message` to stderr. Success exits with 0, source or query errors with 1, and argument errors with 2. A locked database reports `key_required`.

## Storage and tests

WeLink opens private temporary copies of native databases, including the WAL or rollback journal. It checks for concurrent changes during copying and retries a busy source. SQLite handles committed transactions on each copy. Normal exit removes the temporary data. Queries use local files and make no network requests.

```sh
python -m unittest discover -s tests -v
```

The reusable entry points are `welink.core.open_history`, `chats`, `messages` and `context`. Public parser attribution and the upstream MIT license are included in the installed package. [Upstream review](docs/compatibility.md) · [License notice](src/welink/licenses/wx-cli-MIT.txt)
