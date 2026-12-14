"""Tests for architecture_check.py, on tiny temp trees. Run: python3 -m unittest apps/desktop/scripts/test_architecture_check.py"""

import contextlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import architecture_check as ac

STRUCT = """
// pub struct Workspace { not_this: u8 }
#[derive(Default)]
pub struct Workspace {
    /// A doc comment.
    #[cfg(test)]
    a: Option<u8>,
    pub(crate) b: HashMap<
        String,
        Vec<u8>,
    >,
    c: (u8,
        u8),
}
impl Workspace {}
"""


def make(files):
    root = Path(tempfile.mkdtemp())
    for rel, text in files.items():
        p = root / "src" / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text)
    return root


def run(root, baseline, *args):
    path = root / "baseline.json"
    if baseline is not None:
        path.write_text(json.dumps(baseline))
    out = io.StringIO()
    with contextlib.redirect_stdout(out):
        code = ac.main(list(args), desktop=root, baseline_path=path)
    return code, out.getvalue()


class Tests(unittest.TestCase):
    def test_counts(self):
        root = make({
            "workspace/mod.rs": STRUCT,
            "workspace/other.rs": 'impl Workspace { fn f(&mut self) { self.sync_x(); self.view = 1; if self.view == 2 {} let _ = "/v1/a"; } }',
            "main.rs": 'const A: &str = "NEXUS_FOO"; // NEXUS_BAR\nlet u = "https://x/v1/y";',
        })
        counts, violations = ac.count(root)
        self.assertEqual(counts["workspace_fields"], 3)
        self.assertEqual(counts["impl_workspace_files"], 2)
        self.assertEqual(counts["sync_calls"], 1)
        self.assertEqual(counts["direct_view_assignments"], 1)
        self.assertEqual(counts["v1_path_literals"], 1)
        self.assertEqual(counts["nexus_env_names"], 1)
        self.assertEqual(counts["top_level_modules"], 1)
        self.assertEqual(violations, [])

    def test_view_assignments_count_only_workspace_files(self):
        root = make({
            "workspace/mod.rs": STRUCT,
            "workspace/nav.rs": "impl Workspace { fn set_view(&mut self) { self.view = 1; } }",
            "pages/assistant.rs": "impl Page { fn show(&mut self) { self.view = 2; } }",
        })
        counts, _ = ac.count(root)
        self.assertEqual(counts["direct_view_assignments"], 1)

    def test_env_names_skip_config_and_tests(self):
        root = make({
            "services/config.rs": 'const A: &str = "NEXUS_IN_CONFIG";',
            "workspace/a.rs": 'x("NEXUS_ONE"); y("NEXUS_ONE"); z("NEXUS_IN_CONFIG");',
            "workspace/b.rs": 'x("NEXUS_TWO");',
            "workspace/b_tests.rs": 'x("NEXUS_ONLY_TESTED");',
            "workspace/tests.rs": 'x("NEXUS_ALSO_TESTED");',
        })
        counts, _ = ac.count(root)
        self.assertEqual(counts["nexus_env_names"], 3)  # NEXUS_ONE, NEXUS_IN_CONFIG (read outside config), NEXUS_TWO

    def test_moving_a_read_into_config_lowers_the_count(self):
        before = make({"workspace/a.rs": 'x("NEXUS_ONE");'})
        after = make({"workspace/a.rs": "x(config::one());", "services/config.rs": 'const A: &str = "NEXUS_ONE";'})
        self.assertEqual(ac.count(before)[0]["nexus_env_names"], 1)
        self.assertEqual(ac.count(after)[0]["nexus_env_names"], 0)

    def test_new_items_ignore_line_shifts(self):
        old = {"v1_path_literals": [("/v1/a", "p.rs", 3)], "nexus_env_names": [("NEXUS_A", "p.rs", 1)]}
        now = {"v1_path_literals": [("/v1/a", "p.rs", 9), ("/v1/b", "p.rs", 10)], "nexus_env_names": [("NEXUS_A", "q.rs", 2)]}
        self.assertEqual(ac.new_items("v1_path_literals", now["v1_path_literals"], old), [("/v1/b", "p.rs", 10)])
        self.assertEqual(ac.new_items("nexus_env_names", now["nexus_env_names"], old), [])
        self.assertEqual(ac.new_items("v1_path_literals", now["v1_path_literals"], None), [])

    def test_growth_names_what_is_new(self):
        root = make({"workspace/mod.rs": STRUCT})
        counts, _ = ac.count(root)
        old = {k: [] for k in counts}
        old["workspace_fields"] = [("a", "apps/desktop/src/workspace/mod.rs", 5), ("b", "apps/desktop/src/workspace/mod.rs", 8)]
        orig = ac.base_items
        ac.base_items = lambda desktop: old
        try:
            code, out = run(root, {**counts, "workspace_fields": 2})
        finally:
            ac.base_items = orig
        self.assertEqual(code, 1)
        self.assertIn("mod.rs:", out)
        self.assertIn("new field `c` in Workspace", out)
        self.assertIn("raise the baseline in this PR", out)

    def test_layer_violation(self):
        root = make({"ui/button.rs": "use std::fmt;\nuse crate::workspace::Workspace;\n", "models/m.rs": "use crate::ui::X;"})
        _, violations = ac.count(root)
        self.assertEqual(len(violations), 1)
        self.assertTrue(violations[0].endswith("ui/button.rs:2"), violations)

    def test_ratchet_up_fails_down_passes(self):
        root = make({"workspace/mod.rs": STRUCT})
        counts, _ = ac.count(root)
        code, out = run(root, {**counts, "workspace_fields": 2})
        self.assertEqual(code, 1)
        self.assertIn("ARCHITECTURE.md", out)
        code, out = run(root, {**counts, "workspace_fields": 4})
        self.assertEqual(code, 0)
        self.assertIn("--update", out)

    def test_update_writes_baseline(self):
        root = make({"workspace/mod.rs": STRUCT})
        code, _ = run(root, None, "--update")
        self.assertEqual(code, 0)
        self.assertEqual(json.loads((root / "baseline.json").read_text())["workspace_fields"], 3)



    def test_split_readiness(self):
        root = make({
            "main.rs": "use gpui_kit::*;\npub(crate) use ui::{palette, tokens};\npub(crate) use services::paths;\n"
            "mod ui;\nmod services;\nmod frost;\nmod code;\nmod code_run;",
            "ui/a.rs": "fn f() { crate::paths::zoom(); crate::paths::zoom(); crate::palette::x(); crate::ui::b::y(); }",
            "ui/b.rs": "// crate::frost in a comment\nfn g() { crate::workspace::W::h(); crate::frost::shown(); }",
            "services/c.rs": "fn h() { crate::paths::x(); crate::tokens::y(); crate::gpui::App; crate::code_run::z(); }",
            "models/d.rs": "impl Workspace { fn i(&self) {} }\nfn j() { crate::paths::x(); crate::ui::z(); crate::code::k(); }",
        })
        report = ac.split_readiness(root)
        self.assertEqual(report["ui"]["imports"], {"frost": 1, "paths": 2})
        self.assertEqual(report["ui"]["workspace_uses"], 1)
        # ui's re-exported tokens is a lower layer, and `gpui` comes from a glob import, not an app module.
        self.assertEqual(report["services"]["imports"], {"code_run": 1})
        self.assertEqual(report["models"]["impl_workspace"], ["apps/desktop/src/models/d.rs"])
        # A lower layer (services' paths, ui) is allowed; the app's top level (code) is not.
        self.assertEqual(report["models"]["imports"], {"code": 1})

    def test_split_reads_a_feature_against_the_base_layers_not_other_features(self):
        root = make({
            "main.rs": "mod models;\nmod pages;\nmod side;\nmod code;",
            "side/a.rs": "fn f() { crate::models::m(); crate::side::b(); crate::pages::p(); crate::code::c(); }",
        })
        report = ac.split_readiness(root)
        self.assertEqual(report["side"]["imports"], {"code": 1, "pages": 1})
        self.assertNotIn("pages", report)

    def test_split_prints_and_passes_without_a_baseline(self):
        root = make({
            "main.rs": "mod ui;\nmod services;\nmod code_run;",
            "ui/a.rs": "fn f() {}",
            "services/b.rs": "fn g() { crate::code_run::x(); }",
        })
        code, out = run(root, None, "--split")
        self.assertEqual(code, 0)
        self.assertIn("src/ui: ready to move", out)
        self.assertIn("src/services: not ready", out)
        self.assertIn("code_run (1)", out)


if __name__ == "__main__":
    unittest.main()
