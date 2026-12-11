# Contributing

Thanks for helping improve `mcp-proxy-rs`.

## Before opening a pull request

- Keep changes focused and explain user-visible behavior changes.
- Add or update tests for behavior being changed.
- Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and
  `cargo test`.
- Do not write operational logs to stdout in proxy mode; stdout carries the
  MCP JSON-RPC protocol.
- Document public API changes and update the README when configuration or CLI
  behavior changes.

## Pull requests

Use a descriptive title and include the motivation, implementation summary, and
test commands/results. Avoid including secrets, personal data, or unrelated
formatting changes.

## Reporting issues

Include the operating system, Rust version, command/configuration involved, and
relevant sanitized logs. Do not include credentials or sensitive tool
arguments. For security-sensitive reports, contact the maintainers privately.
