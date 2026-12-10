#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

# The player packages' runtime module (keyframe-inspector, fsm, trace-player): the gallery's
# figures (web/instances/) load it from web/packages/player/.
out="web/packages/player"
echo "==> Building the player packages -> ${out}/package.js"
wasm-pack build crates/site-wasm --target web --release --out-dir "../../${out}" --out-name package
rm -f "${out}/.gitignore" "${out}/package.json" "${out}/README.md"
wasm-opt -Oz \
  --enable-bulk-memory \
  --enable-nontrapping-float-to-int \
  --enable-sign-ext \
  --enable-mutable-globals \
  --enable-reference-types \
  --enable-multivalue \
  -o "${out}/package_bg.wasm" "${out}/package_bg.wasm"
echo "    player: $(du -h "${out}/package_bg.wasm" | cut -f1)"

# The gallery's instances: generated views and controls, by `gizmo-site` (`gizmo` with the player
# packages).
cargo run -q -p site-wasm --bin gizmo-site -- generate web

# Example projects (examples/<name>/): each bundled as a deploy tree under web/examples/<name>/
# (by the example's own `gizmo`, which has its package).
for ex in examples/*/; do
  name="$(basename "$ex")"
  echo "==> Bundling example ${name}"
  rm -rf "web/examples/${name}" && mkdir -p "web/examples/${name}"
  cargo run -q -p gizmo-cli -- bundle "$ex" --tar "web/examples/${name}.tar"
  tar -xf "web/examples/${name}.tar" -C "web/examples/${name}" && rm "web/examples/${name}.tar"
done

# Studio is not part of this site: gizmos has Studio's page (web/studio.html, web/studio/), and a
# Studio assembles it with its packages (github.com/jleugeri/gizmo-studio).
