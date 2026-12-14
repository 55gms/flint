#!/usr/bin/env bash
# Builds both release WASM flavours + flint.js loader, enforces all size gates,
# and stages release files into ../assets/lib/flint/<version>/ without committing
# or pushing (Plan 6 Task 3).
#
#   ./tools/release.sh <version>
set -euo pipefail

VERSION="${1:-}"
if [ -z "$VERSION" ]; then
  echo "usage: $0 <version>  (e.g. 1.0.0)" >&2
  exit 2
fi
# The version names a folder that is deleted first, so accept nothing else.
if ! [[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "release.sh: '$VERSION' is not a version like 1.0.0" >&2
  exit 2
fi

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ASSETS_DIR="${ASSETS_DIR:-$ROOT/../assets}"
OUT_DIR="$ASSETS_DIR/lib/flint/$VERSION"

cd "$ROOT"

if ! grep -qF "export const version = \"$VERSION\"" loader/flint.js; then
  echo "release.sh: loader/flint.js has a different version; set it to $VERSION first" >&2
  exit 1
fi
if [ ! -d "$ASSETS_DIR" ]; then
  echo "release.sh: no 55gms/assets checkout at $ASSETS_DIR (set ASSETS_DIR)" >&2
  exit 1
fi
[ -d loader/node_modules ] || npm --prefix loader ci

echo "==> Building flint.wasm (AVM1 + AVM2)..."
wasm-pack build crates/flint-web --target web --release --out-dir ../../web/pkg -- --features avm2

echo "==> Building flint-avm1.wasm (AVM1 only)..."
wasm-pack build crates/flint-web --target web --release --out-dir ../../web/pkg-avm1 -- --no-default-features

echo "==> Building loader/dist/flint.js..."
node loader/build.mjs

echo "==> Checking size gates..."
node tools/size.mjs
node tools/size.mjs --avm1

echo "==> Staging release files in $OUT_DIR..."
rm -rf "$OUT_DIR"
mkdir -p "$OUT_DIR/fonts"

cp loader/dist/flint.js "$OUT_DIR/flint.js"
cp web/pkg/flint_web.js "$OUT_DIR/flint-full.js"
cp web/pkg/flint_web_bg.wasm "$OUT_DIR/flint.wasm"
cp web/pkg-avm1/flint_web.js "$OUT_DIR/flint-avm1.js"
cp web/pkg-avm1/flint_web_bg.wasm "$OUT_DIR/flint-avm1.wasm"
cp assets/fonts/*.ttf assets/fonts/OFL.txt "$OUT_DIR/fonts/"
cp NOTICE LICENSE "$OUT_DIR/"

# Point wasm-bindgen's default filename in each glue file to the staged wasm name.
# (-i.bak: GNU and BSD sed disagree about a bare -i.)
sed -i.bak 's/flint_web_bg\.wasm/flint.wasm/g' "$OUT_DIR/flint-full.js"
sed -i.bak 's/flint_web_bg\.wasm/flint-avm1.wasm/g' "$OUT_DIR/flint-avm1.js"
rm "$OUT_DIR"/*.bak

echo ""
echo "Release $VERSION staged at $OUT_DIR."
echo "After review, commit and push in $ASSETS_DIR with:"
echo "  git -C \"$ASSETS_DIR\" add \"lib/flint/$VERSION\""
echo "  git -C \"$ASSETS_DIR\" commit -m \"feat(flint): release $VERSION\""
echo "  git -C \"$ASSETS_DIR\" push"
