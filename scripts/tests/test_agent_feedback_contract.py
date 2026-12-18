#!/usr/bin/env python3
"""Agent friction feedback must stay discoverable and budget-neutral."""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def read(rel: str) -> str:
    return (ROOT / rel).read_text()


class AgentFeedbackContract(unittest.TestCase):
    def test_agents_has_the_friction_rule(self):
        text = read("AGENTS.md")
        rule = """**Report friction.** Add a `Friction:` line to each slice report for concrete
  confusion/issues using nile or this repo (CLI/error/help, stale doc, API/guard,
  repeated workaround); file a `tickets/` item when actionable or repeated."""
        self.assertIn(rule, text)
        self.assertIn("never claim an unobserved pass", text)

    def test_agents_budget_ceiling_is_unchanged(self):
        import re

        lines = read("AGENTS.md").splitlines()
        budget = read("scripts/line-budget.txt")
        match = re.search(r"^AGENTS\.md (\d+)$", budget, re.M)
        self.assertIsNotNone(match, "AGENTS.md needs a line-budget entry")
        ceiling = int(match.group(1))
        self.assertEqual(ceiling, len(lines), "AGENTS ceiling must equal its ratcheted line count")
        self.assertLessEqual(ceiling, 249)

    def test_docs_point_to_the_loop(self):
        review = read("docs/review-loop.md")
        for needle in [
            "`Friction:` line",
            "`tickets/` item",
            "actionable or repeated",
            'AGENTS.md "Working loop"',
        ]:
            self.assertIn(needle, review)


if __name__ == "__main__":
    unittest.main()
