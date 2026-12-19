# PLAN_improvements: actionable tooling improvements

> **Status:** Ready for implementation on top of 1.1.0 (workspace/style refactor landed)
> **Scope:** `trip-mcp` only — we do **not** modify, patch, or extend the TRIP app/backend
> **Baseline:** current workspace layout (`crates/trip-mcp/...`), `STYLEGUIDE.md`, and `CHANGELOG.md` at 1.1.0
> **Last updated:** 2026-12-19

## 0. Hard constraints

- **Trip-mcp is independent of TRIP.** No backend routes, models, database schema, or behavior may be changed. Use only existing TRIP HTTP API endpoints and existing payloads.
- All filtering, paging metadata, projections, PDF parsing, and formatting are implemented client-side in `trip-mcp`.
- Do not rely on backend/version changes; if the backend lacks a feature, work around it in `trip-mcp` or explicitly mark the limitation.
- Follow `STYLEGUIDE.md` and the workspace layout under `crates/`. Build/test commands are workspace-wide:
  - `cargo fmt --all --check`
  - `cargo clippy --workspace -- -D warnings`
  - `cargo test --workspace`
  - `cargo build --release --workspace --locked`
- Do **not** amend existing commits. Add new commit(s) for this work after the 1.1.0 style/workspace release.
- Keep all fixtures synthetic/sanitised. Never commit production PDFs, backup data, credentials, or unredacted notes.
- No `unwrap()`/`expect()` outside tests per `STYLEGUIDE.md`; follow its module/test/comment/error conventions for all new code.
- Track user-visible changes in root `CHANGELOG.md` (new tools, limits, behavior, dependency changes) under the next version heading until released.

## 1. Context from real-trip tool usage

Observed friction while answering questions with the connected read-only build:

1. Booking/item attachments are exposed only as metadata (`id`, filename, size); there is no way to retrieve PDF content or extracted text.
2. Trip 2 had 428 itinerary items and the global library had 777 places. `list_trip_items` required 5 paged calls, `list_places` required 8 paged calls at the 100-item maximum.
3. Paged collections already return filtered `total`. An extra `unfiltered_total` field was considered and rejected: it duplicates information and adds ambiguity/context noise. Instead document `total` clearly and make count-only queries cheap with `limit=0`.
4. The archived-trips default was already changed to include archived trips. An audit found no other hidden-data defaults that need flipping (see Task 3).

## 2. Task 1 — PDF attachment retrieval (read-only MCP tool)

### Goal
Add a read-only tool to retrieve existing trip attachments (PDFs) through the existing TRIP download route, with optional server-side text extraction and optional raw access.

### Existing endpoint (no TRIP changes)
- `GET /api/trips/{trip_id}/attachments/{attachment_id}/download`
- Returns the stored file bytes (TRIP downloads attachments as `application/pdf`) with `Content-Disposition` filename; requires normal trip access (owner or joined member).
- Existing auth/error rules apply: `X-Api-Token` or Bearer JWT; 401 replay once; preserve 403/404.

### Proposed tool: `get_trip_attachment`
Read-only (`readOnlyHint=true`, `destructiveHint=false`), available in both full and `--read-only` modes.

Inputs:
- `trip_id: i64` — required
- `attachment_id: i64` — required
- `extract_text: bool` — default **true**: parse PDF bytes client-side and return extracted text in `text`
- `include_raw: bool` — default **false**: return raw PDF bytes as base64 in `raw_base64` (opt-in to avoid dumping multi-megabyte base64 into model context by default)

Output (structured JSON object):
```json
{
  "trip_id": 2,
  "attachment_id": 41,
  "filename": "example-reservation.pdf",
  "content_type": "application/pdf",
  "size_bytes": 41090,
  "text": "extracted text when extract_text=true",
  "raw_base64": "JVBERi0xLjQK... only when include_raw=true"
}
```
- Filename comes from `Content-Disposition` when present; otherwise `filename` may be omitted/`null`.
- Raw access is always available by setting `include_raw=true`; if straightforward with the MCP SDK, also attach an embedded PDF resource content block when raw is requested, while keeping the structured JSON metadata/text.
- If `extract_text=true` and parsing fails (corrupt/encrypted/non-PDF/unsupported), return metadata plus either:
  - if `include_raw=true`: succeed with `raw_base64` and a `text_extraction_error` field, so raw access still works; or
  - if `include_raw=false`: return a real structured tool error (`pdf_text_extraction_failed`) with guidance to retry with `include_raw=true` and `extract_text=false`.
- Validate PDF magic (`%PDF`) before extraction; do not fail raw retrieval solely because text extraction is unsupported.
- Tool description must clearly state: read-only, no TRIP changes, default text extraction, raw base64 opt-in, and potential response size when `include_raw=true`.

### Implementation outline (`crates/trip-mcp`)
- `src/trip/client.rs`: add a raw-bytes GET helper that reuses the pooled client/auth/401-replay/error path and returns bytes plus selected response headers (content type, content-disposition). No new backend call shape.
- `src/trip/api/...`: add attachment download endpoint method on `TripClient` using the existing route above.
- `src/tools/...`: new attachment tool module (e.g. `tools/attachments.rs`), registered in read-tool composition; update `tools/mod.rs`/registry.
- PDF text extraction: add one pure-Rust PDF text-extraction dependency in workspace `Cargo.toml` (evaluate `pdf-extract` vs `lopdf`; prefer no native build dependencies; check compile time and workspace lints). Record the choice in `CHANGELOG.md` and PR notes.
- Add `tests/fixtures/sample_attachment.pdf` as a small synthetic PDF with known text (handcrafted or generated; no production data).

### Tests and acceptance
- Mock HTTP tests:
  - exact request path and auth header;
  - `include_raw=true` base64 decodes to exact downloaded bytes;
  - `extract_text=true` returns known text from the synthetic PDF;
  - `extract_text=false` omits `text`;
  - 404/403 preserved as structured tool errors;
  - corrupt/non-PDF extraction failure behavior matches the contract above.
- Read-only protocol/conformance updates:
  - read-tool count/list becomes 18 (`get_trip_attachment` added);
  - refresh `tests/snapshots/read_tools.schema.json`;
  - update `README.md`, `docs/usage.md`, `docs/api-contract.md` tool lists.
- Live test on disposable instance:
  - fetch one known imported-trip attachment via MCP tool, assert `%PDF` bytes, non-empty extracted text for a real PDF, and raw base64 size round-trip;
  - include in `scripts/instance.sh live-suite` (or new env-gated `tests/live_attachments.rs`).
- Done when: PDF attachment text and raw bytes can be retrieved through MCP without modifying TRIP; read-only tests/snapshots/docs are consistent.

## 3. Task 2 — Larger explicit page maxima and discoverable totals

### 2a. Increase explicit per-call maxima
Keep defaults context-frugal; raise only explicit maxima.

- `src/tools/views.rs`:
  - `MAX_PAGE_LIMIT`: `100` → **`500`** (default stays `20`)
  - `MAX_TRIP_DAYS_LIMIT`: `10` → **`25`** (default stays `3`)
  - `MAX_GET_PLACES_IDS`: `50` → **`200`**
- Update all input descriptions/errors: “maximum 100” → “maximum 500”; get_places batch maximum 50 → 200; days max 10 → 25.
- Update tests that asserted old over-limit boundaries:
  - list limit `101` becomes valid; invalid test uses `501`;
  - get_trip_days `11` becomes valid; invalid test uses `26`;
  - get_places `51` becomes valid; invalid test uses `201`;
  - keep `limit=0` and `min > max` validation errors.
- Update docs: `README.md`, `docs/usage.md`, `docs/api-contract.md`, `docs/context-budgets.md`.
- Done when: 428 trip items can be fetched in one call with `limit=500`, 777 global places in two calls, and over-limit validation still fails before backend fetch.

### 2b. Keep the paging envelope unchanged; make `total` semantics explicit and allow count-only `limit=0`

**Decision:** do **not** add `unfiltered_total`. The existing envelope stays:
```json
{
  "items": [],
  "total": 42,
  "offset": 0,
  "limit": 20,
  "has_more": false
}
```

Semantics and ergonomics:
- `total` is the number of items matching the applied filters (within the natural collection scope, e.g. the required `trip_id`) before paging.
- Omit filters to discover the collection-wide/unfiltered total; apply filters to discover filtered totals. Document this explicitly in tool descriptions and `docs/usage.md` / `docs/api-contract.md` so models do not mistake `total` for an unfiltered count.
- Allow `limit=0` as a **count-only** query across paged list tools:
  - returns `items: []` with `total`, `offset`, `limit: 0`, and `has_more` computed normally;
  - omitted filters + `limit=0` discovers the unfiltered total without returning item payloads;
  - filters + `limit=0` discovers filtered totals without returning item payloads;
  - default limit stays 20 (3 for `get_trip_days`); maximum limits per Task 2a;
  - update `resolve_limit` to accept `0`, update input descriptions (“0 returns totals only”), and update old tests that assert `QueryError::ZeroLimit`.
- `has_more` remains based on filtered `total` and paging window.
- Tests:
  - query unit tests for `limit=0` pagination, `has_more`, serialization;
  - update tests currently asserting `limit=0` is invalid;
  - conformance/docs tests confirm envelope shape unchanged and count-only calls work with/without filters;
  - documentation updates in `README.md`, `docs/usage.md`, `docs/api-contract.md`, `docs/context-budgets.md`.
- Done when: count-only calls (`limit=0`) reveal filtered and unfiltered totals cheaply, with no extra envelope fields and no ambiguity in `total`.

## 4. Task 3 — Default-exclusion audit (item 6)

Audit read tools for defaults that hide data and cause retry loops:
- `list_trips`: archived included by default now — fixed previously.
- `list_places`: no default hidden scope/exclusions.
- `get_trip_days`: requires explicit selector by design; media omitted unless `include_media=true` (intentional size guard).
- `get_places`: GPX omitted unless `include_gpx=true` (intentional size guard).
- `list_packing_lists`/`list_checklists`: metadata only by design; default list included.
- `list_pending_invitations`: inclusive by default.
- `list_bookings`/`list_trip_items`: no default status/type exclusions.
- Conclusion: no additional default flip required; document intentional media exclusions in tool descriptions/usage docs.

## 5. Out of scope / no action

- Items 3–5 from the real-trip feedback (per-night hotel bookings, repeated place reuse, no 18+ toggle/love-hotel planning, stale day-trip notes) are data-entry/TRIP-app behavior or model-side notes. `trip-mcp` does not change them and must not add special handling.
- No TRIP backend changes, no new admin/settings features, no attachment upload/download editing, no persistence/cache layer.

## 6. Delivery checklist

- [x] Workspace/style refactor landed in 1.1.0 (`crates/trip-mcp` layout, `STYLEGUIDE.md`, `CHANGELOG.md`); implement on top with new commit(s) (no amends).
- [ ] Task 1 implementation + synthetic PDF fixture + mock/live tests, following `STYLEGUIDE.md` (test layout/fixtures, no non-test `unwrap()`/`expect()`, lower-case inline comments).
- [ ] Task 2a limits + Task 2b `limit=0` count-only queries and clear `total` docs (no envelope change) + all tool/test/doc updates.
- [ ] Task 3 audit notes reflected in docs if needed.
- [ ] Refresh read-tool schema snapshot (`UPDATE_SNAPSHOT=1 cargo test --workspace --locked --test retrieval_conformance`).
- [ ] Run `cargo fmt --all --check`, `cargo clippy --workspace --locked -- -D warnings`, `cargo test --workspace --locked`, release build (`cargo build --release --locked`), and clean-instance `scripts/instance.sh live-suite`.
- [ ] Scan tracked files for secrets/production PDFs; update README/usage and add user-visible changes to root `CHANGELOG.md`.

## 7. Open decisions / watch items

- PDF crate choice and behavior on real-world PDFs (compressed/encrypted/scanned); keep raw retrieval and structured extraction-error fallback reliable.
- Whether to include an MCP embedded PDF resource block in addition to `raw_base64`; structured base64 is required baseline.
- `include_raw` default false vs true: default false protects context; raw is always available explicitly. Revisit if host clients prefer blob resources.
- Verify max limit changes do not trigger unintended context bloat; defaults stay 20/3, only explicit request increases.
- Confirm `limit=0` count-only behavior is consistently applied to all paged tools (list tools, trip days, packing/checklist entries, invitations) and that `has_more` semantics are documented.
- Workspace test/snapshot paths follow the 1.1.0 layout (`crates/trip-mcp/tests/...`); keep fixtures inside `crates/trip-mcp/tests/fixtures/` and update the snapshot via the workspace test command.
