#!/usr/bin/env python3
"""Sanitised backend health/readability check for P0-2.

Prints only counts/booleans, never trip notes, addresses, or other production text.
"""

from __future__ import annotations

import argparse
import contextlib
import os
import sys
from pathlib import Path


def load_credentials(path: Path) -> dict[str, str]:
    creds: dict[str, str] = {}
    for line in path.read_text().splitlines():
        line = line.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        k, _, v = line.partition("=")
        creds[k.strip()] = v.strip()
    return creds


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--base-url", default="http://127.0.0.1:8080")
    parser.add_argument("--credentials", required=True)
    parser.add_argument("--in-process", action="store_true")
    parser.add_argument("--backend-dir", default="")
    args = parser.parse_args()

    creds = load_credentials(Path(args.credentials))
    api_token = creds.get("TRIP_API_TOKEN")
    password = creds.get("TRIP_TEST_PASSWORD")
    username = creds.get("TRIP_TEST_USERNAME")
    if not api_token or not password or not username:
        print("credentials file is missing required fields", file=sys.stderr)
        return 2

    stack = contextlib.ExitStack()
    if args.in_process:
        backend_dir = Path(args.backend_dir).resolve()
        os.chdir(backend_dir)
        sys.path.insert(0, str(backend_dir))
        from fastapi.testclient import TestClient  # type: ignore

        import trip.main as trip_main  # type: ignore

        client = stack.enter_context(TestClient(trip_main.app))
    else:
        import httpx  # type: ignore

        client = stack.enter_context(httpx.Client(base_url=args.base_url.rstrip("/"), timeout=20.0))

    try:
        info = client.get("/api/info")
        assert info.status_code == 200, f"/api/info -> {info.status_code}"
        version = info.json().get("version")

        # Password login works and returns tokens.
        login = client.post("/api/auth/login", json={"username": username, "password": password})
        assert login.status_code == 200, f"login -> {login.status_code}: {login.text[:200]}"
        tokens = login.json()
        assert tokens.get("access_token") and tokens.get("refresh_token"), "login tokens missing"

        # API token works.
        headers = {"X-Api-Token": api_token}
        trips_resp = client.get("/api/trips", headers=headers)
        assert trips_resp.status_code == 200, (
            f"GET /api/trips -> {trips_resp.status_code}: {trips_resp.text[:200]}"
        )
        trips = trips_resp.json()
        japan = [t for t in trips if "Japan" in (t.get("name") or "")]
        assert japan, "expected imported Japan trips to be readable"

        # Detail endpoint readable; report shape only.
        first_id = japan[0]["id"]
        detail = client.get(f"/api/trips/{first_id}", headers=headers)
        assert detail.status_code == 200
        detail_json = detail.json()
        assert "days" in detail_json and "places" in detail_json

        # Bearer JWT also works.
        bearer = {"Authorization": f"Bearer {tokens['access_token']}"}
        trips_jwt = client.get("/api/trips", headers=bearer)
        assert trips_jwt.status_code == 200

        # Invalid token rejected.
        bad = client.get("/api/trips", headers={"X-Api-Token": "definitely-not-valid"})
        assert bad.status_code == 401, f"invalid token -> {bad.status_code}"

        print(
            f"health: OK version={version} trips_visible={len(trips)} "
            f"japan_trips_visible={len(japan)} detail_days={len(detail_json['days'])} "
            f"detail_places={len(detail_json['places'])} login=OK api_token=OK jwt=OK invalid_rejected=OK"
        )
        return 0
    finally:
        close = getattr(client, "close", None)
        if close:
            close()


if __name__ == "__main__":
    raise SystemExit(main())
