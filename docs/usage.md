# trip-mcp usage reference

## CLI

```text
trip-mcp stdio [options]
trip-mcp http --bind 127.0.0.1:3001 [options]
trip-mcp --help
```

### Options and environment

| Flag | Environment | Default | Notes |
|---|---|---|---|
| `--api-url URL` | `TRIP_API_URL` | required | Absolute `http(s)` base URL; reverse-proxy subpaths are preserved. Query/fragment/embedded credentials are rejected. |
| `--api-token TOKEN` | `TRIP_API_TOKEN` | none | TRIP API token sent as `X-Api-Token`. |
| `--api-token-file PATH` | — | none | Reads token, strips trailing newline. Conflicts with `--api-token`. |
| `--username USER` | `TRIP_USERNAME` | none | Password login username. |
| `--password PASS` | `TRIP_PASSWORD` | none | Password login password. Conflicts with `--password-file`. |
| `--password-file PATH` | — | none | Reads password, strips trailing newline. |
| `--read-only` | `TRIP_MCP_READ_ONLY` | false | Boolean env accepts true/false, 1/0, yes/no, on/off. |
| `--bind ADDR` | `TRIP_MCP_BIND` | `127.0.0.1:3001` | `http` only. |
| `--http-path PATH` | `TRIP_MCP_HTTP_PATH` | `/mcp` | Must start with `/`, no query/fragment/whitespace. |
| `--mcp-token TOKEN` | `TRIP_MCP_TOKEN` | none | Optional HTTP bearer token. |
| `--allow-unauthenticated-http` | `TRIP_MCP_ALLOW_UNAUTHENTICATED_HTTP` | false | Explicit acknowledgement for non-loopback bind without a bearer token. |
| `--log-level FILTER` | `RUST_LOG` | `trip_mcp=info,warn` | Tracing filter; logs always go to stderr. |

**Precedence:** CLI flag > environment variable > default. If both an API token
and login credentials are configured, the API token is used and a redacted
warning is logged. If neither is configured, startup fails with an actionable
error.

### Examples

```bash
# API token from environment
export TRIP_API_URL=http://127.0.0.1:8080
export TRIP_API_TOKEN='...'
trip-mcp stdio

# Login with password file, read-only mode
trip-mcp stdio --api-url https://trip.example/trip \
  --username owner --password-file /run/secrets/trip-password --read-only

# HTTP loopback with MCP bearer token
trip-mcp http --api-url http://127.0.0.1:8080 --api-token-file token.txt \
  --bind 127.0.0.1:3001 --http-path /mcp --mcp-token my-mcp-secret

# HTTP behind a reverse proxy (non-loopback requires token or explicit flag)
trip-mcp http --bind 0.0.0.0:3001 --mcp-token my-mcp-secret
```

TOTP-enabled TRIP accounts must use an API token. Password login that receives
`pending_code` returns a `totp_required` error recommending an API token.

## Transports

### stdio

- Protocol JSON-RPC traffic is written only to stdout.
- Logs are written to stderr; stdout stays protocol-clean.
- If stdin closes before initialization, the process exits cleanly.
- Example MCP client configs: `examples/stdio-config.json` and
  `examples/read-only-config.json`.

### Streamable HTTP

- Endpoint: `http://<bind><http_path>` (default `http://127.0.0.1:3001/mcp`).
- Sessions and SSE streaming responses are enabled via the MCP SDK's
  Streamable HTTP service.
- Host validation accepts loopback hosts plus the configured bind host.
- Optional bearer auth: when `--mcp-token`/`TRIP_MCP_TOKEN` is set, every
  request must carry `Authorization: Bearer <token>`; otherwise the server
  returns `401 Unauthorized` with `WWW-Authenticate: Bearer`.
- Raw initialize request example (clients normally manage sessions for you):

```bash
curl -i http://127.0.0.1:3001/mcp \
  -H 'Authorization: Bearer my-mcp-secret' \
  -H 'Content-Type: application/json' \
  -H 'Accept: application/json, text/event-stream' \
  -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"curl","version":"1.0"}}}'
```

The response includes an `mcp-session-id` header and a streaming SSE body.
Subsequent requests reuse that session header.

Non-loopback binds are rejected unless an MCP bearer token is configured or
`--allow-unauthenticated-http` is passed explicitly. Prefer a token even behind
a reverse proxy.

## Read tools

| Tool | Key inputs | Returns |
|---|---|---|
| `list_trips` | `name_contains`, `include_archived` (default true; set false to exclude archived), `currency`, `ids`, `id_min/max`, paging | Page of compact trip summaries (`id,name,currency,archived,day_count,collaborator_count`). |
| `get_trip` | `trip_id` | Trip notes, currency, archival fields, collaborators, `shared`, linked places `{id,name}`, day summaries with `date,notes,item_count,booking_count`. No detail/share URL. |
| `get_trip_days` | `trip_id` + at least one of `day_ids`, `name_contains`, `date_from/to`, `day_id_min/max`; `include_media` default false; paging 3/25 | Matching days with full item/booking detail; item places are `{id,name}` references; media is omitted unless explicitly requested. |
| `list_bookings` | `trip_id`; `day_ids`, `types`, `text_contains`, `ids`, range, paging; `aggregate` default true | Cross-day booking summaries with compact attachment metadata and `rows: [{id,day_id}]` (`aggregate=true` by default merges rows matching all booking fields except `id`/`day_id`; set `aggregate=false` for raw per-day rows). |
| `list_trip_items` | `trip_id`; `day_ids`, `text_contains`, `statuses`, `place_id`, `paid_by`, `ids`, range, paging | Cross-day item summaries with day reference and compact place ref. |
| `list_trip_attachments` | `trip_id`; `filename_contains`, `ids`, paging | Page of compact trip attachment metadata (`id,filename,file_size`). |
| `get_trip_attachment` | `trip_id`, `attachment_id`; `extract_text` default true; `include_raw` default false | Attachment metadata plus extracted PDF `text` and/or opt-in base64 `raw_base64`. Read-only; extraction failure returns `pdf_text_extraction_failed` unless `include_raw=true`, which includes `raw_base64` and `text_extraction_error`. |
| `get_trip_balance` | `trip_id` | `{available:true, entries:[{user,balance,paid}]}` or `{available:false, reason:"not available for this trip", entries:[]}`. |
| `get_trip_share` | `trip_id` | `{shared,url,is_full_access}`; the only default read that reveals a share URL. |
| `list_pending_invitations` | paging | Compact pending invitations for the current user. |
| `list_places` | optional `trip_id`; `name_contains`, `category_ids`, `favorite`, `visited`, `ids`, range, paging | Compact place summaries; with `trip_id` only places linked to that trip. |
| `get_places` | `place_ids` (max 200), `include_gpx` default false | `{places:[...]}` full details for requested IDs; raw GPX omitted unless requested. |
| `search_places` | `query` | `{saved:false, results:[...]}` provider search; nothing saved. |
| `resolve_places` | `queries` | `{saved:false, results:[...]}` provider best-match lookup; nothing saved. |
| `list_categories` | `name_contains`, `ids`, range, paging | Compact `{id,name,color}` categories. |
| `list_packing_lists` | `trip_id` | Page of metadata for built-in default (`id:null,is_default:true`) and named lists without entries. |
| `get_packing_list` | `trip_id`, optional `list_id`, `text_contains`, `only_unpacked`, paging | Entries of one list: omitted `list_id` = default store, supplied = named store. |
| `list_checklists` | `trip_id` | Page of metadata for default and named checklists without entries. |
| `get_checklist` | `trip_id`, optional `list_id`, `text_contains`, `only_unchecked`, paging | Entries of one checklist; default/named isolation. |

Collection envelope: `{items,total,offset,limit,has_more}`. `total` is the
number of items matching the applied filters (within the natural collection
scope, such as the required `trip_id`) before paging; `has_more` is computed
from that filtered total and the paging window. Omit optional filters to
discover the collection-wide total, and apply filters to discover filtered
totals. `limit=0` is a count-only query: it returns `items: []` with `total`,
`offset`, `limit: 0`, and `has_more` computed normally, without item payloads.

Default list limit 20, max 500; `get_trip_days` default 3, max 25; `get_places`
max 200 IDs. Filters are case-insensitive substring/exact matches as
appropriate; multi-value filters are OR within a field and AND across fields.
Invalid ranges (`min > max`) and out-of-range limits are validation errors,
never silent truncation. Media on trip days and GPX on places are intentionally
omitted unless the explicit opt-in flag is set.

`list_bookings` always returns each booking item with a `rows: [{id,day_id}]`
array so non-aggregated and aggregated responses share one shape. With
`aggregate=true` (the default), filters apply to raw booking rows before
grouping, rows with matching `type`, `label`, `reference`, `notes`, and
attachment metadata are merged, and `total` counts the resulting groups (use
`aggregate=false` for raw per-day rows and `limit=0` for the raw booking-row
count). Rows are sorted by `(day_id, id)`. Each `rows[].id` is a separate raw
`booking_id`; `update_booking` and `delete_booking` operate on one raw row at a
time, so update/delete each `rows[].id` when all occurrences of an aggregated
booking must change.

`list_trip_attachments` discovers attachment IDs and metadata from the trip
detail payload without scanning bookings or items. `get_trip_attachment` then
uses the existing TRIP attachment download route and does not modify TRIP. Text
extraction is client-side, defaults to on, and validates the `%PDF` header
before parsing. It supports standard Latin PDFs plus predefined CJK CMaps such
as `90ms-RKSJ-H` (Shift-JIS/CP932) and Adobe-Japan1 CID mappings.
`include_raw=true` returns base64 and can produce a large response, so it is
opt-in.

## Write tools

All write tools are separate and hidden in read-only mode. Updates use explicit
patch semantics: omitted fields are unchanged; explicit `null` clears only where
supported; unsupported/contradictory clears are rejected before calling TRIP
with code `invalid_update`. Links accept URL strings or `{url,title}` objects
and outputs preserve resolved titled objects. Delete/revoke tools have
`destructiveHint: true` and rely on host approval; no confirmation boolean is
used as a security control.

| Domain | Tools |
|---|---|
| Trips | `create_trip`, `update_trip`, `set_trip_places`, `delete_trip` |
| Days | `create_day`, `update_day`, `delete_day` |
| Items | `create_item` (`target_day_id` not here; see update), `update_item` (patch + day move via `target_day_id`), `delete_item` |
| Bookings | `create_booking`, `update_booking` (trip/day required context, patch + day move), `delete_booking` |
| Places | `create_place`, `update_place` (titled links, image URL passthrough, patch clears), `delete_place` |
| Categories | `create_category`, `update_category`, `delete_category` (destructive cascade warning: deletes all places in the category) |
| Packing | `create_packing_list`, `rename_packing_list`, `delete_packing_list`, `add_packing_entry`, `update_packing_entry`, `delete_packing_entry` |
| Checklists | `create_checklist`, `rename_checklist`, `delete_checklist`, `add_checklist_entry`, `update_checklist_entry`, `delete_checklist_entry` |
| Social | `share_trip`, `unshare_trip`, `invite_member`, `accept_invitation`, `decline_invitation` |

Packing/checklist entry tools use the same family for both stores: omit
`list_id` to target the built-in default list, or supply a named `list_id`.
Packing categories are `clothes|toiletries|tech|documents|other`; `qt` is the
quantity field. Checklist `notify_dt` accepts ISO datetimes and returns UTC
values.

## Error format

Tool-level failures are MCP tool results with `isError: true` and structured
content:

```json
{ "error": { "code": "not_found", "message": "TRIP API error (404): Not found" } }
```

Common codes: `invalid_input`, `invalid_update`, `not_found`, `forbidden`,
`bad_request`, `unauthorized`, `conflict`, `validation_error`,
`pdf_text_extraction_failed`, `timeout`, `network_error`,
`authentication_failed`, `totp_required`, `trip_api_error`, `internal_error`.
Protocol-level errors (such as calling an unregistered tool)
use standard MCP JSON-RPC `INVALID_PARAMS` and `"tool not found"`.

## Release binary

`trip-mcp` is a single standalone Rust binary per platform; no Docker image or
separate runtime is required. Build with `cargo build --release --locked` and
copy `target/release/trip-mcp` (or `trip-mcp.exe` on Windows) onto the target
machine. See `examples/http.env.example` for the HTTP environment variables.

## Client configuration examples

See `examples/stdio-config.json` and `examples/read-only-config.json` for
generic MCP stdio configurations. Substitute your own TRIP URL/token via
environment variables or secret files; never commit real credentials.
