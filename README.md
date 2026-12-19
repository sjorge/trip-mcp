# trip-mcp

A small Rust MCP server that exposes the TRIP travel API over MCP without
modifying TRIP itself. It is retrieval-first and context-frugal: default calls
return compact summaries, and detailed data is fetched only through targeted
tools with explicit selectors, filters, and bounded paging.

## Highlights

- **Two transports:** local `stdio` and MCP Streamable HTTP at `/mcp`
  (configurable), with sessions and streaming responses.
- **Complete tool surface:** 19 read-only tools and 36 write tools grouped by
  domain (trips, days, items, bookings, places, categories, packing,
  checklists, sharing, and collaboration).
- **Safe mode:** `--read-only` / `TRIP_MCP_READ_ONLY=true` registers only the
  19 read tools. Write tools disappear from `tools/list` and cannot be called.
  Provider lookups (`search_places`, `resolve_places`) remain available.
- **Progressive disclosure:** `get_trip` returns notes, currency, archival
  fields, collaborators, linked place references, and day summaries with
  counts. It never returns itinerary items, booking details, place
  descriptions, packing/checklist entries, media, or share URLs.
- **Consistent collections:** every collection returns
  `{ "items": [...], "total": n, "offset": n, "limit": n, "has_more": bool }`
  with deterministic sorting and filtering before paging. `total` is the count
  matching applied filters before paging; omit filters for the collection-wide
  total and use `limit=0` for count-only queries with no items. `list_bookings`
  items use a uniform `rows: [{id, day_id}]` array and merge repeated multi-day
  bookings by default (`aggregate=true`; set `aggregate=false` for raw rows).
- **Attachment retrieval:** `list_trip_attachments` discovers a trip's
  attachments with compact metadata, and `get_trip_attachment` downloads one,
  extracts PDF text by default, and returns raw base64 only when explicitly
  requested.
- **Explicit errors:** tool failures return `isError: true` with structured
  `{ "error": { "code": "...", "message": "..." } }` JSON.
- **Secret hygiene:** secrets use redacted wrappers in debug/log output, never
  go to stdout, and are never echoed by validation errors.

## Build

```bash
cargo build --release --locked
# binary: target/release/trip-mcp
```

Requires a Rust toolchain supported by the pinned `Cargo.lock` dependencies.

## Authentication

Configure exactly one TRIP authentication method:

- **API token (recommended, required for TOTP-enabled accounts):**
  `--api-token` / `--api-token-file` or `TRIP_API_TOKEN`.
- **Username/password login:** `--username` and `--password` /
  `--password-file`, or `TRIP_USERNAME` and `TRIP_PASSWORD`.

If both an API token and login credentials are configured, the API token wins
and a warning is logged. If neither is configured, startup fails with an
actionable error. Interactive TOTP is not implemented: password login receiving
`pending_code` returns a clear error recommending an API token.

Precedence is always **CLI flag > environment variable > default**.

## Configuration

| Setting | CLI | Environment | Default |
|---|---|---|---|
| TRIP base URL | `--api-url` | `TRIP_API_URL` | required |
| TRIP API token | `--api-token`, `--api-token-file` | `TRIP_API_TOKEN` | none |
| TRIP login | `--username`, `--password`, `--password-file` | `TRIP_USERNAME`, `TRIP_PASSWORD` | none |
| Safe mode | `--read-only` | `TRIP_MCP_READ_ONLY` | writes enabled |
| HTTP bind | `--bind` | `TRIP_MCP_BIND` | `127.0.0.1:3001` (`http`) |
| HTTP path | `--http-path` | `TRIP_MCP_HTTP_PATH` | `/mcp` |
| MCP HTTP bearer token | `--mcp-token` | `TRIP_MCP_TOKEN` | none |
| Allow unauthenticated non-loopback HTTP | `--allow-unauthenticated-http` | `TRIP_MCP_ALLOW_UNAUTHENTICATED_HTTP` | false |
| Log filter | `--log-level` | `RUST_LOG` | `trip_mcp=info,warn` |

Secret files have trailing newlines stripped.

## Running

### stdio

```bash
trip-mcp stdio \
  --api-url http://127.0.0.1:8080 \
  --api-token-file /run/secrets/trip-token
```

Protocol traffic is the only output on stdout; logs go to stderr.

### Streamable HTTP

```bash
TRIP_API_URL=http://127.0.0.1:8080 \
TRIP_API_TOKEN=... \
trip-mcp http --bind 127.0.0.1:3001 --http-path /mcp --mcp-token local-mcp-secret
```

- Serves MCP Streamable HTTP at the configured path (default `/mcp`) using
  sessions and SSE streaming responses.
- Binding is loopback by default. Binding a non-loopback address requires an
  MCP bearer token or the explicit `--allow-unauthenticated-http`
  acknowledgement for reverse-proxy deployments.
- When an MCP token is configured, requests must send
  `Authorization: Bearer <token>`; missing/wrong tokens receive `401`.
- Legacy HTTP+SSE is not implemented; OAuth discovery/dynamic registration is
  out of scope.

## Read-only mode

```bash
trip-mcp stdio --read-only ...
# or: TRIP_MCP_READ_ONLY=true trip-mcp http ...
```

In read-only mode only the 19 read tools are registered. Write tools are absent
from `tools/list`, and direct calls fail as unknown tools. `search_places` and
`resolve_places` remain available.

## Tool overview

**Read tools (19):** `list_trips`, `get_trip`, `get_trip_days`,
`list_bookings`, `list_trip_items`, `list_trip_attachments`,
`get_trip_attachment`, `get_trip_balance`, `get_trip_share`,
`list_pending_invitations`, `list_places`, `get_places`, `search_places`,
`resolve_places`, `list_categories`, `list_packing_lists`, `get_packing_list`,
`list_checklists`, `get_checklist`.

**Write tools (36):**

- Trips/days/items/bookings: `create_trip`, `update_trip`, `set_trip_places`,
  `delete_trip`, `create_day`, `update_day`, `delete_day`, `create_item`,
  `update_item`, `delete_item`, `create_booking`, `update_booking`,
  `delete_booking`.
- Places/categories: `create_place`, `update_place`, `delete_place`,
  `create_category`, `update_category`, `delete_category`.
- Packing/checklists: `create_packing_list`, `rename_packing_list`,
  `delete_packing_list`, `add_packing_entry`, `update_packing_entry`,
  `delete_packing_entry`, `create_checklist`, `rename_checklist`,
  `delete_checklist`, `add_checklist_entry`, `update_checklist_entry`,
  `delete_checklist_entry`.
- Social: `share_trip`, `unshare_trip`, `invite_member`, `accept_invitation`,
  `decline_invitation`.

Write tools use explicit patch semantics (omitted = unchanged; `null` clears
only where supported), accept link URL strings or `{url,title}` objects and
preserve resolved titled links, and return the affected resource's compact view
(or `{id, deleted: true}` for deletes). Delete/revoke tools carry MCP
`destructiveHint` annotations and rely on host approval; there are no
model-supplied confirmation flags.

See [docs/usage.md](docs/usage.md) for the detailed CLI, transport, tool, and
error reference.

## Release binaries

`trip-mcp` is distributed as a standalone Rust binary per platform (no
container or runtime service needed):

```bash
cargo build --release --locked
# Linux/macOS: target/release/trip-mcp
# Windows:     target\release\trip-mcp.exe
```

The release profile uses ThinLTO, symbol stripping, and default parallel
codegen units. Build
and smoke-test the release binary locally with
`cargo build --release --locked && target/release/trip-mcp --help`.
Automatic GitHub Actions CI is disabled; the workflow is manual-dispatch only.

## Development and testing

```bash
cargo fmt --all --check
cargo clippy --workspace -- -D warnings
cargo test --workspace
cargo build --release --locked
```

The code follows [STYLEGUIDE.md](STYLEGUIDE.md).

- Source layout: workspace with the `trip-mcp` crate in `crates/trip-mcp`.
- Local disposable TRIP test instance and live suite:
  [docs/testing.md](docs/testing.md). One command from a clean disposable
  instance: `scripts/instance.sh live-suite`.
- Context budget measurements and threshold rationale:
  [docs/context-budgets.md](docs/context-budgets.md).
- API contract notes and synthetic fixtures: [docs/api-contract.md](docs/api-contract.md).

Live tests are opt-in and skip cleanly when no test instance credentials are
configured. Never commit the production backup, database, assets, attachments,
credentials, or unredacted personal notes.

## Security notes

- CLI options and environment variables are resolved with CLI precedence;
  secrets are redacted and never logged.
- HTTP binds to loopback by default; expose non-loopback only with an MCP
  bearer token or explicit acknowledgement behind a trusted reverse proxy.
- Destructive tools rely on MCP client host approval prompts via annotations.
- Share URLs are revealed only by `get_trip_share` (read) and `share_trip`
  (write); `get_trip` reports only the boolean `shared` flag.
