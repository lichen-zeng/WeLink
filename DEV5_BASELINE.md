# WeLink dev5 development baseline

The `dev5` branch starts at the annotated `v0.7.4` tag from `pandorafuture/wx-cli`. The first WeLink commit adds this record directly on top of the upstream release. All 195 upstream paths retain their original contents and modes, including the lockfile, release workflows and MIT license (copyright 2026 pandorafuture). [Upstream release](https://github.com/pandorafuture/wx-cli/releases/tag/v0.7.4) · [Source commit](https://github.com/pandorafuture/wx-cli/commit/7bed9e767a55d86ac2b9142a49ca078f95623c8b)

| Provenance | Value |
|---|---|
| Upstream commit | `7bed9e767a55d86ac2b9142a49ca078f95623c8b` |
| Upstream Git tree | `e120a20014b83157ce3f3081c176160fa5db88c7` |
| Installed version at import | `wx-cli 0.7.4 (7bed9e7 2026-07-22)` |
| Published ARM64 archive SHA-256 | `4ff42daf28b8f8fe4096840886fa5b15c8cd2f82910b4fa28bfebe4994177e50` |
| Executable inside the archive and installed executable SHA-256 | `ab8c5a05a0032a789f6e91660e33f8f040b4d284fc12cb5a09a8d50c0c950df7` |

## Build and test

The validation machine was an Apple M5 Mac running macOS 27.2.1 (26B131), Apple Clang 21.0.0 and macOS SDK 27.2. The Apple Command Line Tools supply Clang and libclang. Cargo builds bundled SQLCipher and the default SILK audio dependency from the locked sources. On macOS this SQLCipher build uses CommonCrypto. FFmpeg is optional for media conversion.

Use the Apple Command Line Tools and the official Rust toolchain manager on an ARM64 Mac. The release executable contains Rust compiler revision `8bab26f4f68e0e26f0bb7960be334d5b520ea452`, which matches rustc 1.97.1. The validation used Cargo 1.97.1 and rustup 1.29.3. [Install rustup](https://rust-lang.org/tools/install/)

Run these commands from a checkout of `dev5`.

```sh
. "$HOME/.cargo/env"
rustup toolchain install 1.97.1 --profile minimal
export SOURCE_DATE_EPOCH=1784690416
cargo +1.97.1 fetch --locked --target aarch64-apple-darwin
cargo +1.97.1 build --frozen --release --target aarch64-apple-darwin -p wx-cli
TZ=UTC cargo +1.97.1 test --frozen --workspace --target aarch64-apple-darwin
./target/aarch64-apple-darwin/release/wx-cli --version
```

The epoch fixes the build date to the upstream commit date. The executable also reports the build checkout’s Git revision. The SHA-256 values above identify the distributed artifact. In a linked worktree, Cargo reused the previous revision stamp after a documentation-only commit. If the stamp is stale, run `cargo +1.97.1 clean --release --target aarch64-apple-darwin -p wx-cli` and repeat the release build.

## Verification on 2026-12-06

- The default upstream suite reported **791 passed, 0 failed and 11 ignored** (six runtime tests and five documentation examples).
- The suite also passed with temporary FFmpeg 7.1 on the test process PATH (791 passed). This exercised the optional codec paths using the checksum-verified macOS ARM64 wheel for `imageio-ffmpeg 0.6.0` and `RUST_TEST_THREADS=1`.
- Running the six opt-in runtime tests separately produced five passes and one failure. On two attempts, `watcher::tests::notify_watcher_detects_modification` received the temporary directory’s FSEvents path before the expected file path. Upstream marks this test as flaky on macOS.
- Using the release build by absolute path with `--no-server`, separate invocations listed sessions, read historical text from a private chat and a group, and retrieved context by message ID. Both messages in each sample matched the installed release on identity, content, sender, time and order. WeChat was 4.2.1 (270604). The check emitted only pass counts.

## Local files

| Path on the validation Mac | Purpose |
|---|---|
| `~/Projects/welink.git/` | Bare Git store for the dev5 worktree, with the private WeLink repository as `origin` and the public source as `upstream`. |
| `~/.codex/worktrees/dev5/welink/` | Linked checkout of `dev5`. Its ignored `target/` holds the development binary and build/test products. |
| `~/.rustup/` | Pinned Apple Silicon toolchain, rustup settings and toolchain metadata. |
| `~/.cargo/` | Tool shims, shell environment snippets and Cargo registry/download caches. Rustup was installed with `--no-modify-path`. |

The existing command is `~/.local/bin/wx-cli`. Validation used its existing account configuration for read-only queries. Temporary release downloads, test logs and the optional test codec were removed after verification.
