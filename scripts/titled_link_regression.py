#!/usr/bin/env python3
"""PR #329 regression: titled {url, title} link objects through create/update/duplicate.

Runs either against a live TRIP instance (--base-url) or in-process via FastAPI
TestClient (--in-process --backend-dir ...). Uses only scratch resources with a
unique prefix and cleans them up afterwards.
"""

from __future__ import annotations

import argparse
import asyncio
import contextlib
import json
import os
import sys
import uuid
from pathlib import Path
from typing import Any


def load_credentials(path: Path) -> dict[str, str]:
    creds: dict[str, str] = {}
    for line in path.read_text().splitlines():
        line = line.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        k, _, v = line.partition("=")
        creds[k.strip()] = v.strip()
    return creds


def make_client(args: argparse.Namespace, stack: contextlib.ExitStack):
    if args.in_process:
        backend_dir = Path(args.backend_dir).resolve()
        os.chdir(backend_dir)
        sys.path.insert(0, str(backend_dir))
        from fastapi.testclient import TestClient  # type: ignore

        import trip.main as trip_main  # type: ignore

        return stack.enter_context(TestClient(trip_main.app))
    import httpx  # type: ignore

    return stack.enter_context(httpx.Client(base_url=args.base_url.rstrip("/"), timeout=20.0))


def check_direct_resolve_links() -> None:
    """Verify resolve_links cached-title and duplicate-URL behaviour directly."""
    import trip.utils.link_titles as lt  # type: ignore
    from trip.models.models import LinkItem  # type: ignore

    calls: list[str] = []

    async def fake_fetch(url: str) -> str | None:
        calls.append(url)
        return "Fetched Title"

    original = lt.fetch_link_title
    lt.fetch_link_title = fake_fetch
    try:
        u1 = "https://example.invalid/pr329/cached"
        u2 = "https://example.invalid/pr329/supplied"
        u3 = "https://example.invalid/pr329/fetched"
        result = asyncio.run(
            lt.resolve_links(
                [{"url": u1, "title": "Cached Title"}],
                [u1, u1, LinkItem(url=u2, title="Supplied Title"), LinkItem(url=u3), u3],
                True,
            )
        )
    finally:
        lt.fetch_link_title = original

    assert result == [
        {"url": u1, "title": "Cached Title"},
        {"url": u1, "title": "Cached Title"},
        {"url": u2, "title": "Supplied Title"},
        {"url": u3, "title": "Fetched Title"},
        {"url": u3, "title": "Fetched Title"},
    ], f"unexpected resolve_links result: {result!r}"
    assert calls == [u3], f"duplicate/cached URLs must not be refetched: {calls!r}"

    # fetch=False still keeps supplied and cached titles and preserves strings otherwise.
    result_no_fetch = asyncio.run(
        lt.resolve_links(
            [{"url": u1, "title": "Cached Title"}],
            [u1, LinkItem(url=u2, title="Supplied Title"), u3],
            False,
        )
    )
    assert result_no_fetch == [
        {"url": u1, "title": "Cached Title"},
        {"url": u2, "title": "Supplied Title"},
        u3,
    ], f"unexpected resolve_links(fetch=False) result: {result_no_fetch!r}"


def expect_ok(resp, label: str) -> Any:
    if resp.status_code >= 300:
        raise AssertionError(f"{label} failed: HTTP {resp.status_code}: {resp.text[:500]}")
    return resp.json()


def run_regression(client, headers: dict[str, str], base_url: str) -> dict[str, Any]:
    suffix = uuid.uuid4().hex[:10]
    prefix = f"P0-2 scratch {suffix}"
    created: dict[str, Any] = {"place_ids": [], "item_ids": [], "trip_id": None, "category_id": None}
    link_url = f"https://example.invalid/pr329-{suffix}"
    second_url = f"https://example.invalid/pr329-{suffix}-second"

    try:
        category = expect_ok(
            client.post("/api/categories", headers=headers, json={"name": f"{prefix} category"}),
            "create category",
        )
        created["category_id"] = category["id"]

        # ---- Place: create with titled link object ----
        place = expect_ok(
            client.post(
                "/api/places",
                headers=headers,
                json={
                    "name": f"{prefix} place",
                    "lat": 34.6937,
                    "lng": 135.5023,
                    "place": "Osaka",
                    "category_id": category["id"],
                    "links": [{"url": link_url, "title": "PR329 Create Title"}],
                },
            ),
            "create place with titled link",
        )
        created["place_ids"].append(place["id"])
        assert place["links"] == [{"url": link_url, "title": "PR329 Create Title"}], place["links"]

        # ---- Place: update with a new supplied title, then duplicate URL strings use cache ----
        place = expect_ok(
            client.put(
                f"/api/places/{place['id']}",
                headers=headers,
                json={"links": [{"url": link_url, "title": "PR329 Updated Title"}]},
            ),
            "update place with titled link",
        )
        assert place["links"] == [{"url": link_url, "title": "PR329 Updated Title"}], place["links"]

        place = expect_ok(
            client.put(
                f"/api/places/{place['id']}",
                headers=headers,
                json={"links": [link_url, link_url]},
            ),
            "update place with duplicate URL strings using cached title",
        )
        assert place["links"] == [
            {"url": link_url, "title": "PR329 Updated Title"},
            {"url": link_url, "title": "PR329 Updated Title"},
        ], place["links"]

        # ---- Place: duplicate by sending resolved link objects back (the original bug) ----
        duplicate_place = expect_ok(
            client.post(
                "/api/places",
                headers=headers,
                json={
                    "name": f"{prefix} place duplicate",
                    "lat": 34.6937,
                    "lng": 135.5023,
                    "place": "Osaka",
                    "category_id": category["id"],
                    "links": place["links"] + [{"url": second_url, "title": "Second Title"}],
                },
            ),
            "duplicate place with titled links",
        )
        created["place_ids"].append(duplicate_place["id"])
        assert duplicate_place["links"] == [
            {"url": link_url, "title": "PR329 Updated Title"},
            {"url": link_url, "title": "PR329 Updated Title"},
            {"url": second_url, "title": "Second Title"},
        ], duplicate_place["links"]

        # ---- Trip/day/item: create with titled link, update, duplicate ----
        trip = expect_ok(
            client.post(
                "/api/trips",
                headers=headers,
                json={"name": f"{prefix} trip", "currency": "EUR"},
            ),
            "create scratch trip",
        )
        created["trip_id"] = trip["id"]

        expect_ok(
            client.put(
                f"/api/trips/{trip['id']}",
                headers=headers,
                json={"name": f"{prefix} trip", "place_ids": [place["id"]]},
            ),
            "link scratch place to scratch trip",
        )

        day = expect_ok(
            client.post(
                f"/api/trips/{trip['id']}/days",
                headers=headers,
                json={"label": "P0-2 Day"},
            ),
            "create scratch day",
        )

        item = expect_ok(
            client.post(
                f"/api/trips/{trip['id']}/days/{day['id']}/items",
                headers=headers,
                json={
                    "text": f"{prefix} item",
                    "place": place["id"],
                    "links": [{"url": link_url, "title": "PR329 Item Create Title"}],
                },
            ),
            "create item with titled link",
        )
        created["item_ids"].append((trip["id"], day["id"], item["id"]))
        assert item["links"] == [{"url": link_url, "title": "PR329 Item Create Title"}], item["links"]

        item = expect_ok(
            client.put(
                f"/api/trips/{trip['id']}/days/{day['id']}/items/{item['id']}",
                headers=headers,
                json={"links": [{"url": link_url, "title": "PR329 Item Updated Title"}]},
            ),
            "update item with titled link",
        )
        assert item["links"] == [{"url": link_url, "title": "PR329 Item Updated Title"}], item["links"]

        duplicate_item = expect_ok(
            client.post(
                f"/api/trips/{trip['id']}/days/{day['id']}/items",
                headers=headers,
                json={
                    "text": f"{prefix} item duplicate",
                    "links": item["links"],
                },
            ),
            "duplicate item with titled links",
        )
        created["item_ids"].append((trip["id"], day["id"], duplicate_item["id"]))
        assert duplicate_item["links"] == [
            {"url": link_url, "title": "PR329 Item Updated Title"}
        ], duplicate_item["links"]

        return {
            "place_id": place["id"],
            "duplicate_place_id": duplicate_place["id"],
            "trip_id": trip["id"],
            "item_id": item["id"],
            "duplicate_item_id": duplicate_item["id"],
        }
    finally:
        cleanup(client, headers, created)


def cleanup(client, headers: dict[str, str], created: dict[str, Any]) -> None:
    for trip_id, day_id, item_id in reversed(created.get("item_ids", [])):
        try:
            client.delete(f"/api/trips/{trip_id}/days/{day_id}/items/{item_id}", headers=headers)
        except Exception:
            pass
    trip_id = created.get("trip_id")
    if trip_id is not None:
        try:
            client.delete(f"/api/trips/{trip_id}", headers=headers)
        except Exception:
            pass
    for place_id in reversed(created.get("place_ids", [])):
        try:
            client.delete(f"/api/places/{place_id}", headers=headers)
        except Exception:
            pass
    category_id = created.get("category_id")
    if category_id is not None:
        try:
            client.delete(f"/api/categories/{category_id}", headers=headers)
        except Exception:
            pass


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--base-url", default="http://127.0.0.1:8080")
    parser.add_argument("--credentials", required=True)
    parser.add_argument("--in-process", action="store_true")
    parser.add_argument("--backend-dir", default="")
    parser.add_argument("--skip-direct", action="store_true", help="Skip direct resolve_links checks")
    parser.add_argument("--skip-live", action="store_true", help="Only run direct resolve_links checks")
    args = parser.parse_args()

    creds = load_credentials(Path(args.credentials))
    api_token = creds.get("TRIP_API_TOKEN")
    if not api_token:
        print("TRIP_API_TOKEN missing from credentials file", file=sys.stderr)
        return 2

    with contextlib.ExitStack() as stack:
        client = make_client(args, stack)
        headers = {"X-Api-Token": api_token}
        try:
            if args.in_process and not args.skip_direct:
                check_direct_resolve_links()
                print("direct resolve_links cached-title/duplicate-URL checks: PASS")
            if args.skip_live:
                return 0
            result = run_regression(client, headers, args.base_url)
            print("titled-link create/update/duplicate regression: PASS")
            print(json.dumps(result, sort_keys=True))
            return 0
        except AssertionError as exc:
            print(f"titled-link regression: FAIL: {exc}", file=sys.stderr)
            return 1


if __name__ == "__main__":
    raise SystemExit(main())
