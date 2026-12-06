#!/usr/bin/env bash
set -euo pipefail

# Build a self-contained, blog-ready pure-SVG DPC gizmo bundle in dist/dpc/
# containing ONLY gizmo-core (no wgpu) + gizmo-dpc (SVG mode).

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/dist/dpc"
cd "$ROOT"

rm -rf "$OUT"
mkdir -p "$OUT/assets"

wasm-pack build crates/site-wasm \
  --target web \
  --release \
  --out-dir "$OUT/pkg" \
  -- --no-default-features --features dpc-svg "$@"

wasm-opt -Oz \
  --enable-bulk-memory \
  --enable-nontrapping-float-to-int \
  --enable-sign-ext \
  --enable-mutable-globals \
  --enable-reference-types \
  --enable-multivalue \
  -o "$OUT/pkg/site_wasm_bg.wasm" "$OUT/pkg/site_wasm_bg.wasm"

rm -f "$OUT/pkg/.gitignore" "$OUT/pkg/package.json" "$OUT/pkg/README.md"

cp web/gizmo.css web/gizmo-host.js "$OUT/"
cp \
  web/assets/dpc-coincidence1.network.json \
  web/assets/dpc-coincidence1-neuron.svg \
  web/assets/dpc-coincidence1-neuron.keyframes.json \
  web/assets/dpc-coincidence1-timeline.svg \
  web/assets/dpc-coincidence1-timeline.keyframes.json \
  web/assets/dpc-coincidence2.network.json \
  web/assets/dpc-coincidence2-neuron.svg \
  web/assets/dpc-coincidence2-neuron.keyframes.json \
  web/assets/dpc-coincidence2-timeline.svg \
  web/assets/dpc-coincidence2-timeline.keyframes.json \
  web/assets/dpc-sequence1.network.json \
  web/assets/dpc-sequence1-neuron.svg \
  web/assets/dpc-sequence1-neuron.keyframes.json \
  web/assets/dpc-sequence1-timeline.svg \
  web/assets/dpc-sequence1-timeline.keyframes.json \
  web/assets/dpc-sequence2.network.json \
  web/assets/dpc-neuron.svg \
  web/assets/dpc-neuron.keyframes.json \
  web/assets/dpc-timeline.svg \
  web/assets/dpc-timeline.keyframes.json \
  "$OUT/assets/"

cat > "$OUT/index.html" <<'EOF'
<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>DPC Sequence Detector — Standalone Embed</title>
  <link rel="stylesheet" href="gizmo.css">
  <style>
    body {
      margin: 0 auto;
      padding: 2rem 1.25rem;
      max-width: 820px;
      font-family: system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
      line-height: 1.6;
      background: var(--gizmo-surface);
      color: var(--gizmo-text);
    }
  </style>
  <script type="module" src="gizmo-host.js"></script>
</head>
<body>
  <script type="application/json" data-gizmo="dpc-svg#seq">
  {
    "config": "assets/dpc-sequence2.network.json",
    "export": true,
    "views": {
      "neuron":   { "svg": "assets/dpc-neuron.svg",   "keyframes": "assets/dpc-neuron.keyframes.json" },
      "timeline": { "svg": "assets/dpc-timeline.svg", "keyframes": "assets/dpc-timeline.keyframes.json" }
    }
  }
  </script>

  <figure class="gizmo">
    <div class="gizmo-panels" style="grid-template-columns: minmax(190px, 220fr) minmax(300px, 540fr);">
      <div
        class="gizmo-panel"
        style="aspect-ratio: 220 / 380; background: #ffffff; border: 1px solid var(--gizmo-border);"
        data-gizmo="dpc-svg#seq"
        data-view="neuron"
      ></div>
      <div
        class="gizmo-panel"
        style="aspect-ratio: 540 / 380; background: #ffffff; border: 1px solid var(--gizmo-border);"
        data-gizmo="dpc-svg#seq"
        data-view="timeline"
      ></div>
    </div>
    <div class="gizmo-metrics" data-gizmo="dpc-svg#seq"></div>
    <div class="gizmo-controls" data-gizmo="dpc-svg#seq">
      <label>Plateau <input type="range" data-ui-value="plateau_ms" data-unit="ms" min="15" max="220" step="5" value="100"></label>
      <label>PSP <input type="range" data-ui-value="psp_ms" data-unit="ms" min="1" max="15" step="0.5" value="3"></label>
      <label>Time warp <input type="range" data-ui-value="time_warp" min="0.4" max="2.0" step="0.05" value="1.0"></label>
      <label>Shift B <input type="range" data-ui-value="jitter_b" data-unit="ms" min="-100" max="100" step="2" value="0"></label>
      <label>Speed <input type="range" data-ui-value="play_speed" min="0" max="2.5" step="0.1" value="1.0"></label>
      <button type="button" data-action="reverse">Reverse Order</button>
      <button type="button" data-action="pause">Pause</button>
      <button type="button" data-action="reset">Reset</button>
    </div>
    <figcaption>
      Dendritic Plateau Computation sequence detector (A → B → C).
      Drag any input lane left/right to shift spike timing, or drag a compartment lane to scrub the playhead.
    </figcaption>
  </figure>
</body>
</html>
EOF

RAW_KB=$(du -k "$OUT/pkg/site_wasm_bg.wasm" | cut -f1)
GZ_BYTES=$(gzip -c "$OUT/pkg/site_wasm_bg.wasm" | wc -c | tr -d ' ')
echo "Standalone DPC bundle built in dist/dpc/ (WASM: ${RAW_KB} KB raw, $((GZ_BYTES / 1024)) KB gzipped)"
