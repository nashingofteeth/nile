#!/usr/bin/env python3
"""The standards maintenance loop must stay documented, registered and wired."""

from __future__ import annotations

import re
import subprocess
import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def read(rel: str) -> str:
    return (ROOT / rel).read_text()


def rules() -> list[dict]:
    data = tomllib.loads(read("docs/standards.toml"))
    return data["rule"]


class StandardsMaintenanceContract(unittest.TestCase):
    def test_agents_names_the_guard_or_ticket_rule(self):
        text = " ".join(read("AGENTS.md").lower().split())
        self.assertIn("test/guard in the same commit", text)
        self.assertIn("docs/standards.toml", text)
        self.assertIn("open ticket", text)

    def test_maintenance_rule_is_registered(self):
        matches = [r for r in rules() if r["id"] == "AGENTS.rule.maintenance"]
        self.assertEqual(len(matches), 1)
        rule = matches[0]
        self.assertEqual(rule["kind"], "enforced")
        self.assertIn("test/guard in the same commit", rule["statement"])
        self.assertEqual(rule["doc"], "AGENTS.md#keeping-the-docs-current")

    def test_audit_coverage_slice_reads_the_registry_report(self):
        queue = read("scripts/review/queue.md")
        self.assertIn("./scripts/standards.sh --report", queue)
        self.assertIn("unenforced rule", queue)

    def test_registry_report_has_no_unowned_or_done_ticket_rules(self):
        for rule in rules():
            if rule["kind"] == "enforced":
                continue
            ticket = rule["ticket"]
            self.assertTrue(
                (ROOT / "tickets" / f"{ticket}.md").is_file(),
                f"{rule['id']} cites {ticket}, which is not an open ticket",
            )
        report = subprocess.run(
            [str(ROOT / "scripts/standards.sh"), "--report"],
            cwd=ROOT,
            check=True,
            capture_output=True,
            text=True,
        ).stdout
        tickets = re.findall(r"^\s+(T-\d{8}-[a-z0-9-]+): \d+$", report, re.M)
        self.assertTrue(tickets, "the report must group unenforced rules by ticket")
        for ticket in tickets:
            self.assertTrue(
                (ROOT / "tickets" / f"{ticket}.md").is_file(),
                f"report group {ticket} is not an open ticket",
            )

    def test_agents_registry_ranges_resolve(self):
        ids = {r["id"] for r in rules()}
        text = read("AGENTS.md")
        for start, end in re.findall(r"`AGENTS\.(\d+)`–`AGENTS\.(\d+)`", text):
            for n in range(int(start), int(end) + 1):
                self.assertIn(f"AGENTS.{n:02d}", ids)
        for n in re.findall(r"`AGENTS\.(\d+)`", text):
            self.assertIn(f"AGENTS.{int(n):02d}", ids)

    def test_working_loop_rules_survive_in_agents_or_registry(self):
        text = " ".join((read("AGENTS.md") + "\n" + read("docs/standards.toml")).lower().split())
        for phrase in [
            "feat/<slice>",
            "fix/<slice>",
            "one logical change per commit",
            "git diff --check",
            "scripts/tickets.sh check",
            "smoke-run",
            "clean tree",
            "nile-review",
            "fix/...-review",
            "queue/runner failures",
            "<=3 lines",
            "war stories into commit bodies",
        ]:
            self.assertIn(phrase, text, f"working-loop rule lost: {phrase}")

    def test_registry_statements_are_real_rules_not_stubs(self):
        for rule in rules():
            self.assertNotRegex(rule["statement"].strip(), r"^\d+\.?$", rule["id"])


if __name__ == "__main__":
    unittest.main()
