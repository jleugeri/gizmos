import json
import tempfile
import unittest
from pathlib import Path

from new_gizmo import scaffold


class TestNewGizmo(unittest.TestCase):
    def test_workspace_svg_scaffold(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            created = scaffold("pendulum", "svg", root)
            self.assertTrue((root / "crates/gizmo-pendulum/Cargo.toml").exists())
            lib_rs = (root / "crates/gizmo-pendulum/src/lib.rs").read_text()
            self.assertIn("pub struct PendulumGizmo", lib_rs)
            self.assertIn("fn state(&self, view_id: &str) -> Option<State>", lib_rs)
            self.assertNotIn("wgpu", lib_rs)

            kf = json.loads((root / "web/assets/pendulum.keyframes.json").read_text())
            self.assertIn("active", kf["keys"])
            self.assertEqual(len(created), 5)

    def test_workspace_gpu_and_hybrid_scaffold(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            scaffold("heat-map", "gpu", root)
            self.assertTrue((root / "crates/gizmo-heat-map/src/shader.wgsl").exists())
            self.assertIn("FullscreenPass", (root / "crates/gizmo-heat-map/src/lib.rs").read_text())

            scaffold("cart-pole", "hybrid", root)
            cargo = (root / "crates/gizmo-cart-pole/Cargo.toml").read_text()
            self.assertIn("gizmo-plot", cargo)
            self.assertTrue((root / "web/assets/cart-pole.keyframes.json").exists())

    def test_standalone_blog_module_scaffold(self):
        with tempfile.TemporaryDirectory() as tmp:
            blog_dir = Path(tmp) / "blog-gizmos"
            scaffold("my-sim", "svg", Path(tmp), standalone_dir=blog_dir)
            self.assertTrue((blog_dir / "src/my_sim.rs").exists())
            self.assertTrue((blog_dir / "assets/my-sim.src.svg").exists())
            self.assertTrue((blog_dir / "assets/my-sim.svg").exists())
            self.assertTrue((blog_dir / "assets/my-sim.keyframes.json").exists())


if __name__ == "__main__":
    unittest.main()
