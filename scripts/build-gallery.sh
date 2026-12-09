#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

# gizmos' built-in engines, one site-wasm build each: "feature engine-dir out-name". Engines from
# other repositories come from studio.toml (below).
ENGINES=(
  "player player site_wasm"
)

for spec in "${ENGINES[@]}"; do
  read -r feature dir name <<<"$spec"
  out="web/engines/${dir}/pkg"
  echo "==> Building ${feature} -> ${out}/${name}.js"
  wasm-pack build crates/site-wasm --target web --release --out-dir "../../${out}" --out-name "${name}" \
    -- --no-default-features --features "${feature}"
  wasm-opt -Oz \
    --enable-bulk-memory \
    --enable-nontrapping-float-to-int \
    --enable-sign-ext \
    --enable-mutable-globals \
    --enable-reference-types \
    --enable-multivalue \
    -o "${out}/${name}_bg.wasm" "${out}/${name}_bg.wasm"
  echo "    ${feature}: $(du -h "${out}/${name}_bg.wasm" | cut -f1)"
done

# Example projects (examples/<name>/): each bundled as a deploy tree under web/examples/<name>/.
for ex in examples/*/; do
  name="$(basename "$ex")"
  echo "==> Bundling example ${name}"
  rm -rf "web/examples/${name}" && mkdir -p "web/examples/${name}"
  cargo run -q -p gizmo-cli -- bundle "$ex" --tar "web/examples/${name}.tar"
  tar -xf "web/examples/${name}.tar" -C "web/examples/${name}" && rm "web/examples/${name}.tar"
done

# Studio (studio/): its WASM module and the plugins' UI files.
"$ROOT/scripts/build-studio.sh"
