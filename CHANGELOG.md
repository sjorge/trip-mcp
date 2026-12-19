# Changelog

All notable changes to `trip-mcp` are documented here.

## [1.1.0] - 2026-12-19

### Added

- Added `STYLEGUIDE.md`, adapted from the `akiba-rs` style guide for this repository.

### Changed

- Applied the style guide across the codebase:
  - Moved the crate into the `crates/trip-mcp` Cargo workspace layout.
  - Added workspace lints (`unsafe_code = "forbid"`, Clippy `all = deny` and `pedantic = warn`) and matching `rustfmt.toml` and `rust-toolchain.toml`.
  - Removed `unwrap()`/`expect()` from non-test code and replaced `unreachable!` branches with explicit handling.
  - Normalized doc and inline comment conventions.
  - Moved long inline unit test modules to sibling `<module>/tests.rs` files and fixtures to `crates/trip-mcp/tests/fixtures/`.
  - Updated CI and documentation commands to the workspace style-guide commands.

## [1.0.0] - 2026-12-19

### Added

- Initial release of `trip-mcp`: a standalone Rust MCP server exposing the TRIP travel API over stdio and Streamable HTTP.
- 17 retrieval tools with compact projections, filtering, deterministic sorting, and bounded paging.
- 36 write tools for trips, days, itinerary items, bookings, places, categories, packing lists, checklists, sharing, and collaboration.
- Read-only capability gating with `--read-only` / `TRIP_MCP_READ_ONLY`.
- CLI and environment configuration with secret redaction, API-token and login authentication, and structured tool errors.
- JSON Schema snapshot, retrieval/write conformance tests, context-budget checks, opt-in live instance suite, and per-platform release build CI.
