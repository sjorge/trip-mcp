# Testing against a disposable local TRIP instance

All live testing uses a throwaway TRIP 1.50.1 instance outside this repository,
defaulting to `/tmp/workspace/trip-instance/`. Never point these scripts at a
production instance and never commit the backup archive, database, assets,
attachments, credentials, or unredacted personal notes.

## Baseline

- Upstream repository: `https://github.com/itskovacs/trip`
- Pinned commit: `856b1edfe81a735fce4b544c2e16a6518cebf164` (TRIP 1.50.1)
- Local patch: `test/patches/0001-pr329-titled-links.patch`
  - Adapts [PR #329](https://github.com/itskovacs/trip/pull/329) for
    [issue #323](https://github.com/itskovacs/trip/issues/323) onto the pinned
    commit, preserving the baseline's `httpx2` import.
  - Local adaptation beyond the PR branch: update routes call
    `model_dump(exclude_unset=True)`, which turns nested `LinkItem` models into
    plain dicts before `resolve_links()`. The patched `resolve_links()` accepts
    both `LinkItem` objects and dict entries so titled-link updates work too.
- Runtime: local Python 3.12 virtualenv at `/tmp/workspace/trip-instance/venv`,
  installed from `upstream/backend/trip/requirements.txt`. The FastAPI process
  runs from `upstream/backend` with `FRONTEND_FOLDER` pointed at a placeholder
  directory inside the disposable instance; `scripts/instance.sh` writes a
  minimal placeholder `index.html` there so `GET /` does not 500.

## Commands

```bash
# One-time (idempotent): clone pinned upstream, create venv/deps if missing,
# apply the patch, extract a copy of the backup, provision local credentials.
scripts/instance.sh setup

# Start/stop/health (default base URL http://127.0.0.1:8080).
scripts/instance.sh start
scripts/instance.sh status
scripts/instance.sh stop

# Restore a fresh backup copy and re-provision local test credentials.
scripts/instance.sh reset

# Sanitised health/auth/readability check against the running instance.
scripts/instance.sh check

# PR #329 titled-link create/update/duplicate regression (scratch data + cleanup).
scripts/instance.sh regression

# One-command full live suite from a clean disposable instance: resets backup
# copy, starts backend, runs health/auth + PR #329 scripts, read-only protocol
# conformance, live retrieval/write/P4-5 lifecycle tests, and live size report.
# All scratch resources are cleaned up and asserted absent by the tests.
scripts/instance.sh live-suite
```

`live-suite` exports the generated local credentials to the child test process
only; if cargo uses a non-default toolchain/cache, set `CARGO_HOME` in the
environment before invoking it. Tests also skip cleanly when no instance
credentials are configured, so plain `cargo test --locked` remains CI-safe.

Environment overrides:

- `TRIP_INSTANCE_ROOT` (default `/tmp/workspace/trip-instance`)
- `TRIP_BACKUP_ZIP` (required for reset/setup if no `/tmp/workspace/TRIP_*_full_backup_*.zip`)
- `TRIP_TEST_BIND` (default `127.0.0.1:8080`)
- `TRIP_API_URL` (base URL for check/regression)
- `TRIP_TEST_PYTHON` (default `/opt/homebrew/bin/python3.12`)

## Credentials

`scripts/provision_local_user.py` resets the local copy's existing admin user
(the owner of imported backup trips) directly in the disposable SQLite copy and
writes a fresh local password and API token to
`/tmp/workspace/trip-instance/instance/credentials.env` (mode `0600`). The file
contains `TRIP_API_URL`, `TRIP_API_TOKEN`, `TRIP_TEST_USERNAME`, and
`TRIP_TEST_PASSWORD`; secrets are never printed. It also creates/updates a local
non-admin collaborator (default `trip-mcp-friend`) and writes
`TRIP_SECOND_USERNAME`, `TRIP_SECOND_PASSWORD`, and `TRIP_SECOND_API_TOKEN` for
share/invitation live tests. No production password or token is assumed or
reused.

Context budgets and recorded live ratios are documented in
[context-budgets.md](context-budgets.md).

Live write verification (P4-2/P4-3/P4-4) is opt-in and cleans up all scratch
resources:

```bash
set -a; . /tmp/workspace/trip-instance/instance/credentials.env; set +a
cargo test --test live_writes -- --nocapture
```

## In-process fallback

If the environment cannot bind sockets, the same API checks and PR #329
regression can run in-process through FastAPI's `TestClient`:

```bash
cd /tmp/workspace/trip-instance/upstream/backend
. /tmp/workspace/trip-instance/instance/env.sh
/tmp/workspace/trip-instance/venv/bin/python /tmp/workspace/trip-mcp/scripts/check_backend.py \
  --in-process --backend-dir "$PWD" \
  --credentials /tmp/workspace/trip-instance/instance/credentials.env
/tmp/workspace/trip-instance/venv/bin/python /tmp/workspace/trip-mcp/scripts/titled_link_regression.py \
  --in-process --backend-dir "$PWD" \
  --credentials /tmp/workspace/trip-instance/instance/credentials.env
```

## P0-2 verification evidence (2026-12-19)

- Upstream commit: `856b1edfe81a735fce4b544c2e16a6518cebf164` (TRIP 1.50.1)
- Patch: `test/patches/0001-pr329-titled-links.patch` (PR #329 + dict adaptation)
- Local base URL: `http://127.0.0.1:8080`
- Credentials: generated locally in
  `/tmp/workspace/trip-instance/instance/credentials.env` (mode `0600`) by
  `scripts/provision_local_user.py`; secrets never printed or committed.
- Start/reset: `scripts/instance.sh start` / `scripts/instance.sh reset`
- Live health (`scripts/instance.sh status`): `{"version":"1.50.1"}`
- Live readability/auth (`scripts/instance.sh check`):
  `health: OK version=1.50.1 trips_visible=5 japan_trips_visible=5 detail_days=29 detail_places=165 login=OK api_token=OK jwt=OK invalid_rejected=OK`
- Live patched regression (`scripts/instance.sh regression`): PASS for place and
  itinerary item create/update/duplicate with titled links, plus direct
  `resolve_links()` cached-title / duplicate-URL checks. Scratch cleanup
  confirmed (0 leftover `P0-2 scratch %` trips/places/categories).
- Unpatched baseline (detached worktree at pinned commit):
  - API regression fails with HTTP 422 `links[0] ... Input should be a valid string`.
  - Direct `resolve_links()` with `LinkItem` fails with `TypeError: unhashable type: 'LinkItem'`.
- Imported data: 5 trips from the backup copy readable; no data-import issues
  observed. One pre-existing stuck backup row was marked failed by upstream
  migration `005_reap_stuck_backups` on first startup (harmless, local copy only).

## Data safety

- The supplied backup is extracted only into `/tmp/workspace/trip-instance/instance/storage/`.
- Imported real trips are inspected read-only. Mutation tests use unique
  `P0-2 scratch <uuid>` / future run-prefixed scratch resources and clean them up.
- `scripts/check_backend.py` prints only version/counts/booleans, never names,
  notes, addresses, tokens, or share URLs.
- `crates/trip-mcp/tests/fixtures/` may contain only synthetic or sanitised data.
