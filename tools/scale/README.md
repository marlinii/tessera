# Measuring a big library

What produced `docs/scale-50k.md`. Nothing here is part of the product; it is
the harness that told us what to fix, kept so the next measurement is
comparable to the last one.

```sh
# Build a 50,000-photo library out of a real one (needs ~20 GB).
python3 make_library.py /tmp/photos50k 50000

# Point a daemon at it, then:
python3 latency.py http://127.0.0.1:4591 5      # what each endpoint costs
python3 measure_ui.py http://127.0.0.1:4591 30  # what scrolling costs the browser
```

Import throughput is measured separately, with nothing else running:

```sh
TESSERA_BENCH_DIR=/tmp/photos50k TESSERA_BENCH_LIMIT=2000 \
  cargo test --release -p tessera-index --test ingest_bench -- --ignored --nocapture
```

`measure_ui.py` drives Chrome over the DevTools protocol. Two things that cost
an hour each to learn: `--virtual-time-budget` never settles, because the app
holds an SSE stream open, and Chrome caches `index.html`, so a stale bundle
will happily answer questions about code you just changed.
