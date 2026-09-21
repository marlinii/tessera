#!/usr/bin/env python3
"""Build a 50,000-photo library out of a real one, inside a 40 GB disk.

Scale tests lie when the data is uniform, so everything here is derived from
the real field library: the same two cameras at their real resolutions, the
same filename schemes, the same duplicate ratio, bursts, dates spread over
three years, and a handful of files that cannot be read.

Two compromises, both deliberate and both stated in the results:

  * Photos are re-encoded at a lower JPEG quality (and three in four at half
    resolution) so 50,000 of them fit. Decode cost tracks pixel count, not
    file size, so the full-resolution quarter anchors the ingest measurement.
  * Pixels repeat across copies — there are only 2,949 real photos to draw
    from — so anything measured about *perceptual* near-duplicates at this
    scale is meaningless. Content hashes differ; bursts and dedup are real.
"""
import os
import random
import shutil
import struct
import sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

from PIL import Image

SOURCE = Path("/home/marlin/Pictures/Marlin_s Pole Photos")
OUT = Path(sys.argv[1] if len(sys.argv) > 1 else "/tmp/scale/photos50k")
TARGET = int(sys.argv[2] if len(sys.argv) > 2 else 50_000)
POOL = OUT.parent / "pool"

FULL_SHARE = 0.24          # a quarter at the cameras' real 12 megapixels
DUPLICATE_PATHS = 15_000   # byte-identical copies, hard-linked: dedup's job
BURST_SHARE = 0.08
UNREADABLE = 12
MIN_FREE_GB = 8            # stop before filling the disk

random.seed(20260920)


def free_gb() -> float:
    st = os.statvfs(OUT.parent)
    return st.f_bavail * st.f_frsize / 1e9


def sources():
    out = []
    for root, _, files in os.walk(SOURCE):
        for f in files:
            if f.lower().endswith((".jpg", ".jpeg")):
                out.append(Path(root) / f)
    return sorted(out)


def build_variant(args):
    """Re-encode one source at full and half resolution into the pool."""
    i, src = args
    try:
        im = Image.open(src)
        exif = im.info.get("exif", b"")
        full = POOL / f"{i:05d}_full.jpg"
        im.save(full, quality=30, exif=exif)
        half = POOL / f"{i:05d}_half.jpg"
        im.resize((im.width // 2, im.height // 2)).save(half, quality=35, exif=exif)
        return (str(full), str(half), src.stem)
    except Exception:
        return None


def exif_dates(data: bytes):
    """Every 'YYYY:MM:DD HH:MM:SS' in the file, so they can be rewritten."""
    out, i = [], 0
    while True:
        i = data.find(b":", i + 1)
        if i < 0 or i < 4 or i + 15 > len(data):
            break
        c = data[i - 4 : i + 15]
        if (
            c[4:5] == b":" and c[7:8] == b":" and c[10:11] == b" "
            and c[13:14] == b":" and c[16:17] == b":" and c[:4].isdigit()
        ):
            out.append(c)
            i += 15
    return out


def main():
    if OUT.exists():
        shutil.rmtree(OUT)
    if POOL.exists():
        shutil.rmtree(POOL)
    POOL.mkdir(parents=True)

    srcs = sources()
    print(f"{len(srcs)} real photos; building the variant pool on 12 cores…", flush=True)
    with ProcessPoolExecutor(max_workers=12) as pool:
        variants = [v for v in pool.map(build_variant, enumerate(srcs), chunksize=8) if v]
    print(f"pool: {len(variants)} sources × 2 resolutions, {sum(f.stat().st_size for f in POOL.iterdir())/1e9:.1f} GB", flush=True)

    cache: dict[str, bytes] = {}

    def body_of(path: str) -> bytes:
        if path not in cache:
            if len(cache) > 120:          # bounded: these are megabytes each
                cache.pop(next(iter(cache)))
            cache[path] = Path(path).read_bytes()
        return cache[path]

    made, made_paths = 0, []
    while made < TARGET:
        if free_gb() < MIN_FREE_GB:
            print(f"stopping at {made}: only {free_gb():.1f} GB free", flush=True)
            break
        full, half, stem = random.choice(variants)
        src_path = full if random.random() < FULL_SHARE else half
        data = body_of(src_path)
        dates = exif_dates(data)

        year = random.choice([2024, 2025, 2026])
        month, day = random.randint(1, 12), random.randint(1, 28)
        hour, minute, second = random.randint(7, 19), random.randint(0, 59), random.randint(0, 50)
        folder = OUT / f"{month:02d}.{day:02d}.{str(year)[2:]}"
        folder.mkdir(parents=True, exist_ok=True)

        # The frame itself, then any burst frames seconds later.
        for k in range(1 + (random.randint(1, 3) if random.random() < BURST_SHARE else 0)):
            if made >= TARGET:
                break
            stamp = f"{year:04d}:{month:02d}:{day:02d} {hour:02d}:{minute:02d}:{second + k:02d}".encode()
            body = data
            for d in dates:
                body = body.replace(d, stamp)
            body += struct.pack("<I", made)          # unique bytes, unique photo
            p = folder / f"{stem}_{made:05d}.jpg"
            p.write_bytes(body)
            made_paths.append(p)
            made += 1
            if made % 5000 == 0:
                print(f"  {made} photos, {free_gb():.1f} GB free", flush=True)

    # Byte-identical copies, hard-linked so they cost nothing: what a library
    # looks like when it contains a backup of itself.
    dups = 0
    for p in random.sample(made_paths, min(DUPLICATE_PATHS, len(made_paths))):
        rel = p.relative_to(OUT)
        dst = OUT / "Backup copy" / rel
        dst.parent.mkdir(parents=True, exist_ok=True)
        try:
            os.link(p, dst)
            dups += 1
        except OSError:
            pass

    for i in range(UNREADABLE):
        d = OUT / "unreadable"
        d.mkdir(parents=True, exist_ok=True)
        if i % 2 == 0:
            (d / f"IMG_{i:04d}.heic").write_bytes(
                b"\x00\x00\x00\x18ftypheic\x00\x00\x00\x00mif1heic" + os.urandom(64)
            )
        else:
            (d / f"truncated_{i:04d}.jpg").write_bytes(body_of(variants[0][1])[:900])

    files = sum(1 for f in OUT.rglob("*") if f.is_file())
    size = sum(f.stat().st_size for f in OUT.rglob("*") if f.is_file() and not f.is_symlink())
    print(f"\n{files} files on disk, {made} distinct photos, {dups} hard-linked duplicates, {UNREADABLE} unreadable")
    print(f"apparent size {size/1e9:.1f} GB, {free_gb():.1f} GB free")


if __name__ == "__main__":
    main()
