import json
import tempfile
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path

from svg_keyframes import compile_multilayer_svg, main, parse_transform

SAMPLE_INKSCAPE_SVG = """<svg xmlns="http://www.w3.org/2000/svg"
     xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape"
     xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd"
     viewBox="0 0 200 200">
  <sodipodi:namedview pagecolor="#ffffff"/>
  <metadata>editor info</metadata>

  <g inkscape:groupmode="layer" inkscape:label="base" id="layer-base">
    <rect id="seg-a" inkscape:label="seg-a" x="40" y="20" width="40" height="80"
          style="fill:#d3d7cf;stroke:#000000;stroke-width:2;opacity:1"/>
    <circle id="glow-a" inkscape:label="glow-a" cx="60" cy="60" r="30"
            style="fill:#26a269;opacity:0"/>
    <g id="arm" inkscape:label="arm" transform="translate(100,100)">
      <rect id="link" x="0" y="-5" width="60" height="10" fill="#38bdf8"/>
    </g>
  </g>

  <g inkscape:groupmode="layer" inkscape:label="key:seg_a:active=1" id="layer-k1">
    <rect id="seg-a-copy" inkscape:label="seg-a" x="40" y="20" width="40" height="80"
          style="fill:#26a269;stroke:#000000;stroke-width:3.5;opacity:1"/>
    <circle id="glow-a-copy" inkscape:label="glow-a" cx="60" cy="60" r="30"
            style="fill:#26a269;opacity:0.75"/>
  </g>

  <g inkscape:groupmode="layer" inkscape:label="key:rotate:neg=-90" id="layer-k2">
    <g id="arm-copy1" inkscape:label="arm" transform="translate(100,100) rotate(-90)"/>
  </g>
  <g inkscape:groupmode="layer" inkscape:label="key:rotate:pos=90" id="layer-k3">
    <g id="arm-copy2" inkscape:label="arm" transform="translate(100,100) rotate(90)"/>
  </g>
</svg>
"""


class TestSvgKeyframes(unittest.TestCase):
    def test_multilayer_compile_strips_layers_lifts_styles_and_synthesizes_base_stop(self):
        tree = ET.ElementTree(ET.fromstring(SAMPLE_INKSCAPE_SVG))
        clean_tree, kf = compile_multilayer_svg(tree)
        root = clean_tree.getroot()

        # Keyframe layers and editor metadata removed from runtime SVG
        ids = {el.get("id") for el in root.iter() if el.get("id")}
        self.assertIn("seg-a", ids)
        self.assertNotIn("layer-k1", ids)
        self.assertNotIn("seg-a-copy", ids)
        self.assertIsNone(root.find("{http://www.w3.org/2000/svg}metadata"))

        # Animated properties lifted out of inline style so setAttribute works
        seg_el = next(el for el in root.iter() if el.get("id") == "seg-a")
        self.assertEqual(seg_el.get("fill"), "#d3d7cf")
        self.assertNotIn("fill:", seg_el.get("style") or "")
        self.assertIn("stroke:#000000", seg_el.get("style") or "")

        # Single-stop key `seg_a` gets synthesized base stop at 0.0
        seg_stops = kf["keys"]["seg_a"]
        self.assertEqual([s["coord"] for s in seg_stops], [0.0, 1.0])
        self.assertEqual(seg_stops[0]["name"], "base")
        self.assertEqual(seg_stops[1]["name"], "active")
        self.assertAlmostEqual(seg_stops[1]["values"]["glow-a.opacity"], 0.75, places=3)
        self.assertAlmostEqual(seg_stops[1]["values"]["seg-a.stroke-width"], 3.5, places=3)
        # Unchanged stroke color was not included in sparse diff
        self.assertNotIn("seg-a.stroke", seg_stops[1]["values"])

        # Multi-stop key `rotate` keeps exact stops without synthesizing 0.0
        rot_stops = kf["keys"]["rotate"]
        self.assertEqual([s["coord"] for s in rot_stops], [-90.0, 90.0])
        self.assertAlmostEqual(rot_stops[0]["values"]["arm.transform"]["rot"], -90.0, places=2)
        self.assertAlmostEqual(rot_stops[1]["values"]["arm.transform"]["rot"], 90.0, places=2)
        self.assertAlmostEqual(rot_stops[1]["values"]["arm.transform"]["tx"], 100.0, places=2)

    def test_matrix_transform_decomposition(self):
        # 90-degree CCW rotation + translation (20, 30) + scale (2, 1.5)
        tr = parse_transform("matrix(0,2,-1.5,0,20,30)")
        self.assertAlmostEqual(tr["tx"], 20.0, places=2)
        self.assertAlmostEqual(tr["ty"], 30.0, places=2)
        self.assertAlmostEqual(tr["rot"], 90.0, places=2)
        self.assertAlmostEqual(tr["sx"], 2.0, places=3)
        self.assertAlmostEqual(tr["sy"], 1.5, places=3)

    def test_cli_writes_valid_files(self):
        with tempfile.TemporaryDirectory() as tmp:
            src = Path(tmp) / "src.svg"
            src.write_text(SAMPLE_INKSCAPE_SVG, encoding="utf-8")
            out_stem = Path(tmp) / "out" / "demo"
            rc = main([str(src), "-o", str(out_stem)])
            self.assertEqual(rc, 0)
            self.assertTrue(out_stem.with_suffix(".svg").exists())
            parsed = json.loads(out_stem.with_suffix(".keyframes.json").read_text())
            self.assertIn("seg_a", parsed["keys"])
            self.assertIn("rotate", parsed["keys"])


if __name__ == "__main__":
    unittest.main()
