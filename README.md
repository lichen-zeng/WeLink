# WeLink

Query locally persisted WeChat conversations from the shell. Enroll a Mac WeChat 4.x account once, then use `welink` from any directory to read its history as JSON. WeLink also reads SQLite snapshots and WeChat TXT/ZIP transcripts.

**0.1.0.dev3 for macOS ARM64.** Enrollment and automatic queries have been verified with encrypted synthetic accounts and disposable macOS Keychains. Earlier work located six encrypted shards on WeChat 4.2.1 build 270604. Retrieving a real historical message remains the release gate. [Compatibility and verification](docs/compatibility.md)

## Install

Use Python 3.10 or newer. Python 3.14 was used on the target Mac.

```sh
python3.14 -m venv .venv
source .venv/bin/activate
python -m pip install .
welink --help
```

## Enroll an encrypted account

Run `welink init` in a local Terminal. It identifies the application version and the account's database directory. With multiple accounts, use `welink status` before enrollment to list their directories. Pass the one you want to `welink init --source "/path/to/db_storage"`. Use `--app "/path/to/WeChat.app"` for a nonstandard installation.

- **Existing wx-cli handoff.** On first enrollment, WeLink checks wx-cli's account configuration (normally `~/.config/wxcli/config.json`). It can import the portable key map or request the single Keychain item referenced by that configuration. macOS may ask you to approve the read. To refresh from wx-cli or select a specific config, use `welink init --from-wx-cli` or `welink init --from-wx-cli "/path/to/config.json"`. WeLink checks the account identity before requesting the item. [Upstream handoff implementation](https://github.com/r266-tech/wx-cli/blob/62b7e73627df3b9f02c5d3ba8ea7dca63708f233/internal/config/config.go)
- **Supplied credential.** Use `welink init --key-file "/path/to/private/keys.json"`. A local provider can send the same format through a pipe to `welink init --key-stdin`. Keep key values out of command arguments and shell history.
- **Fresh WeChat installation.** If there is no account credential or provisioned handoff, initialization returns `provisioning_required`. The missing component is an issuer of the existing WeChat database passphrase or matching per-database keys. The upstream Keychain handoff transfers credentials that already exist. No documented stock-client interface for issuing those credentials to WeLink was identified. [Upstream first-run report](https://github.com/r266-tech/wx-cli/pull/16)

WeLink opens a private copy of every numbered message shard and each existing contact and session database before saving the selection. On success it stores the selected directory and verified credential material together in one macOS Keychain item. Re-enrolling replaces the active account. A failed verification leaves the last working enrollment usable. The macOS Keychain grants access to the Python executable running WeLink. Set `WELINK_KEYCHAIN` only if you want to use a specific existing macOS keychain file for both initialization and later commands.

```sh
welink status
welink chats list --limit 5
```

Subsequent queries use the active account with the Keychain unlocked. A new message shard can require a refreshed per-database key map. Repeat enrollment with the updated input if WeLink reports a missing shard key.

## Select a history source

**Local WeChat account.** An explicit `--source` or `WELINK_SOURCE` takes precedence over the enrolled account. To list available account directories after enrollment, pass the parent `xwechat_files` folder to `welink --source DIR status`.

**Encrypted databases.** For a one-off query, pass a private `--key-file` or set `WELINK_KEY_FILE`. Keep the file outside the checkout and restrict its permissions to your account. WeLink accepts these portable formats.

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

Start with `welink status`. An enrolled encrypted account reports `unlocked`. Resolve the conversation with `chats search`, then pass the exact returned ID to message commands. If status reports `key_required`, the owner can run `welink init` in a local Terminal.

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

The reusable entry points include `welink.enrollment.initialize` and `welink.core.open_history`. The MIT-licensed PyObjC Security bindings call Apple's Keychain APIs. WeLink includes the MIT notices for its upstream reader fixture, salt-indexed key map and account handoff. [PyObjC](https://github.com/ronaldoussoren/pyobjc) · [Upstream review](docs/compatibility.md) · [Message reader notice](src/welink/licenses/wx-cli-MIT.txt) · [wx-cli notice](src/welink/licenses/r266-wx-cli-MIT.txt)
