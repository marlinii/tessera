# Scale measurements

Scripts used to produce `docs/scale-50k.md`. They are not part of the
product. They are kept so later measurements can be compared with earlier
ones.

```sh
# Build a 50,000-photo library from an existing one (needs about 20 GB).
python3 make_library.py /tmp/photos50k 50000

# Start a daemon on that library, then:
python3 latency.py http://127.0.0.1:4591 5      # per-endpoint latency
python3 measure_ui.py http://127.0.0.1:4591 30  # browser cost of scrolling
```

Measure import throughput separately, with nothing else running:

```sh
TESSERA_BENCH_DIR=/tmp/photos50k TESSERA_BENCH_LIMIT=2000 \
  cargo test --release -p tessera-index --test ingest_bench -- --ignored --nocapture
```

`measure_ui.py` drives Chrome over the DevTools protocol. Two caveats:

- `--virtual-time-budget` never completes, because the app keeps an SSE
  connection open.
- Chrome caches `index.html`, so a stale bundle can be measured after the
  code has changed. Clear the cache or use a fresh profile between runs.
