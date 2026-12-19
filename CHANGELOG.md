# Changelog

All notable changes to `trip-mcp` are documented here.

## [1.2.0] - 2026-12-19

### Added

- Added read-only `list_trip_attachments` tool to discover a trip's attachments
  as compact `{id,filename,file_size}` metadata with filename/ID filters and
  bounded paging.
- Added `aggregate` option to `list_bookings` (default `true`) to merge booking
  rows whose type, label, reference, notes, and attachments all match into one
  item with multiple `rows: [{id, day_id}]` entries.

### Changed

- Changed `list_bookings` items to always expose `rows: [{id, day_id}]`
  (multiple entries with default `aggregate=true`; one entry per raw booking
  with `aggregate=false`) instead of top-level `id` and `day_id`. With
  `aggregate=true`, filters apply before grouping and `total` counts grouped
  items before paging.
- Clarified tool descriptions and input hints for small models: raw booking row
  IDs (`rows[].id` / `booking_id`) apply to single-row update/delete calls,
  attachment discovery flows from `list_trip_attachments` to
  `get_trip_attachment`, `get_trip` points to the detail tools, and
  `get_trip_days` explains selector requirements, the 25-day limit, and chunk/
  offset paging without huge `limit` values or all-days `day_id` ranges, and
  `list_bookings` notes to call once per trip or once with `day_ids` rather
  than looping per day with only `trip_id`, and attachment hints advise reading
  only attachments whose content is actually needed (booking metadata already
  carries attachment IDs).

## [1.1.1] - 2026-12-19

### Added

- Added read-only `get_trip_attachment` tool to retrieve existing trip
  attachments through the existing TRIP download endpoint, extracting PDF text
  by default and returning opt-in base64 raw bytes (`include_raw=true`).
- Added pure-Rust `mailrs-attachment-extract` (1.1) for client-side PDF text
  extraction, including predefined CJK CMap support such as `90ms-RKSJ-H`
  (Shift-JIS) and Adobe-Japan1 CID mappings; it has no native build
  dependencies, while raw retrieval remains available when extraction fails.
- Added synthetic PDF fixtures and mock/live attachment tests, including a
  regression fixture for `90ms-RKSJ-H` Shift-JIS text extraction.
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
- Switched release builds from fat LTO with one codegen unit to ThinLTO with
  default parallel codegen units for faster release builds and relinks.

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
