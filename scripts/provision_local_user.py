#!/usr/bin/env python3
"""Provision local-only credentials on a disposable TRIP copy.

Resets the password and API token of an existing local user (default: first
admin, which owns imported backup trips) directly in the disposable SQLite
database. Secrets are written only to the requested credentials file (mode
0600) and are never printed.

This script must never be pointed at a production database.
"""

from __future__ import annotations

import argparse
import os
import secrets
import sqlite3
import sys
from pathlib import Path


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--db", required=True, help="Path to disposable trip.sqlite")
    parser.add_argument("--username", help="Existing user to reset (default: first admin)")
    parser.add_argument(
        "--second-username",
        default="trip-mcp-friend",
        help="Local non-admin collaborator user to create/update for share/invite tests",
    )
    parser.add_argument("--credentials-out", required=True, help="Output env file path")
    parser.add_argument("--api-url", default="http://127.0.0.1:8080")
    args = parser.parse_args()

    try:
        from argon2 import PasswordHasher
    except ImportError:
        print("argon2-cffi is required; run with the instance venv python", file=sys.stderr)
        return 2

    db_path = Path(args.db).resolve()
    if not db_path.is_file():
        print(f"database not found: {db_path}", file=sys.stderr)
        return 2

    conn = sqlite3.connect(db_path)
    try:
        if args.username:
            row = conn.execute(
                "SELECT username, is_admin FROM user WHERE username = ?", (args.username,)
            ).fetchone()
        else:
            row = conn.execute(
                "SELECT username, is_admin FROM user WHERE is_admin = 1 ORDER BY username LIMIT 1"
            ).fetchone()
        if not row:
            print("no matching local user found", file=sys.stderr)
            return 2
        username, is_admin = row

        password = secrets.token_urlsafe(24)
        api_token = secrets.token_urlsafe(32)
        second_password = secrets.token_urlsafe(24)
        second_api_token = secrets.token_urlsafe(32)
        ph = PasswordHasher()
        conn.execute(
            "UPDATE user SET password = ?, api_token = ?, totp_enabled = 0, totp_secret = NULL "
            "WHERE username = ?",
            (ph.hash(password), ph.hash(api_token), username),
        )
        second_username = args.second_username
        conn.execute(
            "INSERT INTO user ("
            "username, password, map_lat, map_lng, currency, do_not_display, is_admin, "
            "map_provider, api_token, totp_enabled, totp_secret, mode_low_network, mode_dark, "
            "mode_gpx_in_place, show_dog_tag, fetch_link_titles"
            ") VALUES (?, ?, 48.107, -2.988, 'EUR', '', 0, 'OPENSTREETMAP', ?, 0, NULL, 1, 0, 0, 1, 0) "
            "ON CONFLICT(username) DO UPDATE SET "
            "password = excluded.password, api_token = excluded.api_token, "
            "totp_enabled = 0, totp_secret = NULL, is_admin = 0",
            (second_username, ph.hash(second_password), ph.hash(second_api_token)),
        )
        conn.commit()
    finally:
        conn.close()

    out_path = Path(args.credentials_out)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    fd = os.open(out_path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w") as fh:
        fh.write(f"TRIP_API_URL={args.api_url}\n")
        fh.write(f"TRIP_API_TOKEN={api_token}\n")
        fh.write(f"TRIP_TEST_USERNAME={username}\n")
        fh.write(f"TRIP_TEST_PASSWORD={password}\n")
        fh.write(f"TRIP_SECOND_USERNAME={second_username}\n")
        fh.write(f"TRIP_SECOND_PASSWORD={second_password}\n")
        fh.write(f"TRIP_SECOND_API_TOKEN={second_api_token}\n")
    os.chmod(out_path, 0o600)

    print(
        f"provisioned local users {username!r} (admin={bool(is_admin)}) and "
        f"{second_username!r} (non-admin collaborator); credentials: {out_path}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
