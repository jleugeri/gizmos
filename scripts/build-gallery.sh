#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

ENGINES=(player dpc-svg dpc arm2d domain-color wave2d scatter)

for engine in "${ENGINES[@]}"; do
  out="web/engines/${engine}/pkg"
  rel_out="../../${out}"
  echo "==> Building ${engine} -> ${out}"
  wasm-pack build crates/site-wasm --target web --release --out-dir "${rel_out}" -- --no-default-features --features "${engine}"
  wasm-opt -Oz \
    --enable-bulk-memory \
    --enable-nontrapping-float-to-int \
    --enable-sign-ext \
    --enable-mutable-globals \
    --enable-reference-types \
    --enable-multivalue \
    -o "${out}/site_wasm_bg.wasm" "${out}/site_wasm_bg.wasm"
  echo "    ${engine}: $(du -h "${out}/site_wasm_bg.wasm" | cut -f1)"
done

studio_out="web/engines/studio/pkg"
echo "==> Building studio -> ${studio_out}"
wasm-pack build crates/gizmo-studio-wasm --target web --release --out-dir "../../${studio_out}"
wasm-opt -Oz \
  --enable-bulk-memory \
  --enable-nontrapping-float-to-int \
  --enable-sign-ext \
  --enable-mutable-globals \
  --enable-reference-types \
  --enable-multivalue \
  -o "${studio_out}/gizmo_studio_wasm_bg.wasm" "${studio_out}/gizmo_studio_wasm_bg.wasm"
echo "    studio: $(du -h "${studio_out}/gizmo_studio_wasm_bg.wasm" | cut -f1)"
