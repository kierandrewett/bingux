#!/usr/bin/env python3
"""Keep the greeter's progress block equal to bsm-proto's model.

shell/greeter/src/progress.rs draws the startup progress of a launch. The control socket sends the model, not the fraction,
so the greeter takes the stage order, the weights, the counted stages, the labels and the fraction from the bsm-proto crate
and holds only what the crate does not: how a failure at each stage reads, which counts show and when a backend message
repeats the title. This test parses both Rust sources, so a change on one side fails here. It also keeps the account states
the greeter names equal to bsm-proto's `SessionAvailability`.
"""

from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parent.parent
RUST = (ROOT / "bsm/proto/src/progress.rs").read_text()
STATE = (ROOT / "bsm/proto/src/state.rs").read_text()
GREETER = (ROOT / "shell/greeter/src/progress.rs").read_text()
GREETER_MODEL = (ROOT / "shell/greeter/src/model.rs").read_text()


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


def greeter_failure_titles():
    body = re.search(r"pub fn failure_title.*?\n}\n", GREETER, re.S).group(0)
    return {snake(name): text for name, text in re.findall(r'Stage::(\w+) => "([^"]+)"', body)}


class GreeterProgress(unittest.TestCase):
    def test_every_stage_has_one_distinct_failure_title(self):
        titles = greeter_failure_titles()
        stages = [stage["id"] for stage in rust_stages()]
        self.assertEqual(sorted(titles), sorted(stages))
        self.assertEqual(len(set(titles.values())), len(stages), "two stages read the same")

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


class AvailabilityNames(unittest.TestCase):
    def test_the_greeter_names_every_availability_of_the_protocol(self):
        enum = re.search(r"pub enum SessionAvailability \{(.*?)\}", STATE, re.S).group(1)
        values = [
            snake(v.strip().rstrip(",")) for v in enum.splitlines() if v.strip() and not v.strip().startswith("//")
        ]
        parse = re.search(r"pub fn parse.*?\n    }\n", GREETER_MODEL, re.S).group(0)
        for value in values:
            if value != "unavailable":
                self.assertIn('"' + value + '" =>', parse, value)
        self.assertIn("_ => Self::Unavailable", parse, "an unknown value reads as Unavailable")


if __name__ == "__main__":
    unittest.main()
