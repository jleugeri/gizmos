#!/usr/bin/env python3
"""Compile a multi-layer Inkscape SVG (or multiple SVGs) into a clean runtime SVG
and a sparse orthogonal `*.keyframes.json` file for `gizmo-core::Keyframes`.

Layer naming convention inside one Inkscape SVG:
  - Normal layers (e.g. `base`, `background`, `labels`) form the exported runtime SVG.
  - Keyframe layers are named:
        key:<key_name>:<stop_name>=<coord>
    or shorthand:
        key:<key_name>=<coord>
    Put copies of ONLY the elements that change inside each `key:` layer, keeping
    their `inkscape:label` (or `id`) matching the corresponding element in the base
    layers. If a key has only one stop (e.g. `key:seg_a:active=1`), a `"base"` stop
    at `coord = 0.0` is synthesized automatically from the base element's values.

Usage:
  uv run tools/svg_keyframes.py neuron.src.svg -o web/assets/dpc-neuron
  uv run tools/svg_keyframes.py base.svg --stop seg_a:active=1:seg_a_active.svg -o out/neuron
"""

from __future__ import annotations

import argparse
import copy
import json
import math
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

SVG_NS = "http://www.w3.org/2000/svg"
INKSCAPE_NS = "http://www.inkscape.org/namespaces/inkscape"
SODIPODI_NS = "http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd"
XLINK_NS = "http://www.w3.org/1999/xlink"

ET.register_namespace("", SVG_NS)
ET.register_namespace("xlink", XLINK_NS)

COLOR_ATTRS = ("fill", "stroke", "stop-color")
SCALAR_ATTRS = (
    "opacity",
    "stroke-width",
    "r",
    "rx",
    "ry",
    "cx",
    "cy",
    "x",
    "y",
    "width",
    "height",
    "font-size",
)

NAMED_COLORS: dict[str, tuple[float, float, float, float]] = {
    "black": (0.0, 0.0, 0.0, 1.0),
    "white": (1.0, 1.0, 1.0, 1.0),
    "red": (1.0, 0.0, 0.0, 1.0),
    "green": (0.0, 0.502, 0.0, 1.0),
    "blue": (0.0, 0.0, 1.0, 1.0),
    "yellow": (1.0, 1.0, 0.0, 1.0),
    "cyan": (0.0, 1.0, 1.0, 1.0),
    "magenta": (1.0, 0.0, 1.0, 1.0),
    "gray": (0.502, 0.502, 0.502, 1.0),
    "grey": (0.502, 0.502, 0.502, 1.0),
    "orange": (1.0, 0.647, 0.0, 1.0),
    "purple": (0.502, 0.0, 0.502, 1.0),
    "transparent": (0.0, 0.0, 0.0, 0.0),
}

LAYER_RE = re.compile(r"^key:([A-Za-z0-9_-]+)(?::([A-Za-z0-9_-]+))?=([-+]?\d*\.?\d+)$")
TRANSFORM_RE = re.compile(r"([a-zA-Z]+)\s*\(([^)]*)\)")
NUM_RE = re.compile(r"[-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?")


def local_tag(tag: str) -> str:
    return tag.split("}", 1)[1] if "}" in tag else tag


def parse_style(style_str: str | None) -> dict[str, str]:
    out: dict[str, str] = {}
    if not style_str:
        return out
    for part in style_str.split(";"):
        if ":" not in part:
            continue
        k, v = part.split(":", 1)
        k = k.strip()
        v = v.strip()
        if k:
            out[k] = v
    return out


def format_style(style: dict[str, str]) -> str:
    return ";".join(f"{k}:{v}" for k, v in style.items())


def get_prop(el: ET.Element, name: str) -> str | None:
    style = parse_style(el.get("style"))
    if name in style:
        return style[name]
    return el.get(name)


def parse_float(val: str | None) -> float | None:
    if val is None:
        return None
    m = NUM_RE.match(val.strip())
    return float(m.group(0)) if m else None


def parse_color(val: str | None, alpha_override: float | None = None) -> list[float] | None:
    if val is None:
        return None
    s = val.strip().lower()
    if s in ("none", "transparent"):
        return [0.0, 0.0, 0.0, 0.0]
    if s in NAMED_COLORS:
        r, g, b, a = NAMED_COLORS[s]
        if alpha_override is not None:
            a *= alpha_override
        return [round(r, 4), round(g, 4), round(b, 4), round(a, 4)]
    if s.startswith("#"):
        h = s[1:]
        if len(h) == 3:
            r, g, b = (int(c * 2, 16) / 255.0 for c in h)
            a = 1.0
        elif len(h) == 6:
            r = int(h[0:2], 16) / 255.0
            g = int(h[2:4], 16) / 255.0
            b = int(h[4:6], 16) / 255.0
            a = 1.0
        elif len(h) == 8:
            r = int(h[0:2], 16) / 255.0
            g = int(h[2:4], 16) / 255.0
            b = int(h[4:6], 16) / 255.0
            a = int(h[6:8], 16) / 255.0
        else:
            return None
        if alpha_override is not None:
            a *= alpha_override
        return [round(r, 4), round(g, 4), round(b, 4), round(a, 4)]
    if s.startswith("rgb"):
        nums = [float(x) for x in NUM_RE.findall(s)]
        if len(nums) >= 3:
            r, g, b = nums[0] / 255.0, nums[1] / 255.0, nums[2] / 255.0
            a = nums[3] if len(nums) >= 4 else 1.0
            if alpha_override is not None:
                a *= alpha_override
            return [round(r, 4), round(g, 4), round(b, 4), round(a, 4)]
    return None


def mat_mul(
    m1: tuple[float, float, float, float, float, float],
    m2: tuple[float, float, float, float, float, float],
) -> tuple[float, float, float, float, float, float]:
    a1, b1, c1, d1, e1, f1 = m1
    a2, b2, c2, d2, e2, f2 = m2
    return (
        a1 * a2 + c1 * b2,
        b1 * a2 + d1 * b2,
        a1 * c2 + c1 * d2,
        b1 * c2 + d1 * d2,
        a1 * e2 + c1 * f2 + e1,
        b1 * e2 + d1 * f2 + f1,
    )


def parse_transform(tr_str: str | None) -> dict[str, float]:
    """Compose an SVG transform chain and decompose it into {tx, ty, rot, sx, sy, px, py}."""
    m = (1.0, 0.0, 0.0, 1.0, 0.0, 0.0)
    if not tr_str:
        return {"tx": 0.0, "ty": 0.0, "rot": 0.0, "sx": 1.0, "sy": 1.0, "px": 0.0, "py": 0.0}
    for fn, raw_args in TRANSFORM_RE.findall(tr_str):
        args = [float(x) for x in NUM_RE.findall(raw_args)]
        fn = fn.lower()
        if fn == "translate" and len(args) >= 1:
            tx = args[0]
            ty = args[1] if len(args) >= 2 else 0.0
            m = mat_mul(m, (1.0, 0.0, 0.0, 1.0, tx, ty))
        elif fn == "scale" and len(args) >= 1:
            sx = args[0]
            sy = args[1] if len(args) >= 2 else sx
            m = mat_mul(m, (sx, 0.0, 0.0, sy, 0.0, 0.0))
        elif fn == "rotate" and len(args) >= 1:
            rad = math.radians(args[0])
            co, si = math.cos(rad), math.sin(rad)
            if len(args) >= 3:
                cx, cy = args[1], args[2]
                m = mat_mul(m, (1.0, 0.0, 0.0, 1.0, cx, cy))
                m = mat_mul(m, (co, si, -si, co, 0.0, 0.0))
                m = mat_mul(m, (1.0, 0.0, 0.0, 1.0, -cx, -cy))
            else:
                m = mat_mul(m, (co, si, -si, co, 0.0, 0.0))
        elif fn == "matrix" and len(args) >= 6:
            m = mat_mul(m, (args[0], args[1], args[2], args[3], args[4], args[5]))
    a, b, c, d, e, f = m
    sx = math.hypot(a, b)
    rot = math.degrees(math.atan2(b, a)) if sx > 1e-8 else 0.0
    det = a * d - b * c
    sy = (det / sx) if sx > 1e-8 else math.hypot(c, d)
    return {
        "tx": round(e, 3),
        "ty": round(f, 3),
        "rot": round(rot, 3),
        "sx": round(sx, 4),
        "sy": round(sy, 4),
        "px": 0.0,
        "py": 0.0,
    }


def extract_props(el: ET.Element) -> dict[str, object]:
    """Extract interpolatable SVG properties from an element (attributes + inline style)."""
    props: dict[str, object] = {}

    for attr in COLOR_ATTRS:
        raw = get_prop(el, attr)
        if raw is not None:
            op_name = f"{attr}-opacity" if attr in ("fill", "stroke") else "stop-opacity"
            op_val = parse_float(get_prop(el, op_name))
            col = parse_color(raw, op_val)
            if col is not None:
                props[attr] = col

    for attr in SCALAR_ATTRS:
        raw = get_prop(el, attr)
        if raw is not None:
            val = parse_float(raw)
            if val is not None:
                props[attr] = round(val, 4)

    tr_raw = el.get("transform")
    if tr_raw is not None:
        props["transform"] = parse_transform(tr_raw)

    return props


def values_close(a: object, b: object, eps: float = 1e-3) -> bool:
    if type(a) is not type(b):
        return False
    if isinstance(a, (int, float)) and isinstance(b, (int, float)):
        return abs(a - b) <= eps
    if isinstance(a, list) and isinstance(b, list):
        return len(a) == len(b) and all(abs(x - y) <= eps for x, y in zip(a, b))
    if isinstance(a, dict) and isinstance(b, dict):
        return a.keys() == b.keys() and all(abs(a[k] - b[k]) <= eps for k in a)
    return a == b


def element_match_key(el: ET.Element) -> str | None:
    """Stable identifier for matching elements across Inkscape layers.
    Prefers `data-target` or `inkscape:label` (which Inkscape preserves on duplicate),
    falling back to `id`.
    """
    return (
        el.get("data-target")
        or el.get(f"{{{INKSCAPE_NS}}}label")
        or el.get("id")
    )


def index_elements(roots: list[ET.Element]) -> dict[str, ET.Element]:
    """Map match key -> element for all descendant elements."""
    out: dict[str, ET.Element] = {}
    for root in roots:
        for el in root.iter():
            if el is root and el.get(f"{{{INKSCAPE_NS}}}groupmode") == "layer":
                continue
            key = element_match_key(el)
            if key:
                out[key] = el
            el_id = el.get("id")
            if el_id and el_id not in out:
                out[el_id] = el
    return out


def strip_editor_metadata(root: ET.Element) -> None:
    """Remove Inkscape/Sodipodi metadata elements and editor-only attributes."""
    for parent in list(root.iter()):
        for child in list(parent):
            tag = local_tag(child.tag)
            if child.tag.startswith(f"{{{SODIPODI_NS}}}") or tag == "metadata":
                parent.remove(child)
    for el in root.iter():
        for attr in list(el.attrib):
            if attr.startswith(f"{{{INKSCAPE_NS}}}") or attr.startswith(f"{{{SODIPODI_NS}}}"):
                del el.attrib[attr]


def lift_animated_styles(el: ET.Element, animated_attrs: set[str]) -> None:
    """Move animated properties out of inline `style="..."` into SVG presentation attributes
    so browser `setAttribute()` is never shadowed by inline CSS specificity.
    """
    style = parse_style(el.get("style"))
    if not style:
        return
    changed = False
    for attr in animated_attrs:
        if attr in style:
            val = style.pop(attr)
            if attr not in el.attrib:
                el.set(attr, val)
            changed = True
        if attr in ("fill", "stroke"):
            op_attr = f"{attr}-opacity"
            if op_attr in style:
                val = style.pop(op_attr)
                if op_attr not in el.attrib:
                    el.set(op_attr, val)
                changed = True
    if changed:
        if style:
            el.set("style", format_style(style))
        else:
            del el.attrib["style"]


def normalize_rgba_transparent_pair(
    base_val: object, stop_val: object
) -> tuple[object, object]:
    """When one color is transparent (`alpha == 0`) and the other is opaque, copy RGB
    from the opaque side so interpolation fades cleanly without drifting through black.
    """
    if (
        isinstance(base_val, list)
        and isinstance(stop_val, list)
        and len(base_val) == 4
        and len(stop_val) == 4
    ):
        if base_val[3] == 0.0 and stop_val[3] > 0.0:
            return [stop_val[0], stop_val[1], stop_val[2], 0.0], stop_val
        if stop_val[3] == 0.0 and base_val[3] > 0.0:
            return base_val, [base_val[0], base_val[1], base_val[2], 0.0]
    return base_val, stop_val


def compile_multilayer_svg(
    src_tree: ET.ElementTree,
    extra_stops: list[tuple[str, str, float, Path]] | None = None,
) -> tuple[ET.ElementTree, dict[str, object]]:
    """Compile an Inkscape SVG tree into `(clean_svg_tree, keyframes_dict)`."""
    runtime_tree = copy.deepcopy(src_tree)
    root = runtime_tree.getroot()

    base_layers: list[ET.Element] = []
    key_layers: list[tuple[str, str, float, ET.Element]] = []

    for child in list(root):
        if local_tag(child.tag) == "g":
            label = child.get(f"{{{INKSCAPE_NS}}}label") or child.get("id") or ""
            m = LAYER_RE.match(label.strip())
            if m:
                key_name = m.group(1)
                coord = float(m.group(3))
                stop_name = m.group(2) or f"s{m.group(3)}"
                key_layers.append((key_name, stop_name, coord, child))
                root.remove(child)
                continue
        base_layers.append(child)

    # Index base elements and assign stable runtime IDs
    base_map = index_elements(base_layers)
    base_props_cache: dict[int, dict[str, object]] = {}

    def get_base_props(el: ET.Element) -> dict[str, object]:
        eid = id(el)
        if eid not in base_props_cache:
            base_props_cache[eid] = extract_props(el)
        return base_props_cache[eid]

    # Collect (key_name, stop_name, coord, matched_elements_map)
    stop_sources: list[tuple[str, str, float, dict[str, ET.Element]]] = []
    for key_name, stop_name, coord, layer_el in key_layers:
        stop_sources.append((key_name, stop_name, coord, index_elements([layer_el])))

    for key_name, stop_name, coord, path in extra_stops or []:
        stop_tree = ET.parse(path)
        stop_sources.append((key_name, stop_name, coord, index_elements([stop_tree.getroot()])))

    base_out: dict[str, object] = {}
    keys_out: dict[str, list[dict[str, object]]] = {}
    animated_attrs_by_el: dict[int, tuple[ET.Element, set[str]]] = {}

    for key_name, stop_name, coord, stop_map in stop_sources:
        stop_values: dict[str, object] = {}
        seen_base_ids: set[int] = set()

        for match_key, stop_el in stop_map.items():
            base_el = base_map.get(match_key)
            if base_el is None or id(base_el) in seen_base_ids:
                continue
            seen_base_ids.add(id(base_el))

            # Ensure base element has a clean runtime ID matching its label/id
            runtime_id = base_el.get("id") or match_key
            base_el.set("id", runtime_id)

            b_props = get_base_props(base_el)
            s_props = extract_props(stop_el)
            all_attrs = sorted(set(b_props.keys()) | set(s_props.keys()))

            for attr in all_attrs:
                if attr not in s_props:
                    continue
                s_val = s_props[attr]
                if attr in b_props:
                    b_val = b_props[attr]
                elif attr == "opacity":
                    b_val = 1.0
                elif attr == "transform":
                    b_val = parse_transform(None)
                else:
                    continue

                b_val, s_val = normalize_rgba_transparent_pair(b_val, s_val)
                if values_close(b_val, s_val):
                    continue

                param_key = f"{runtime_id}.{attr}"
                base_out.setdefault(param_key, b_val)
                stop_values[param_key] = s_val
                entry = animated_attrs_by_el.setdefault(id(base_el), (base_el, set()))
                entry[1].add(attr)

        keys_out.setdefault(key_name, []).append(
            {"name": stop_name, "coord": coord, "values": stop_values}
        )

    # For any key that defines only 1 stop (e.g. only `active=1`), synthesize a `"base"` stop
    # at coord 0.0 using the base values of the parameters touched by that key.
    for key_name, stops in keys_out.items():
        if len(stops) == 1 and abs(float(stops[0]["coord"])) > 1e-6:
            touched_keys = stops[0]["values"].keys()
            base_stop_vals = {k: base_out[k] for k in touched_keys if k in base_out}
            stops.insert(0, {"name": "base", "coord": 0.0, "values": base_stop_vals})
        stops.sort(key=lambda s: float(s["coord"]))

    # Lift animated inline styles to presentation attributes and strip editor metadata
    for base_el, attrs in animated_attrs_by_el.values():
        lift_animated_styles(base_el, attrs)
    strip_editor_metadata(root)

    keyframes_doc: dict[str, object] = {
        "base": base_out,
        "keys": keys_out,
    }
    return runtime_tree, keyframes_doc


def parse_stop_arg(spec: str) -> tuple[str, str, float, Path]:
    """Parse `key:stop=coord:path/to/file.svg` or `key=coord:path/to/file.svg`."""
    head, sep, path_str = spec.rpartition(":")
    if not sep or "=" not in head:
        raise argparse.ArgumentTypeError(
            f"Invalid --stop '{spec}'; expected key:stop=coord:file.svg"
        )
    lhs, coord_str = head.rsplit("=", 1)
    coord = float(coord_str)
    if ":" in lhs:
        key_name, stop_name = lhs.split(":", 1)
    else:
        key_name, stop_name = lhs, f"s{coord_str}"
    return key_name, stop_name, coord, Path(path_str)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Compile a multi-layer Inkscape SVG into runtime SVG + keyframes JSON."
    )
    parser.add_argument("input", type=Path, help="Source Inkscape SVG file")
    parser.add_argument(
        "-o",
        "--out",
        type=Path,
        required=True,
        help="Output stem (writes <out>.svg and <out>.keyframes.json)",
    )
    parser.add_argument(
        "--stop",
        action="append",
        default=[],
        help="Optional extra SVG file stop: key:stop=coord:file.svg",
    )
    args = parser.parse_args(argv)

    extra_stops = [parse_stop_arg(s) for s in args.stop]
    src_tree = ET.parse(args.input)
    runtime_tree, keyframes_doc = compile_multilayer_svg(src_tree, extra_stops)

    out_svg = args.out.with_suffix(".svg")
    out_json = args.out.with_suffix(".keyframes.json")
    out_svg.parent.mkdir(parents=True, exist_ok=True)

    ET.indent(runtime_tree, space="  ")
    runtime_tree.write(out_svg, encoding="utf-8", xml_declaration=False)
    out_json.write_text(json.dumps(keyframes_doc, indent=2) + "\n", encoding="utf-8")

    n_keys = len(keyframes_doc["keys"])
    n_params = len(keyframes_doc["base"])
    print(f"Wrote {out_svg} and {out_json} ({n_keys} keys, {n_params} animated params)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
