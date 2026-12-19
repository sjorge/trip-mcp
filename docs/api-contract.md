# TRIP 1.50.1 HTTP API contract notes (used endpoints)

Pinned upstream: `856b1edfe81a735fce4b544c2e16a6518cebf164` (TRIP 1.50.1) plus
`test/patches/0001-pr329-titled-links.patch`. This file is the reference for
`src/trip/api/*` DTOs and endpoint methods. MCP-facing filtering, sorting,
paging, and projections happen in `trip-mcp`; the backend has no general
filtering/pagination API.

## 1. Common conventions

- **Base URL**: preserve reverse-proxy subpaths when joining paths (e.g.
  `https://host/trip` + `/api/trips`). Percent-encode path segments.
- **Auth headers**:
  - API token: `X-Api-Token: <plaintext token>` (Argon2 hash checked against users
    with a token; admin routes deliberately reject API tokens).
  - JWT: `Authorization: Bearer <access_token>` (HS256, `sub`, `exp`).
- **Error envelopes**:
  - `HTTPException`: `{"detail": "<string>"}` (e.g. 400 `"Bad request"`,
    401 `"Invalid credentials"`/`"Invalid Token"`/`"Not authenticated"`,
    403 `"Forbidden"`, 404 `"Not found"`, 409 `"The resource already exists"`).
  - Validation failure (422): `{"detail":[{"type":"string_type","loc":["body","links",0],"msg":"Input should be a valid string","input":...}]}`.
    Some items also include `ctx`. Client must parse both string and list
    `detail` shapes.
- **Unknown response fields**: ignore (serde default). Send exact typed bodies.
- **Datetime fields**: backend SQLite datetimes are naive UTC. Checklist
  `notify_dt` accepts ISO datetime strings; `UTCNAIVE` converts aware datetimes
  to naive UTC and returns them without a `Z`/offset. Member/invitation
  datetimes are serialized naively too.
- **Links**: `links` accepts URL strings or `{url, title}` objects (patched
  PR #329). Responses preserve resolved `{url, title}` objects when a title is
  known, otherwise plain URL strings. Title fetching happens server-side only
  when the user's `fetch_link_titles` setting is enabled; cached/supplied titles
  are preserved and duplicate URLs are not refetched.
- **Images/attachments**: image fields are URLs (`/api/assets/<filename>` or
  `/favicon.png` for categories without image); attachments are metadata objects
  `{id, filename, file_size, stored_filename, uploaded_by}`. Do not upload files
  in MCP v1. Existing attachments can be downloaded read-only from
  `GET /api/trips/{trip_id}/attachments/{attachment_id}/download` (bytes plus
  `Content-Type`/`Content-Disposition`); PDF text parsing and optional base64
  encoding happen client-side in `trip-mcp`.
- **Archived trips**: mutations on archived trips generally return 400
  `"Bad request"`; trip update only permits `archived=false` (unarchive) while
  archived. Read endpoints still work.
- **Permissions**: trip access requires owner or joined member (`joined_at` not
  null). Non-accessible trip returns 404. Place/category ownership returns
  404 if missing, 403 if another user owns it. Trip deletion is owner-only.

## 2. Read tool -> backend route map

| MCP tool | Backend route(s) | Source data / notes |
|---|---|---|
| `list_trips` | `GET /api/trips` | Returns `list[TripReadBase]`: `id,name,archived,currency,notes,archival_review,image,image_id,days(int),collaborators[]`. Backend has no ordering/filtering; client sorts `(archived,name,id)`, filters `name_contains` CI, `include_archived` default true (`false` excludes archived trips), `currency`, IDs/ranges, pages. Do not expose backend `notes/archival_review` in compact view. |
| `get_trip` | `GET /api/trips/{trip_id}` | Returns `TripRead` with full nested days/items/bookings, places full `PlaceRead`, collaborators, `shared` bool, attachments. Also trips belonging to joined member are readable. Project: trip notes/currency/archival/collaborators/shared, places `{id,name}`, days `{id,label,date,notes,item_count,booking_count}` only. Share token/URL is never in this response. `days` order from backend relation is `dt asc nulls last, label`; MCP deterministic day order is `(date,id)` per §4.2. |
| `get_trip_days` | `GET /api/trips/{trip_id}` | Fetch full trip, project matching days with items/bookings; item `place` nested `PlaceRead` must be reduced to `{id,name}`. Requires selector (`day_ids`, `name_contains`, `date_from`/`date_to`, `day_id_min`/`day_id_max`); default limit 3 max 25. Item order backend relationship `TripItem.time` (nulls ordering SQLite) — re-sort deterministically by day/item id/time as domain decides; bookings sort `(day_id,id)`. |
| `list_bookings` | `GET /api/trips/{trip_id}` | No cross-trip bookings endpoint. Extract from `trip.days[].bookings[]`, include compact attachment metadata and always present `rows: [{id,day_id}]`. Filters: `day_ids`, `types`, text on label/reference/notes, IDs/ranges, page; filters apply before grouping. With `aggregate=true` (default), merge rows where type, label, reference, notes, and attachment metadata all match (ignoring row id and day id); set `aggregate=false` for raw per-day rows. Rows sort `(day_id,id)` and `total` counts returned items after grouping before paging. |
| `list_trip_items` | `GET /api/trips/{trip_id}` | Extract from `trip.days[].items[]`. Filters: `day_ids`, text (text/comment), `statuses`, `place_id` (item.place.id), `paid_by`, IDs/ranges, page. Sort `(day_id,id)` or backend time nuance documented below. Never return nested place object; return `{id,name}` ref if needed. |
| `list_trip_attachments` | `GET /api/trips/{trip_id}` | Project top-level `trip.attachments[]` (trip-level attachment records shared with booking/item links) as compact `{id,filename,file_size}` metadata. Filters: `filename_contains` (CI), `ids`; sort `(filename,id)`; page. Do not expose `stored_filename` or `uploaded_by`. |
| `get_trip_attachment` | `GET /api/trips/{trip_id}/attachments/{attachment_id}/download` | Returns stored attachment bytes (`application/pdf`) and `Content-Disposition` filename; normal trip owner/member access and 401/403/404 rules apply. Client validates `%PDF` before text extraction, returns extracted `text` by default, and returns opt-in base64 `raw_base64` when `include_raw=true`. On extraction failure, returns structured `pdf_text_extraction_failed` unless raw was requested, in which case raw bytes plus `text_extraction_error` are returned. No TRIP changes. |
| `get_trip_balance` | `GET /api/trips/{trip_id}/balance` | 404 if trip missing OR fewer than 2 members (owner + joined members); represent as not-available, not empty success. Success: `{ "<username>": {"balance": number, "paid": number} }`; only items with non-null truthy price and non-null paid_by counted; paid_by map includes all members. |
| `get_trip_share` | `GET /api/trips/{trip_id}/share` | 404 if not shared; success `{"url":"/s/t/<token>","is_full_access":bool|null}`. Only place share URL is revealed. |
| `list_pending_invitations` | `GET /api/trips/invitations` | Returns `TripInvitationRead` = TripReadBase fields + `invited_by`, `invited_at`; has no pagination server-side. Client projects compact invitation and pages. |
| `list_places` | `GET /api/places` (+ `GET /api/trips/{trip_id}` for scope) | `GET /api/places` returns all owned places for current user; list serialization uses `exclude_gpx=True`, so `gpx` is `"1"` if present else null. With `trip_id`, fetch trip and use linked `place.id` set then filter global list (no N+1 details). Filters: `name_contains` (name/place), category IDs, favorite, visited, IDs/ranges, page. Sort `(name,id)`. |
| `get_places` | `GET /api/places/{place_id}` per id | Detail returns full `PlaceRead` with full `gpx` (`exclude_gpx=False`), category object, image URL, links, trip_count. Batch cap 200. `include_gpx=false` default must strip gpx. Missing/foreign place -> 404/403. |
| `search_places` | `GET /api/completions/search?q=<query>` | Nonblank query required (server also 400 `"Query required"`). Returns `list[ProviderPlaceResult]`; nothing saved. User map provider from settings (`osm` default, `photon`, or `google`; google without key -> 400 `"Google Maps API key not configured"`). Provider failures may bubble 400/5xx; surface actionable error. |
| `resolve_places` | `POST /api/completions/bulk` body `list[str]` (queries) | Returns `list[ProviderPlaceResult]` best-effort, skipping failed entries; nothing saved. Processes up to 4 concurrently. `google.com/maps` strings require configured Google key (`"Google Maps links provided but missing API key"`). |
| `list_categories` | `GET /api/categories` | Owned categories only. `CategoryRead`: `id,name,color,image,image_id`; color defaults `#000000`, image defaults `/favicon.png`. Sort `(name,id)`. |
| `list_packing_lists` | `GET /api/trips/{trip_id}/packing` and `GET /api/trips/{trip_id}/packing-lists` | Default store is `/packing` (built-in, no named-list row). Named lists `/packing-lists` return `[{id,name,items:[...]}]`; metadata view must omit `items` content, may include count. Sort named lists `(name,id)`. |
| `get_packing_list` | omitted `list_id`: `GET /api/trips/{trip_id}/packing`; supplied: `GET /api/trips/{trip_id}/packing-lists` then select matching id | There is no single named-list GET route. Entry shape `{id,text,qt,category,packed}`. Empty default/named store is a valid empty list. Filters: text_contains, only_unpacked, paging. |
| `list_checklists` | `GET /api/trips/{trip_id}/checklist` and `GET /api/trips/{trip_id}/checklists` | Default store `/checklist` has no named row; named `/checklists` returns `[{id,name,items:[...]}]`. Metadata omits entry content. Sort named lists `(name,id)`. |
| `get_checklist` | omitted `list_id`: `GET /api/trips/{trip_id}/checklist`; supplied: `GET /api/trips/{trip_id}/checklists` then select matching id | Entry shape `{id,text,checked,notify_dt}`. No single named-list GET route. Filters: text_contains, only_unchecked, paging. |

### Collection / ordering nuances

- Client paging envelope is `{items,total,offset,limit,has_more}` with no extra
  total fields. `total` is the filtered count before paging; omit filters for
  collection-wide totals. `limit=0` is a count-only query returning empty
  `items` with `total`, `offset`, `limit: 0`, and normal `has_more`. List
  default limit is 20, explicit maximum 500; `get_trip_days` default 3, maximum
  25.
- Backend list endpoints (`/api/trips`, `/api/places`, `/api/categories`, packing
  and checklist entry lists) have no explicit `ORDER BY`; do not rely on backend
  order. Client sorts deterministically:
  - trips `(archived, name, id)`
  - days `(date, id)` (null dates need defined placement, e.g. last, documented in code)
  - places/categories/named lists `(name, id)`
  - bookings `(day_id, id)`
  - items `(day_id, id)` for cross-day listing
- Backend `Trip.days` relationship orders `dt asc nulls_last, label`; `TripItem`
  relationship in a day orders by `time`; `Trip.places` orders by `name`.
  Domain projections still re-sort per contract above.
- `get_trip`/`get_trip_days` fan out from one `GET /api/trips/{trip_id}` call so
  current state is refetched each request (no server-side business cache).

## 3. Write tool -> backend route map and quirks

### Trips

| Tool / operation | Route | Body / behavior / quirks |
|---|---|---|
| `create_trip` | `POST /api/trips` | `TripCreate`: required `name`; optional `archived`, `currency` (default settings currency), `notes`, `archival_review`, `image` (base64 data or URL only), `place_ids` (default `[]`). **Quirk:** route only stores `name`, `currency`, `user` (and image); ignores `archived`, `notes`, `archival_review`, `place_ids`. To set those, follow with `PUT /api/trips/{id}`. Returns `TripReadBase`. |
| `update_trip` | `PUT /api/trips/{trip_id}` | `TripUpdate`: all optional fields + `image`, `place_ids`. Omitted keys untouched via `exclude_unset`. Explicit `place_ids` replaces linked places (fetch each, must be owned/accessible; 404/403). Replacing places is rejected 400 if any itinerary item still references a place removed from trip. Archived trip: only accepted if `archived` is explicitly `false`; other update on archived -> 400. Setting `notes`/`archival_review` null clears. Returns full `TripRead`. |
| `delete_trip` | `DELETE /api/trips/{trip_id}` | Owner only; archived -> 400; cascades days/items/bookings/links/lists; returns `{}`. |
| `replace linked places` | via `update_trip(place_ids=...)` | Explicit `[]` clears links but fails 400 if items reference places (clear item places first). |
| share/unshare/invite/accept/decline | see Social below | |

### Days

| Tool / operation | Route | Body / behavior / quirks |
|---|---|---|
| `create_day` | `POST /api/trips/{trip_id}/days` | `TripDayBase`: required `label`; optional `dt` (date `YYYY-MM-DD`), `notes`. **Quirk:** create route ignores `notes` (only label+dt stored). Archived trip -> 400. Returns `TripDayRead` with items/bookings `[]`. |
| `update_day` | `PUT /api/trips/{trip_id}/days/{day_id}` | Body is `TripDayBase`, so **`label` is required on every update** (hidden full-object requirement). Omitted `dt`/`notes` remain unchanged (`exclude_unset`); explicit `notes: null` clears. Day must belong to trip else 400. Returns `TripDayRead`. |
| `delete_day` | `DELETE /api/trips/{trip_id}/days/{day_id}` | Archived -> 400; wrong trip/day -> 400; cascades items/bookings; returns `{}`. |

### Itinerary items

| Tool / operation | Route | Body / behavior / quirks |
|---|---|---|
| `create_item` | `POST /api/trips/{trip_id}/days/{day_id}/items` | `TripItemCreate`: required `text`; optional `time` (`HH` or `HH:MM`, `HH` padded to `HH:00`), `comment`, `lat`, `lng`, `price`, `status` (`pending|booked|constraint|optional`), `gpx`, `links`, `place` (int place id), `paid_by`, `attachment_ids` (`[]`), `images` (`[{id?,data?}]`), `cover_index`. **Quirk:** `place` must be linked to the trip else 400. `paid_by` must be trip owner or joined member else 400; empty string is ignored (not set). `attachment_ids` must belong to trip. Archived -> 400. Returns `TripItemRead` with nested `place` object (full PlaceRead) when set. |
| `update_item` | `PUT /api/trips/{trip_id}/days/{day_id}/items/{item_id}` | `TripItemUpdate`: omitted keys untouched. **Quirks:** explicit `text` null/empty -> 400 (cannot clear text); `place: null` clears place, non-null must be linked to trip; `paid_by: ""` or `null` clears paid_by (empty-string paid_by quirk), truthy must be owner/member (upstream validation bug checks `item.paid_by` in some branch, still send only valid members); `day_id: null` -> 400, non-null valid day in same trip moves item; `links` resolved/patched; omitted `attachment_ids` keeps attachments, explicit `[]` clears; omitted `images` keeps gallery, explicit `[]` clears gallery; `cover_index` popped (not stored directly). Archived -> 400. Returns `TripItemRead`. |
| `move item` | same update route with `day_id` | Target day must belong to same trip. URL uses original `day_id` and `item_id`; response `day_id` reflects new day. |
| `delete_item` | `DELETE /api/trips/{trip_id}/days/{day_id}/items/{item_id}` | Archived -> 400; item must belong to day/trip; deletes item images and returns `{}`. |

### Bookings

| Tool / operation | Route | Body / behavior / quirks |
|---|---|---|
| `create_booking` | `POST /api/trips/{trip_id}/days/{day_id}/bookings` | `TripBookingCreate`: `type` (`flight|car|hotel|activity|train|boat|generic`, default `generic`), required `label`, optional `reference`, `notes`, `attachment_ids` (`[]`). Day must belong to trip; archived -> 400. Returns `TripBookingRead` incl `day_id` and attachments. |
| `update_booking` | `PUT /api/bookings/{booking_id}` | **No trip id in route.** `TripBookingUpdate` inherits `TripBookingBase`, so **`label` is required in every update body**; omitted keys untouched via `exclude_unset`. `day_id` optional non-null target day in same trip (null -> 400); `attachment_ids` omitted keeps attachments, explicit `[]` clears. Archived -> 400; missing booking -> 404. Returns `TripBookingRead`. |
| `delete_booking` | `DELETE /api/bookings/{booking_id}` | **No trip id in route.** Archived -> 400; missing -> 404; returns JSON `null` (no body object). |

### Places and categories

| Tool / operation | Route | Body / behavior / quirks |
|---|---|---|
| `create_place` | `POST /api/places` | `PlaceCreate`: required `name`, `lat`, `lng`, `place`, `category_id`; optional `allowdog`, `description`, `price`, `duration`, `favorite`, `visited`, `gpx`, `restroom`, `links`, `image` (URL or base64 only; no upload). Returns `PlaceRead` with `exclude_gpx=True` (so `gpx` becomes `"1"` if set). |
| `update_place` | `PUT /api/places/{place_id}` | `PlaceUpdate` all optional; `exclude_unset`; `links` resolved (patched to accept dict/objects); `image: null` clears image; `category_id` DB non-null so clearing likely fails 500 (reject invalid clear in tool). Returns `PlaceRead`. |
| `delete_place` | `DELETE /api/places/{place_id}` | Returns `{}`; deleting missing/foreign -> 404/403; referenced trip links/item places handled by FK (items ON DELETE SET NULL, links cascade). |
| `replace links` | via `update_place(links=[...])` | Accepts URL strings or `{url, title}`; response preserves resolved titled objects. |
| `list_categories` / `create_category` | `GET/POST /api/categories` | Create body `CategoryCreate`: required `name`; optional `color`, `image` (URL/base64). Returns `CategoryRead` with default `color="#000000"`, `image="/favicon.png"` if no image. |
| `update_category` | `PUT /api/categories/{category_id}` | `CategoryUpdate`: optional `name`, `color`, `image`; omitted untouched; `image: null` clears; returns `CategoryRead`. |
| `delete_category` | `DELETE /api/categories/{category_id}` | **Destructive cascade:** Category relationship has `cascade_delete=True` (and route removes place images for all places in category), so deleting a category deletes all its places too. Document warning in tool description + destructive annotation. Returns `{}`. |

### Packing lists and checklists (default vs named)

Enums: packing `category` is required on create and one of
`clothes|toiletries|tech|documents|other`. `qt` is the quantity field name.

| Operation | Default store (`list_id` omitted) | Named store (`list_id` supplied) |
|---|---|---|
| read metadata | `GET /api/trips/{trip_id}/packing` (entries; built-in metadata synthesized by MCP) | `GET /api/trips/{trip_id}/packing-lists` (metadata only; endpoint includes `items`, strip them) |
| read entries | `GET /api/trips/{trip_id}/packing` | `GET /api/trips/{trip_id}/packing-lists` then pick list by `id` (no GET single list/entries route) |
| create list | n/a | `POST /api/trips/{trip_id}/packing-lists` body `{name}` (nonblank required) |
| rename list | n/a | `PUT /api/trips/{trip_id}/packing-lists/{list_id}` body `{name}` required nonblank |
| delete list | n/a | `DELETE /api/trips/{trip_id}/packing-lists/{list_id}` cascades entries |
| create entry | `POST /api/trips/{trip_id}/packing` body `{text, category, qt?, packed?}` | `POST /api/trips/{trip_id}/packing-lists/{list_id}/items` same body |
| update entry | `PUT /api/trips/{trip_id}/packing/{p_id}` | `PUT /api/trips/{trip_id}/packing-lists/{list_id}/items/{item_id}` |
| delete entry | `DELETE /api/trips/{trip_id}/packing/{p_id}` | `DELETE /api/trips/{trip_id}/packing-lists/{list_id}/items/{item_id}` |

Packing body quirks:
- Create: `text` required nonblank; `category` required enum; `qt` nullable int; `packed` bool default false.
- Update: omitted untouched; **explicit `text: null` or `category: null` -> 422** ("must not be null"); blank `text` -> 422; `qt`/`packed` may be null/cleared. Delete/create/update on archived trip -> 400; missing entry/list -> 404.
- Entries shape: `{id, text, qt, category, packed}`. Named list shape: `{id, name, items:[...]}` (nullable name in base but create/update require nonblank).

| Operation | Default checklist | Named checklist |
|---|---|---|
| read metadata | `GET /api/trips/{trip_id}/checklist` | `GET /api/trips/{trip_id}/checklists` (strip `items`) |
| read entries | `GET /api/trips/{trip_id}/checklist` | `GET /api/trips/{trip_id}/checklists` then pick `id` |
| create list | n/a | `POST /api/trips/{trip_id}/checklists` body `{name}` |
| rename list | n/a | `PUT /api/trips/{trip_id}/checklists/{list_id}` body `{name}` required |
| delete list | n/a | `DELETE /api/trips/{trip_id}/checklists/{list_id}` |
| create entry | `POST /api/trips/{trip_id}/checklist` body `{text, checked?, notify_dt?}` | `POST /api/trips/{trip_id}/checklists/{list_id}/items` |
| update entry | `PUT /api/trips/{trip_id}/checklist/{id}` | `PUT /api/trips/{trip_id}/checklists/{list_id}/items/{item_id}` |
| delete entry | `DELETE /api/trips/{trip_id}/checklist/{id}` | `DELETE /api/trips/{trip_id}/checklists/{list_id}/items/{item_id}` |

Checklist body quirks:
- Create: `text` required nonblank; `checked` default false; `notify_dt` optional ISO datetime (naive UTC stored/returned).
- Update: omitted untouched; **explicit `text: null` -> 422**, blank -> 422; `checked`/`notify_dt` can be null/cleared (checked false, notify_dt null). Archived trip -> 400; missing -> 404.
- Entries shape `{id, text, checked, notify_dt}`.

### Social: share, members, invitations

| Tool / operation | Route | Body / behavior / quirks |
|---|---|---|
| `get_trip_share` | `GET /api/trips/{trip_id}/share` | 404 `"Not found"` when not shared. Success `{url, is_full_access}` where `url` is relative `/s/t/<token>`. Never included in `get_trip`; only this tool reveals it. |
| `share_trip` | `POST /api/trips/{trip_id}/share` | Body `{"is_full_access": bool|null}` (key required, value nullable). Already shared -> 409. Token generated; full-access token suffix `ful`. Returns `{url, is_full_access}`. Archived? share create route does not check archived explicitly (`_get_verified_trip` only). |
| `unshare_trip` | `DELETE /api/trips/{trip_id}/share` | 404 when not shared; deletes share; returns `{}`. |
| `list members` | `GET /api/trips/{trip_id}/members` | Returns list with owner first (user=owner, invited_by/invited_at/joined_at null), then TripMember rows `{user, invited_by, invited_at, joined_at}`. Pending invites have `joined_at: null`. |
| `invite_member` | `POST /api/trips/{trip_id}/members` | Body `{user}`. Archived -> 400; inviting owner or existing invitation/member -> 409; unknown user -> 404. Returns TripMemberRead (joined_at null). |
| `remove_member` | `DELETE /api/trips/{trip_id}/members/{username}` | Owner can remove member; member can self-leave; owner self -> 400; non-owner removing someone else -> 403; missing membership -> 404; archived -> 400. Clears `TripItem.paid_by` for removed user. |
| `accept_invitation` | `POST /api/trips/{trip_id}/members/accept` | No body; caller must have pending TripMember row (joined_at null) else 404/409 `"Already a member"`; sets joined_at; returns `{}`. |
| `decline_invitation` | `POST /api/trips/{trip_id}/members/decline` | No body; pending row deleted; 404 missing / 409 already member; returns `{}`. |
| `list_pending_invitations` | `GET /api/trips/invitations` | List of TripInvitationRead (trip summary + invited_by/invited_at); only pending (`joined_at is null`) for current user. |

### Auth endpoints (client layer)

| Operation | Route | Body / behavior / quirks |
|---|---|---|
| login | `POST /api/auth/login` | Body `{username, password}`. Success `{access_token, refresh_token}` (JWT HS256; access expiry default 30 min, refresh 1440 min). If TOTP enabled, returns HTTP 200 `{pending_code, username}` (not a token; trip-mcp must tell user interactive TOTP unsupported, use API token). Invalid -> 401 `"Invalid credentials"`; OIDC configured -> 400. |
| refresh | `POST /api/auth/refresh` | Body `{refresh_token}` -> `{"access_token": ...}`. Invalid/expired -> 401 `"Invalid Token"`. Decode `exp` only as cache hint; refresh before expiry; one single-flight refresh/re-login on 401 then retry original request once; never retry mutation on timeout/5xx. |
| params | `GET /api/auth/params` | `{oidc: string|null, register_enabled: bool}` (not required for token flow). |

## 4. Fixtures

All fixtures under `crates/trip-mcp/tests/fixtures/` are synthetic and sanitised: usernames
`owner`/`friend`/`pending-user`, example domains only, synthetic IDs/text, no
production notes, addresses, share tokens, or production image URLs (category
defaults use the generic `/favicon.png`).

- `trip_list.json` — `GET /api/trips` (`TripReadBase[]`)
- `trip_detail.json` — `GET /api/trips/{trip_id}` (`TripRead` with nested day/item/booking/place/attachments)
- `places.json` — `GET /api/places` summary and `GET /api/places/{id}` detail shapes (including list gpx `"1"` vs full gpx)
- `categories.json` — `GET /api/categories`
- `bookings.json` — booking response with attachment metadata
- `trip_items.json` — item response with nested place object and links
- `packing.json` — default entries + named lists with `qt`
- `checklists.json` — default entries + named lists with `notify_dt`
- `social.json` — share details, balance map, members, pending invitations
- `providers.json` — `search_places` / `resolve_places` provider result arrays
- `errors.json` — string-detail, validation-list-detail, and 404/409 examples
