# Contributing

See [development](docs/development.md) for branch conventions and [Windows setup](docs/windows.md) for the current port. The full build below currently targets macOS.

## Development Setup

```bash
# Clone the repo
git clone https://github.com/lichen-zeng/welink.git
cd welink

# Build
cargo build

# Run tests
cargo test

# Format & lint
cargo fmt --check
cargo clippy -- -D warnings
```

## Submitting Changes

1. Fork the repository and create a feature branch.
2. Make your changes with clear, focused commits.
3. Ensure `cargo fmt`, `cargo clippy`, and `cargo test` all pass.
4. Open a pull request with a description of what changed and why.

## Bug Reports

Open an [issue](https://github.com/lichen-zeng/welink/issues) with:

- welink version (`welink --version`)
- OS version and CPU architecture
- WeChat version
- Steps to reproduce
- Expected vs actual behavior

## Feature Requests

Open an issue describing the use case and proposed solution. Discussion before implementation is encouraged for larger changes.

## Code Style

- Follow standard Rust conventions (`cargo fmt`).
- Keep changes minimal and focused.
- Add tests for new functionality when feasible.
