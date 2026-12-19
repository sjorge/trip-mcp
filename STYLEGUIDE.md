# Style guide

The code lives in `crates/` and is built as one Cargo workspace.

- `cargo fmt --all --check`, `cargo clippy --workspace -- -D warnings` and
  `cargo test --workspace` must all be clean.
- `unsafe_code` is forbidden in every crate.
- Error types are `thiserror` enums. `main` logs configuration and transport
  errors to stderr and maps them to non-zero exit codes; MCP tool failures use
  the structured `ToolError` result style. `anyhow` is not used.
- No `unwrap()` or `expect()` outside tests, except in provably infallible
  spots, which carry a comment saying why.
- Crate layout and dependency direction: the workspace has one crate,
  `crates/trip-mcp`. Inside it, `config` and `cli` load and validate
  configuration; `trip` owns the pooled HTTP client, authentication, typed
  errors, shared patch/query primitives and domain API DTOs; `tools` owns
  MCP-facing inputs, compact views and the tool registry; `transport` wires the
  MCP service to stdio and Streamable HTTP; `main.rs` only wires configuration
  and transport together. Lower layers never depend on higher layers, and the
  library never depends on the binary.
- Doc comments are `///`. Inline comments are lower-case `//`. Markers are
  `NOTE:` and `XXX:`.
- User facing operational output goes to stderr through `tracing`, and startup
  errors go to stderr. MCP protocol traffic is the only output written to
  stdout. Secrets are redacted from logs, debug output and errors.
- Tests follow one layout:
  1. A test of one module's own items stays with that module. If its test
     code is short (under about 100 lines) it is an inline
     `#[cfg(test)] mod tests { .. }`; if it is longer it is the sibling file
     `<module>/tests.rs`, declared with `#[cfg(test)] mod tests;`.
  2. A test that uses only a crate's public API, or needs a fixture file, the
     fake server or the binary, is `crates/trip-mcp/tests/<topic>.rs`. Shared
     helpers go in `tests/common/mod.rs`, and fixtures in `tests/fixtures/`.
     A fixture lives in the crate that owns the behaviour, and a crate never
     reads fixtures outside its own directory (a crate that needs the same
     data keeps its own copy).
  3. Protocol tests use the in-process MCP client and a real stdio child
     process; HTTP tests use a real Streamable HTTP client. Live-instance tests
     are opt-in and skip cleanly when credentials are not configured; the
     default test suite never requires the network.
  4. Never make an item `pub` to move a test. No test reads anything outside the repository.

  Why: a test next to its code can reach private items, and a long test module
  in its own file keeps the source file readable. Files under `tests/` each
  build as a separate binary and see only the public API, so they suit
  black-box checks and are kept few.
