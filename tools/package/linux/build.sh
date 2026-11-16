#!/bin/sh
# Build the Linux bundle: a folder and a .tar.gz that run anywhere on a
# recent Linux of the same architecture, with no Rust, Node or network needed
# to install them.
#
#   tools/package/linux/build.sh
#
#   TESSERA_FEATURES   Local models the build can run (default: all of them).
#                      Only their code is built in: no weights ship, and none
#                      is downloaded unless the owner asks on the Brains
#                      screen. Services need no feature at all.
#
# Output: target/package/tessera-<version>-linux-<arch>{/,.tar.gz}

set -eu

ROOT=$(cd "$(dirname "$0")/../../.." && pwd)
SRC="$ROOT/tools/package/linux"
FEATURES="${TESSERA_FEATURES:-clip,ocr,moondream,faces,studio}"
cd "$ROOT"

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' crates/tessera-server/Cargo.toml | head -n 1)
COMMIT=$(git rev-parse --short HEAD 2>/dev/null || echo unknown)
if [ -n "$(git status --porcelain 2>/dev/null)" ]; then
    COMMIT="$COMMIT-dirty"
fi
ARCH=$(uname -m)
NAME="tessera-$VERSION-linux-$ARCH"
OUT="$ROOT/target/package/$NAME"

echo "==> interface"
(cd apps/desktop && npm ci --no-audit --no-fund && npm run build)

echo "==> daemon (features: $FEATURES) and MCP server"
cargo build --release --locked -p tessera-server --features "$FEATURES"
cargo build --release --locked -p tessera-mcp
cargo build --release --locked -p tessera-relay

echo "==> assembling $NAME"
rm -rf "$OUT" "$OUT.tar.gz"
mkdir -p "$OUT/bin" "$OUT/share" "$OUT/licenses"
cp target/release/tessera-server target/release/tessera-mcp target/release/tessera-relay "$OUT/bin/"
strip "$OUT/bin/tessera-server" "$OUT/bin/tessera-mcp" "$OUT/bin/tessera-relay" 2>/dev/null || true
# The daemon looks for its interface beside itself.
cp -R apps/desktop/dist "$OUT/bin/ui"
cp "$SRC/tessera" "$SRC/install.sh" "$SRC/uninstall.sh" "$SRC/README.txt" "$OUT/"
cp "$SRC/tessera.png" "$SRC/tessera.svg" "$SRC/tessera.desktop.in" \
    "$SRC/tessera-autostart.desktop.in" "$SRC/tessera.service.in" "$OUT/share/"
cp LICENSE "$OUT/LICENSE"
# Built into the binary, so shipped with it.
cp crates/tessera-index/data/LICENSE-GeoNames.txt "$OUT/licenses/"
cp crates/tessera-index/data/fonts/LICENSE-DejaVu.txt "$OUT/licenses/"
echo "$VERSION ($COMMIT, $FEATURES)" > "$OUT/VERSION"
chmod +x "$OUT/tessera" "$OUT/install.sh" "$OUT/uninstall.sh"

tar -C "$ROOT/target/package" -czf "$OUT.tar.gz" "$NAME"
echo
echo "Built $OUT.tar.gz ($(du -h "$OUT.tar.gz" | cut -f1))"
echo "  $(cat "$OUT/VERSION")"
