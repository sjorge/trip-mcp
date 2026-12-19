# Context budgets and summary-quality invariants (P5-2)

TRIP MCP is retrieval-first: default responses are bounded summaries, and
detail is fetched only through targeted calls. Production backup text is never
committed; CI tests use synthetic fixtures and structural assertions.

## CI-safe budgets (`tests/context_budgets.rs`)

The test compares raw synthetic TRIP JSON fixture sizes with the MCP structured
result sizes and enforces these thresholds:

| Read | Fixture raw→MCP bytes | Ratio | CI threshold |
|---|---:|---:|---:|
| `get_trip` | 2361 → 464 | 0.197 | ≤ 0.70 |
| `get_trip_days` (1 day selector) | 2361 → 708 | 0.300 | ≤ 0.70 |
| `list_places` | 886 → 423 | 0.477 | ≤ 0.85 |
| `list_packing_lists` | 351 → 276 | 0.786 | ≤ 0.85 |
| `get_packing_list` (default store) | 351 → 222 | 0.632 | ≤ 1.00 |
| `list_checklists` | 382 → 282 | 0.738 | ≤ 0.85 |
| `get_checklist` (default store) | 382 → 236 | 0.618 | ≤ 1.00 |

Structural invariants checked in CI:

- `get_trip` top-level keys are exactly
  `id,name,notes,currency,archived,archival_review,collaborators,shared,places,days`;
  no item text, booking labels/references, place descriptions, links, GPX,
  attachments, media, packing/checklist entries, or share URLs appear.
- Days expose only `id,label,date,notes,item_count,booking_count` and counts
  match raw trip data; linked places expose only `{id,name}`.
- Summary quality: trip notes, day labels/notes, and place names are present so
  the model can summarise using `get_trip` alone.
- `get_trip_days` targeted read includes item/booking detail but omits item
  media unless requested; packing/checklist list metadata omits entries;
  default/named entry stores stay isolated; default page limits are bounded
  (`get_trip_days` 3, collection lists 20). Explicit maxima are 500/25/200 for
  lists, trip days, and `get_places`; `limit=0` returns count-only totals with
  no item payloads.
- `get_trip_attachment` extracts PDF text by default and omits raw base64
  unless `include_raw=true`, keeping multi-megabyte base64 out of default
  context.

Run:

```bash
cargo test --test context_budgets -- --nocapture
```

## Opt-in live size report (`tests/response_size_report.rs`)

With the disposable instance running and credentials exported:

```bash
set -a; . /tmp/workspace/trip-instance/instance/credentials.env; set +a
cargo test --test response_size_report -- --nocapture
```

The report prints only sizes/ratios/IDs, never trip text. Representative
backup-derived trips measured on 2026-12-19:

| Operation | Raw bytes | MCP bytes | Ratio |
|---|---:|---:|---:|
| `list_places` global | 480,864 | 19,573 | 0.041 |
| `get_trip` trip 3 (45 days) | 28,466 | 9,515 | 0.334 |
| `get_trip_days` trip 3 day 78 | 28,466 | 1,310 | 0.046 |
| `list_places(trip_id=3)` | 28,466 | 2,018 | 0.071 |
| `get_trip` trip 1 (29 days) | 307,159 | 9,199 | 0.030 |
| `get_trip_days` trip 1 day 1 | 307,159 | 619 | 0.002 |
| `list_places(trip_id=1)` | 307,159 | 19,755 | 0.064 |

Packing/checklist stores on those sampled trips were empty (raw `[]` = 2
bytes), so metadata/entry responses are small fixed-overhead objects; when
stores contain entries, targeted reads stay bounded by the selected list and
page limit (default ≤20 entries, explicit maximum 500) as asserted in CI tests.
