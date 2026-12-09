#!/usr/bin/env bash
# Build the Studio in studio/ (the gizmo packages it has built in):
#   - its WASM module                                   → web/engines/studio/pkg/
#   - the editors its packages bring (schem's, dpc's)  → web/engines/studio/editors/<id>/
#   - with --install: the native `gizmo` with the same packages → ~/.cargo/bin/gizmo
# web/ is then the whole site: the gallery and Studio (Pages serves it; `gizmo studio` too).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT/studio"
# Fetch the other repositories with the git CLI (your ssh keys / credential helper).
export CARGO_NET_GIT_FETCH_WITH_CLI=true

out="$ROOT/web/engines/studio/pkg"
echo "==> Studio module -> ${out}"
wasm-pack build --target web --release --out-dir "$out" --out-name gizmo_studio
rm -f "$out/.gitignore" "$out/package.json"
if command -v wasm-opt >/dev/null; then
  wasm-opt -Oz --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext \
    --enable-mutable-globals --enable-reference-types --enable-multivalue \
    -o "$out/gizmo_studio_bg.wasm" "$out/gizmo_studio_bg.wasm"
fi
echo "    $(du -h "$out/gizmo_studio_bg.wasm" | cut -f1)"

echo "==> Editors -> $ROOT/web/engines/studio/editors"
cargo run -q --bin gizmo -- editors "$ROOT/web/engines/studio/editors"

if [ "${1:-}" = "--install" ]; then
  echo "==> Installing gizmo"
  cargo install --locked --path . --bin gizmo --force
fi
