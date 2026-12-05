#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

wasm-pack build crates/site-wasm --target web --release --out-dir ../../web/pkg -- "$@"

wasm-opt -Oz \
  --enable-bulk-memory \
  --enable-nontrapping-float-to-int \
  --enable-sign-ext \
  --enable-mutable-globals \
  --enable-reference-types \
  --enable-multivalue \
  -o web/pkg/site_wasm_bg.wasm web/pkg/site_wasm_bg.wasm

echo "Gallery WASM built at web/pkg/site_wasm_bg.wasm ($(du -h web/pkg/site_wasm_bg.wasm | cut -f1))"
