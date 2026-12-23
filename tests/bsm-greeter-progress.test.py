#!/usr/bin/env python3
"""Keep the greeter's progress arithmetic equal to bsm-proto's.

shell/greeter/src/progress.rs is the bingux-ui greeter's progress block. It takes the stage table and the fraction from
bsm-proto and holds only the failure titles and the rule that hides a repeated message; GreeterProgress below checks both
against the proto crate (and against the QML table while that is still in the tree).

shell/bingux/auth/ProgressModel.js repeats the stage order, work units,
counted stages and labels of bsm/proto/src/progress.rs, because the
control socket sends the model, not the fraction. This test parses the Rust
source and runs the JavaScript with node, so a change on one side fails here.
It also checks the fraction against the cases the Rust unit tests state.
"""

import json
from pathlib import Path
import re
import subprocess
import unittest

ROOT = Path(__file__).resolve().parent.parent
RUST = (ROOT / "bsm/proto/src/progress.rs").read_text()
JS = ROOT / "shell/bingux/auth/ProgressModel.js"
AVAILABILITY_JS = ROOT / "shell/bingux/auth/Availability.js"
STATE = (ROOT / "bsm/proto/src/state.rs").read_text()
GREETER = (ROOT / "shell/greeter/src/progress.rs").read_text()


def snake(name):
    return re.sub(r"(?<!^)(?=[A-Z])", "_", name).lower()


def rust_stages():
    order = re.search(r"pub const ALL: \[Stage; \d+\] = \[(.*?)\];", RUST, re.S).group(1)
    names = [m.group(1) for m in re.finditer(r"Stage::(\w+)", order)]
    weights = dict(re.findall(r"Stage::(\w+) => (\d+),", re.search(r"fn weight.*?\n    }\n", RUST, re.S).group(0)))
    counted = re.search(r"fn is_counted.*?matches!\(self, (.*?)\)", RUST, re.S).group(1)
    counted = {m.group(1) for m in re.finditer(r"Stage::(\w+)", counted)}
    labels = dict(
        re.findall(r'Stage::(\w+) => "([^"]+)"', re.search(r"fn label_while_pending.*?\n    }\n", RUST, re.S).group(0))
    )
    return [{"id": snake(n), "weight": int(weights[n]), "counted": n in counted, "label": labels[n]} for n in names]


def node(script):
    program = (
        "const src = require('fs').readFileSync(process.argv[1], 'utf8').replace(/^\\.pragma library/m, '');\nconst m = new Function(src + '\\n;return {STAGES, fraction, pending, indeterminate, label, counts, normalise, complete};')();\n"
        + script
    )
    result = subprocess.run(["node", "-e", program, str(JS)], capture_output=True, text=True)
    if result.returncode != 0:
        raise AssertionError(result.stderr)
    return json.loads(result.stdout)


def greeter_failure_titles():
    body = re.search(r"pub fn failure_title.*?\n}\n", GREETER, re.S).group(0)
    return {snake(name): text for name, text in re.findall(r'Stage::(\w+) => "([^"]+)"', body)}


class GreeterProgress(unittest.TestCase):
    def test_every_stage_has_one_distinct_failure_title(self):
        titles = greeter_failure_titles()
        stages = [stage["id"] for stage in rust_stages()]
        self.assertEqual(sorted(titles), sorted(stages))
        self.assertEqual(len(set(titles.values())), len(stages), "two stages read the same")

    def test_the_failure_titles_equal_the_qml_table(self):
        js = node("console.log(JSON.stringify(Object.fromEntries(m.STAGES.map(s => [s.id, s.failure]))))")
        titles = greeter_failure_titles()
        for stage, title in js.items():
            if title is not None:
                self.assertEqual(titles[stage], title, stage)

    def test_the_weights_of_the_stages_make_a_hundred(self):
        stages = rust_stages()
        self.assertEqual(sum(stage["weight"] for stage in stages), 100)
        self.assertEqual(
            [stage["id"] for stage in stages if stage["counted"]],
            ["outputs_configured", "surfaces_mapped", "desktop_ready"],
        )

    def test_the_stage_table_is_not_repeated_in_the_greeter(self):
        code = "\n".join(
            line for line in GREETER.split("#[cfg(test)]")[0].splitlines() if not line.lstrip().startswith("//")
        )
        for word in ("Authenticating", "Opening your session", "Preparing displays", "weight", "is_counted"):
            self.assertNotIn(word, code, "the table is bsm-proto's: " + word)

    def test_a_message_that_repeats_the_title_is_hidden_at_seventy_percent_shared_words(self):
        self.assertIn("as f32 / other.len() as f32 >= 0.7", GREETER)
        self.assertIn("if other.is_empty() {\n        return true;", GREETER)

    def test_the_counts_read_done_of_total_only_for_the_pending_counted_stage(self):
        body = re.search(r"pub fn counts.*?\n}\n", GREETER, re.S).group(0)
        self.assertIn('format!("{} of {}", model.done, model.total)', body)
        for guard in ("pending == counted", "model.failure.is_none()", "model.total > 0"):
            self.assertIn(guard, body)

    def test_the_view_takes_the_fraction_and_label_from_the_model(self):
        body = re.search(r"pub fn view.*?\n}\n", GREETER, re.S).group(0)
        for source in ("model.fraction()", "model.label()", "model.is_indeterminate()"):
            self.assertIn(source, body)

    def test_the_block_never_reads_a_clock(self):
        code = GREETER.split("#[cfg(test)]")[0]
        for clock in ("Instant", "SystemTime", "Timer", "sleep"):
            self.assertNotIn(clock, code, "progress must move only when the model does")

    def test_the_rust_unit_tests_state_the_proto_cases(self):
        tests = GREETER.split("#[cfg(test)]")[1]
        for case in ("early.percent, 15", "shown.percent, 45", '"1 of 2"', "all.percent, 100", "Stage::ALL"):
            self.assertIn(case, tests)


class ProgressParity(unittest.TestCase):
    def test_stages_weights_counts_and_labels_match_the_rust_model(self):
        js = node(
            "console.log(JSON.stringify(m.STAGES.map(s => ({id: s.id, weight: s.weight, counted: s.counted, label: s.label}))))"
        )
        self.assertEqual(js, rust_stages())
        self.assertEqual(sum(s["weight"] for s in js), 100)

    def test_fraction_matches_the_rust_cases(self):
        out = node(
            """
const model = (reached, extra) => m.normalise(Object.assign({session: 's00000001', generation: 7, revision: 1, reached, counted_stage: null, done: 0, total: 0, failure: null}, extra || {}));
const early = model(['auth_accepted', 'pam_session']);
const counted = model(['auth_accepted', 'pam_session', 'host_connected', 'gnoblin_ready'], {counted_stage: 'outputs_configured', done: 1, total: 2});
const idle = model(['auth_accepted', 'pam_session', 'host_connected', 'gnoblin_ready']);
const all = model(['auth_accepted', 'pam_session', 'host_connected', 'gnoblin_ready', 'outputs_configured', 'bingux_launched', 'surfaces_mapped', 'desktop_ready', 'ready_to_reveal']);
console.log(JSON.stringify({early: m.fraction(early), counted: m.fraction(counted), idle: m.fraction(idle), idleIndeterminate: m.indeterminate(idle), countedIndeterminate: m.indeterminate(counted), all: m.fraction(all), complete: m.complete(all), label: m.label(all)}));
"""
        )
        # bsm/proto/src/progress.rs tests: 5 + 10 = 15; 40 + 10 * 1 / 2 = 45.
        self.assertEqual(out["early"], 15)
        self.assertEqual(out["counted"], 45)
        self.assertEqual(out["idle"], 40)
        self.assertTrue(out["idleIndeterminate"])
        self.assertFalse(out["countedIndeterminate"])
        self.assertEqual(out["all"], 100)
        self.assertTrue(out["complete"])
        self.assertEqual(out["label"], "Ready")

    def test_the_bar_never_reads_a_clock(self):
        for name in ("ProgressModel.js", "AuthProgress.qml"):
            text = (ROOT / "shell/bingux/auth" / name).read_text()
            self.assertNotIn("Date.now", text)
            self.assertNotIn("new Date", text)
            self.assertNotIn("Timer", text, "progress must move only when the model does")

    def test_availability_values_are_the_protocol_ones(self):
        enum = re.search(r"pub enum SessionAvailability \{(.*?)\}", STATE, re.S).group(1)
        values = [
            snake(v.strip().rstrip(",")) for v in enum.splitlines() if v.strip() and not v.strip().startswith("//")
        ]
        js = AVAILABILITY_JS.read_text()
        for value in values:
            self.assertIn('"' + value + '"', js, value)


if __name__ == "__main__":
    unittest.main()
