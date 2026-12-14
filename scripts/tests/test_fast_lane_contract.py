#!/usr/bin/env python3
"""The fast-lane contract must stay discoverable from the files agents read."""

from __future__ import annotations

import subprocess
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def read(rel: str) -> str:
    return (ROOT / rel).read_text()


class FastLaneContract(unittest.TestCase):
    def test_agents_names_the_trigger_and_scripts(self):
        text = read("AGENTS.md")
        for needle in [
            "fast lane",
            "fast-lane",
            "quick local",
            ".worktrees/fast",
            "scripts/fast.sh",
            "scripts/harden.sh",
            "docs/fast-lane.md",
        ]:
            self.assertIn(needle, text)

    def test_command_and_skill_exist(self):
        command = read(".opencode/commands/fast-lane.md")
        for needle in ["scripts/fast.sh", "scripts/harden.sh", "Never push", "check.sh"]:
            self.assertIn(needle, command)
        skill = read(".opencode/skills/fast-lane/SKILL.md")
        self.assertIn("name: fast-lane", skill)
        self.assertIn("fast lane", skill.lower())
        self.assertIn("scripts/fast.sh", skill)
        self.assertIn("scripts/harden.sh", skill)

    def test_docs_have_the_agent_contract(self):
        fast = read("docs/fast-lane.md")
        for needle in ["Agent contract", "fast lane", "quick local", "--status", "--sync"]:
            self.assertIn(needle, fast)
        self.assertIn("docs/fast-lane.md", read("docs/worktrees.md"))

    def test_fast_help_lists_the_surface(self):
        out = subprocess.run(
            [str(ROOT / "scripts/fast.sh"), "--help"],
            check=True,
            capture_output=True,
            text=True,
        ).stdout
        for needle in ["--init", "--status", "--sync", "--debug", "--no-install", "local-only"]:
            self.assertIn(needle, out)


if __name__ == "__main__":
    unittest.main()
