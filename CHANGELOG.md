# Changelog

All notable changes to `trip-mcp` are documented here.

## [Unreleased]

### Added

- Added read-only `get_trip_attachment` tool to retrieve existing trip
  attachments through the existing TRIP download endpoint, extracting PDF text
  by default and returning opt-in base64 raw bytes (`include_raw=true`).
- Added pure-Rust `pdf-extract` (0.12) for client-side PDF text extraction; it
  was chosen over lower-level `lopdf` because it provides text extraction with
  no native build dependencies, while raw retrieval remains available when
  extraction fails.
- Added synthetic PDF fixtures and mock/live attachment tests, including a
  regression fixture for PDFs that trigger parser panics on unsupported
  encodings.
- Caught PDF parser panics and converted them to structured extraction errors
  or raw fallback responses; release builds keep unwinding enabled so parser
  panics can be contained.
- Disabled automatic GitHub Actions CI triggers because this repository does
  not run hosted CI; the workflow is now manual-dispatch only.

### Changed

- Raised explicit per-call maxima while keeping defaults unchanged: list page
  limit 100 -> 500, `get_trip_days` page limit 10 -> 25, `get_places` batch
  limit 50 -> 200.
- Allowed `limit=0` as a count-only query across paged tools, returning
  `items: []` with `total`, `offset`, `limit: 0`, and normal `has_more`.
- Clarified `total` in tool descriptions and docs as the filtered count before
  paging; omit filters to discover collection-wide totals. Paging envelope shape
  is unchanged.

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
