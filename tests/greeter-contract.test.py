#!/usr/bin/env python3
"""Keep the layer-shell contract of the bsm greeter explicit: what it asks of the compositor, what it never holds."""

from pathlib import Path
import re
import unittest


ROOT = Path(__file__).resolve().parents[1]


def source(path):
    return (ROOT / path).read_text()


class GreeterContractTest(unittest.TestCase):
    def test_surfaces_are_overlay_layer_surfaces_on_every_edge(self):
        layer = source("crates/ui/src/layer_surface.rs")
        self.assertIn("Layer::Overlay", layer)
        self.assertIn("Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT", layer)
        self.assertIn("set_exclusive_zone(-1)", layer)
        self.assertIn("set_size(0, 0)", layer)

    def test_only_the_first_output_takes_the_keyboard(self):
        layer = source("crates/ui/src/layer_surface.rs")
        arrange = layer[layer.index("fn arrange") :]
        arrange = arrange[: arrange.index("fn outputs_changed")]
        self.assertIn("KeyboardInteractivity::Exclusive", arrange)
        self.assertIn("KeyboardInteractivity::None", arrange)
        self.assertRegex(arrange, r"index == 0")

    def test_namespace_is_the_one_bsm_knows(self):
        app = source("shell/greeter/src/app.rs")
        self.assertRegex(app, r'NAMESPACE: &str = "bingux-bsm-greeter"')

    def test_lock_and_layer_clients_share_one_core(self):
        core = source("crates/ui/src/output_client.rs")
        for path in ("crates/ui/src/layer_surface.rs", "crates/ui/src/session_lock.rs"):
            text = source(path)
            self.assertIn("output_client::{", text, path)
            self.assertNotIn("delegate_keyboard!", text, path)
            self.assertNotIn("delegate_pointer!", text, path)
        self.assertIn("delegate_keyboard!", core)
        self.assertIn("delegate_pointer!", core)

    def test_client_links_no_window_system(self):
        manifest = source("shell/greeter/Cargo.toml")
        self.assertRegex(manifest, r"default-features\s*=\s*false")
        self.assertIn('"layer-shell"', manifest)
        self.assertNotIn('"winit"', manifest)

    def test_secret_is_wiped_and_never_in_the_view_types(self):
        view = source("crates/ui/src/desktop/greeter.rs")
        # The views carry the number of dots and never the text of an answer.
        self.assertNotRegex(view, r"pub (secret|password|answer)\s*:\s*(String|&)")
        machine = source("shell/greeter/src/machine.rs")
        self.assertIn("zeroize", machine.lower())

    def test_wiring_runs_the_program_not_quickshell(self):
        wrapper = source("scripts/bingux-bsm-greeter")
        self.assertIn("libexec/bingux/bingux-bsm-greeter", wrapper)
        self.assertNotIn("bingux-shell", re.sub(r"#.*", "", wrapper))


if __name__ == "__main__":
    unittest.main()
