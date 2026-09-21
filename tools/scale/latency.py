#!/usr/bin/env python3
"""Time the endpoints the interface actually calls, at whatever size the
library is now. Median of several runs, because the first call warms caches
and the enrichment worker is competing for the same disk."""
import json
import statistics
import sys
import time
import urllib.request

BASE = sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:4591"
RUNS = int(sys.argv[2] if len(sys.argv) > 2 else 5)


def timed(path):
    times = []
    size = 0
    for _ in range(RUNS):
        t0 = time.time()
        with urllib.request.urlopen(BASE + path, timeout=300) as r:
            body = r.read()
        times.append((time.time() - t0) * 1000)
        size = len(body)
    return statistics.median(times), max(times), size


photos = json.load(urllib.request.urlopen(BASE + "/api/overview"))["photos"]
print(f"library: {photos} photos\n")
print(f"{'endpoint':46s} {'median ms':>10s} {'worst ms':>9s} {'KB':>8s}")

page = json.load(urllib.request.urlopen(BASE + "/api/timeline?limit=120"))
cursor = page.get("next") or {}
deep = f"&before_ts={cursor.get('before_ts')}&before_id={cursor.get('before_id')}" if cursor else ""
first_id = page["photos"][0]["id"] if page["photos"] else 1

checks = [
    ("/api/overview", "/api/overview"),
    ("/api/timeline?limit=120 (first page)", "/api/timeline?limit=120"),
    ("/api/timeline?limit=120 (paged)", f"/api/timeline?limit=120{deep}"),
    ("/api/search?q=pole (keyword)", "/api/search?q=pole&limit=200"),
    ("/api/search?q=... (semantic)", "/api/search?q=a%20pole%20in%20a%20field&limit=200&mode=semantic"),
    ("/api/entities?limit=200", "/api/entities?limit=200"),
    ("/api/entities?kind=place", "/api/entities?kind=place"),
    ("/api/brain/events", "/api/brain/events"),
    ("/api/colors", "/api/colors"),
    ("/api/enrichment", "/api/enrichment"),
    ("/api/unreadable", "/api/unreadable"),
    (f"/api/photos/:id (details)", f"/api/photos/{first_id}"),
    (f"/api/photos/:id/thumb", f"/api/photos/{first_id}/thumb"),
]

for label, path in checks:
    try:
        med, worst, size = timed(path)
        print(f"{label:46s} {med:10.0f} {worst:9.0f} {size/1024:8.1f}")
    except Exception as e:
        print(f"{label:46s} {'ERROR':>10s}  {e}")
