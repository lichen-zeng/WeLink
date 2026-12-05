# WeLink

Query locally persisted WeChat conversations from the shell. WeLink reads a Mac WeChat 4.x database snapshot using an existing key, a readable SQLite snapshot, or a WeChat TXT/ZIP transcript. Each query returns JSON. The Python query functions can also be called directly.

**0.1.0.dev2 for macOS ARM64.** On WeChat 4.2.1 build 270604, WeLink found and snapshotted all six encrypted message shards while the client was running. No usable owner-saved key or readable history was found on the test Mac. Retrieval of that account's conversations remains the release gate. [Compatibility and verification](docs/compatibility.md)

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

**Encrypted databases.** Set `WELINK_KEY_FILE` to the path of a private file you already control, outside the checkout. Restrict its permissions to your account. WeLink accepts these saved formats.

| File contents | Meaning |
| --- | --- |
| A line of 64 hexadecimal characters, or JSON `{"passphrase_hex":"<64 hex>"}` | The same 32-byte account database passphrase, encoded as hex. The one-line form is used by GreenBubbles. |
| `{"db_keys":{"message/message_0.db":"<64 hex>"}}` | Derived keys indexed by path relative to `db_storage`. |
| `{"keys":{"<32 lowercase hex>":"<64 hex>"}}` | An r266 wx-cli schema-2 configuration containing derived keys indexed by database salt. A configuration containing only a Keychain reference has no portable keys. |

For derived keys, every encrypted numbered message shard and the encrypted contact and session databases need a matching entry. A new shard can require another entry. Run `welink status` after selecting the file. It reports `unlocked` after opening every required encrypted database. A missing or incorrect key produces a JSON error on stderr.

**Readable databases or transcripts.** Point `--source` at a directory containing `message/message_N.db`, or at an existing WeChat TXT/ZIP chat export. A folder containing one export per conversation also works. Each export is a separate timeline, named from its filename or the enclosing folder for `聊天记录.txt`. Transcript timestamps use the Mac's local timezone. Exported sender names and message IDs have different precision from native records. [Source formats](docs/compatibility.md)

```sh
welink --source "/path/to/db_storage" chats list
welink --source "/path/to/课程群.zip" messages recent --chat "课程群"
```

## Query a conversation from a shell agent

Start with `welink status`. If it reports `key_required`, use an owner-provided key file or set `WELINK_SOURCE` to a readable history source. Keep these settings available to the shell that starts the agent. Use a small page of `chats search` to resolve the conversation, then pass the exact returned ID to message commands.

```sh
welink chats list --limit 20
welink chats search "课程"
welink messages get --chat "课程群" --since 2026-12-01 --until 2026-12-05
welink messages recent --chat "课程群" --limit 50
welink messages search --chat "课程群" --keyword "期末作业"
welink messages search --keyword "期末作业" --limit 10
welink messages context --chat "课程群" --id "<id from a result>" --before 3 --after 5
```

For “When is the assignment due?”, search within the group, read context around the hit, and check for later corrections. Use the sender and time from the returned messages when answering. When reading an export, describe the result as applying to the selected messages.

- **Order and paging.** Each message page runs oldest to newest. `recent` selects the latest page first. Pass `next_offset` back as `--offset` with the same query to continue. A null value marks the last page. Pages default to 50 items and allow up to 200. Each invocation takes a new snapshot, so a changing source can shift offsets.
- **Time and search.** `--since` includes its boundary. `--until` excludes it. Dates mean local midnight, and ISO timestamps may specify a UTC offset. Results include Unix seconds and an ISO UTC time. Search is a literal, case-insensitive substring match on decoded text, URLs, filenames and quoted text. All-chat searches scan the available history.
- **Context and identity.** Message IDs identify the source chat, shard and local row, or the entry in a specific transcript. Pass the returned ID unchanged to `context`. Large WeChat server IDs are strings to retain their full precision. Unknown events stay in the timeline. Missing sender or content fields are null.
- **JSON and errors.** A page contains `items` and `next_offset`. Context returns `anchor_id` and `items`. Failures write a JSON `error` with a machine-readable `code` and a `message` to stderr. Success exits with 0, source or query errors with 1, and argument errors with 2. A locked database reports `key_required`.

## Storage and tests

WeLink opens private temporary copies of native databases, including the WAL or rollback journal. It checks for concurrent changes during copying and retries a busy source. SQLite handles committed transactions on each copy. Normal exit removes the temporary data. Queries use local files and make no network requests.

```sh
python -m unittest discover -s tests -v
```

The reusable entry points are `welink.core.open_history`, `chats`, `messages` and `context`. Both upstream MIT notices ship in the wheel. [Upstream review](docs/compatibility.md) · [Message reader notice](src/welink/licenses/wx-cli-MIT.txt) · [Salt-indexed key map notice](src/welink/licenses/r266-wx-cli-MIT.txt)
