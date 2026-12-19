#!/usr/bin/env bash
# Disposable local TRIP 1.50.1 test instance helper.
#
# All state lives outside this repository (default /tmp/workspace/trip-instance).
# Never point this at production data or commit generated credentials.
#
# Usage: scripts/instance.sh <setup|reset|provision|start|stop|status|check|regression|live-suite>
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
INSTANCE_ROOT="${TRIP_INSTANCE_ROOT:-/tmp/workspace/trip-instance}"
UPSTREAM_DIR="$INSTANCE_ROOT/upstream"
INSTANCE_DIR="$INSTANCE_ROOT/instance"
STORAGE_DIR="$INSTANCE_DIR/storage"
VENV_DIR="$INSTANCE_ROOT/venv"
PYTHON_BIN="${TRIP_TEST_PYTHON:-/opt/homebrew/bin/python3.12}"
PINNED_COMMIT="856b1edfe81a735fce4b544c2e16a6518cebf164"
UPSTREAM_URL="https://github.com/itskovacs/trip.git"
PATCH_FILE="$REPO_ROOT/test/patches/0001-pr329-titled-links.patch"
BACKUP_ZIP="${TRIP_BACKUP_ZIP:-}"
if [[ -z "$BACKUP_ZIP" ]]; then
  BACKUP_ZIP="$(find /tmp/workspace -maxdepth 1 -name 'TRIP_*_full_backup_*.zip' | head -n 1 || true)"
fi
BIND_ADDR="${TRIP_TEST_BIND:-127.0.0.1:8080}"
BASE_URL="${TRIP_API_URL:-http://$BIND_ADDR}"
CREDENTIALS_FILE="$INSTANCE_DIR/credentials.env"
PID_FILE="$INSTANCE_DIR/server.pid"
LOG_FILE="$INSTANCE_DIR/server.log"
ENV_FILE="$INSTANCE_DIR/env.sh"

write_env_file() {
  mkdir -p "$INSTANCE_DIR" "$STORAGE_DIR/frontend"
  if [[ ! -f "$STORAGE_DIR/frontend/index.html" ]]; then
    cat > "$STORAGE_DIR/frontend/index.html" <<'EOF'
<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <title>TRIP disposable test instance</title>
  </head>
  <body>
    <p>TRIP disposable API test instance. The frontend is not built here; use /api/* or /docs.</p>
  </body>
</html>
EOF
  fi
  cat > "$ENV_FILE" <<EOF
export FRONTEND_FOLDER=$STORAGE_DIR/frontend
export SQLITE_FILE=$STORAGE_DIR/trip.sqlite
export ASSETS_FOLDER=$STORAGE_DIR/assets
export ATTACHMENTS_FOLDER=$STORAGE_DIR/attachments
export BACKUPS_FOLDER=$STORAGE_DIR/backups
EOF
}

ensure_patch_applied() {
  if [[ ! -d "$UPSTREAM_DIR/.git" ]]; then
    mkdir -p "$INSTANCE_ROOT"
    git clone "$UPSTREAM_URL" "$UPSTREAM_DIR"
    git -C "$UPSTREAM_DIR" checkout --detach "$PINNED_COMMIT"
  fi
  local head
  head="$(git -C "$UPSTREAM_DIR" rev-parse HEAD)"
  if [[ "$head" != "$PINNED_COMMIT" ]]; then
    echo "upstream checkout is at $head, expected $PINNED_COMMIT" >&2
    exit 1
  fi
  if git -C "$UPSTREAM_DIR" apply --check --reverse "$PATCH_FILE" >/dev/null 2>&1; then
    return 0
  fi
  if ! git -C "$UPSTREAM_DIR" apply --check "$PATCH_FILE" >/dev/null 2>&1; then
    echo "PR #329 patch does not apply cleanly to $UPSTREAM_DIR" >&2
    exit 1
  fi
  git -C "$UPSTREAM_DIR" apply "$PATCH_FILE"
}

ensure_venv() {
  if [[ ! -x "$VENV_DIR/bin/python" ]]; then
    "$PYTHON_BIN" -m venv "$VENV_DIR"
    "$VENV_DIR/bin/pip" install --no-cache-dir -r "$UPSTREAM_DIR/backend/trip/requirements.txt"
  fi
}

restore_backup_copy() {
  if [[ -z "$BACKUP_ZIP" || ! -f "$BACKUP_ZIP" ]]; then
    echo "backup zip not found; set TRIP_BACKUP_ZIP" >&2
    exit 1
  fi
  mkdir -p "$STORAGE_DIR"
  rm -rf "$STORAGE_DIR/trip.sqlite" "$STORAGE_DIR/assets" "$STORAGE_DIR/attachments" "$STORAGE_DIR/backups"
  unzip -q -o "$BACKUP_ZIP" -d "$STORAGE_DIR"
  mkdir -p "$STORAGE_DIR/frontend"
  if [[ ! -f "$STORAGE_DIR/frontend/index.html" ]]; then
    cat > "$STORAGE_DIR/frontend/index.html" <<'EOF'
<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <title>TRIP disposable test instance</title>
  </head>
  <body>
    <p>TRIP disposable API test instance. The frontend is not built here; use /api/* or /docs.</p>
  </body>
</html>
EOF
  fi
}

provision_credentials() {
  "$VENV_DIR/bin/python" "$REPO_ROOT/scripts/provision_local_user.py" \
    --db "$STORAGE_DIR/trip.sqlite" \
    --credentials-out "$CREDENTIALS_FILE" \
    --api-url "$BASE_URL"
}

cmd_setup() {
  ensure_patch_applied
  ensure_venv
  write_env_file
  if [[ ! -f "$STORAGE_DIR/trip.sqlite" ]]; then
    restore_backup_copy
  fi
  provision_credentials
  ln -sfn "$STORAGE_DIR" "$UPSTREAM_DIR/backend/storage"
  echo "setup complete; upstream=$UPSTREAM_DIR commit=$PINNED_COMMIT patch=$PATCH_FILE base_url=$BASE_URL"
}

cmd_reset() {
  ensure_patch_applied
  ensure_venv
  cmd_stop || true
  restore_backup_copy
  write_env_file
  provision_credentials
  ln -sfn "$STORAGE_DIR" "$UPSTREAM_DIR/backend/storage"
  echo "reset complete: backup copy restored and local test credentials re-provisioned"
}

cmd_provision() {
  write_env_file
  provision_credentials
}

cmd_start() {
  ensure_patch_applied
  write_env_file
  ln -sfn "$STORAGE_DIR" "$UPSTREAM_DIR/backend/storage"
  if [[ ! -f "$CREDENTIALS_FILE" ]]; then
    provision_credentials
  fi
  if [[ -f "$PID_FILE" ]] && kill -0 "$(cat "$PID_FILE")" 2>/dev/null; then
    echo "already running pid=$(cat "$PID_FILE")"
    return 0
  fi
  local host="${BIND_ADDR%:*}"
  local port="${BIND_ADDR##*:}"
  (
    cd "$UPSTREAM_DIR/backend"
    # shellcheck disable=SC1090
    . "$ENV_FILE"
    nohup "$VENV_DIR/bin/python" -m fastapi run trip/main.py --host "$host" --port "$port" \
      > "$LOG_FILE" 2>&1 &
    echo $! > "$PID_FILE"
  )
  for _ in $(seq 1 30); do
    if curl -fsS --max-time 2 "$BASE_URL/api/info" >/dev/null 2>&1; then
      echo "TRIP backend ready at $BASE_URL (pid=$(cat "$PID_FILE"), log=$LOG_FILE)"
      return 0
    fi
    sleep 0.5
  done
  echo "TRIP backend failed to become healthy; see $LOG_FILE" >&2
  return 1
}

cmd_stop() {
  if [[ -f "$PID_FILE" ]]; then
    local pid
    pid="$(cat "$PID_FILE")"
    if kill -0 "$pid" 2>/dev/null; then
      kill "$pid" 2>/dev/null || true
      sleep 0.5
    fi
    rm -f "$PID_FILE"
  fi
}

cmd_status() {
  if curl -fsS --max-time 3 "$BASE_URL/api/info"; then
    echo
    echo "health: OK base_url=$BASE_URL"
    return 0
  fi
  echo "backend not reachable at $BASE_URL" >&2
  return 1
}

cmd_check() {
  "$VENV_DIR/bin/python" "$REPO_ROOT/scripts/check_backend.py" \
    --base-url "$BASE_URL" --credentials "$CREDENTIALS_FILE" "$@"
}

cmd_regression() {
  "$VENV_DIR/bin/python" "$REPO_ROOT/scripts/titled_link_regression.py" \
    --base-url "$BASE_URL" --credentials "$CREDENTIALS_FILE" "$@"
}

cmd_live_suite() {
  cmd_reset
  cmd_start
  cmd_check
  cmd_regression
  (
    set -a
    # shellcheck disable=SC1090
    . "$CREDENTIALS_FILE"
    set +a
    cd "$REPO_ROOT"
    echo "running live suite (PR #329, read-only mode, full lifecycle, attachments, context budgets, size report)"
    cargo test --workspace --locked --test context_budgets --test write_conformance --test live_p2_1 --test live_attachments --test live_writes --test live_p4_5 --test response_size_report -- --nocapture
  )
  echo "live suite complete: scratch cleanup verified by live tests"
}

action="${1:-}"
shift || true
case "$action" in
  setup) cmd_setup "$@" ;;
  reset) cmd_reset "$@" ;;
  provision) cmd_provision "$@" ;;
  start) cmd_start "$@" ;;
  stop) cmd_stop "$@" ;;
  status) cmd_status "$@" ;;
  check) cmd_check "$@" ;;
  regression) cmd_regression "$@" ;;
  live-suite) cmd_live_suite "$@" ;;
  *)
    echo "usage: $0 <setup|reset|provision|start|stop|status|check|regression|live-suite>" >&2
    exit 2
    ;;
esac
