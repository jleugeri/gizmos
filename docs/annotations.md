# Annotations: overlays for `svg` views

An `svg` view can draw an **annotation overlay** above its SVG: notes (pop-up explanations),
TeX labels, lines and arrows, rectangles, and axes with ticks for figures. Annotations are
declared in the view's `keyframes.json` and animated by any engine (state machine, inspector,
trace player) through ordinary keyframe keys, so they need no Rust code.

```json
{
  "base": { "@ann:n2.visible": 0 },
  "keys": {
    "ann(n2)":        [{ "name": "hidden", "coord": 0, "values": { "@ann:n2.visible": 0 } },
                       { "name": "shown",  "coord": 1, "values": { "@ann:n2.visible": 1 } }],
    "ann(n2):active": [{ "name": "closed", "coord": 0, "values": { "@ann:n2.active": 0 } },
                       { "name": "open",   "coord": 1, "values": { "@ann:n2.active": 1 } }]
  },
  "annotations": [
    { "id": "n2", "kind": "note", "at": [120, 150], "text": "$M_{\\mathrm{set}}$ pulls $F$ up." },
    { "id": "x",  "kind": "axis", "from": [40, 260], "to": [400, 260], "domain": [0, 10],
      "step": 2, "label": "t\\,[\\mathrm{ns}]" }
  ]
}
```

A state of a state machine then just sets `ann(n2)` and `ann(n2):active` to 1.

## Coordinates and sizes

All positions and lengths (`at`, `from`, `to`, `points`, `size`, `width`, ...) are in the SVG's
**viewBox units**, so annotations scale with the figure. The overlay tracks the SVG's rendered
viewBox, so letterboxing is handled.

## Common fields

| field | meaning |
|---|---|
| `id` | required, unique; used in `@ann:<id>.<prop>` targets |
| `kind` | `note`, `label` (alias `text`), `line`, `arrow`, `rect`, `axis` (default `label`) |
| `visible` | initial visibility (default `true`) |
| `opacity` | initial opacity (default 1) |
| `color` | text / stroke colour |
| `class` | extra CSS class (labels) |

Text comes in two forms: `tex` is a whole TeX math expression; `text` is plain text with inline
`$...$` math. Both may contain `{}`, replaced by the animated `value` (rounded to `decimals`).
TeX renders with KaTeX when the page loads it (`window.katex`; pass `"katex_css": "<url>"` in
the view config if the stylesheet is not a `<link>` on the page), otherwise with a small
built-in renderer (sub/superscripts, `\overline`, `\mathrm`, Greek, common symbols).

## Kinds

- **`note`**: a marker at `at` with a pop-up bubble. Closed, it is a subdued circled "?!";
  open (`active`), the marker pulses and the bubble shows with a red frame and a leader line.
  Hovering a closed note peeks at its text, a click opens it, × closes it. These clicks are
  local to the viewer and last until the scene next changes any note's `visible` / `active`
  (e.g. the next step). The bubble is nudged to stay inside the figure. Options: `active`, `place` (`auto`, `ne`, `nw`, `se`, `sw`),
  `size` (11.5), `max_width` (240), `marker` radius (9), `gap_x` / `gap_y` (28 / 22).
- **`label`**: text at `at`. `anchor` names the point of the text box placed at `at`
  (`c`, `n`, `s`, `e`, `w`, `ne`, `nw`, `se`, `sw`; default `c`), `rotate` (degrees),
  `size` (12), `weight`, `box` (white backing).
- **`line`** / **`arrow`**: polyline `points` (or `from` / `to`); `width` (1.2), `dash`,
  `head` (`none`, `start`, `end`, `both`; arrows default to `end`), `head_size`.
- **`rect`**: top-left `at`, `size: [w, h]`, `rx`, `fill`, `width`, `dash`.
- **`axis`**: a line `from` → `to` mapping `domain: [v0, v1]`. Ticks are `ticks: [v, ...]`
  or `[{ "at": v, "tex": "..." }, ...]`, or generated every `step` (automatic when omitted;
  `"ticks": false` for none). `side` (`left` / `right` of the direction of travel; by
  default below horizontal and left of vertical axes), `tick_len` (4), `gap` (3), `size` (10),
  `decimals`, `tick_labels: false`, `grid` (grid-line length into the plot), `grid_color`,
  `arrow`, and `label` (a TeX string, or `{ tex | text, offset, rotate, at, size }`).

## Animated properties

Keyframe values may target `@ann:<id>.<prop>` with `prop` one of:

| prop | effect |
|---|---|
| `visible` | 0 hides, 1 shows (fractions fade) |
| `opacity` | multiplies visibility |
| `active` | note open (≥ 0.5) or closed |
| `x`, `y` | move the annotation (labels, notes, lines, rects) |
| `value` | number substituted for `{}` in the text |
| `rotate` | label rotation in degrees |

By convention a schem export names the keys `ann(<id>)` (visibility) and `ann(<id>):active`.
`gizmo validate` checks annotation ids, kinds, required fields and `@ann:` targets.

## Using the renderer elsewhere

The renderer is a self-contained section of `web/gizmo-host.js` (between `>>> gizmo-annotations`
and `<<< gizmo-annotations`) that defines `globalThis.GizmoAnnotations.createAnnotationLayer`.
`cmos-gizmos` vendors it for its schematic editor, so annotations look the same while editing.
