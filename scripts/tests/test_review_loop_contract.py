#!/usr/bin/env python3
"""The audit/branch review contracts, state format and queue stay aligned."""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def read(rel: str) -> str:
    return (ROOT / rel).read_text()


def flat(text: str) -> str:
    return " ".join(text.split())


class ReviewLoopContract(unittest.TestCase):
    def test_audit_command_uses_pinned_audit_reviewer(self):
        audit = flat(read(".opencode/commands/audit.md"))
        self.assertIn("agent: nile-audit-review", audit)
        self.assertIn("Never attempt the same slice twice in one invocation", audit)
        self.assertIn("Never overwrite a log", audit)
        self.assertNotIn("agent: nile-review", audit)

    def test_reviewer_contracts_require_friction_and_explicit_modes(self):
        audit = read(".opencode/agents/nile-audit-review.md")
        branch = read(".opencode/agents/nile-review.md")
        for label, text in (("audit", audit), ("branch", branch)):
            for needle in [
                "Status: done | partial",
                "Checked clean:",
                "Findings:",
                "Deferred:",
                "Friction:",
                "read-only reasoning:",
                "`risk`:",
                "At most 8 findings",
                "Shell is for verification only",
            ]:
                self.assertIn(needle, text, f"{label} contract missing {needle!r}")
            self.assertNotIn("Next:", text, f"{label} contract owns queue state")
        self.assertIn("## S<NN> <slug> @ <pin>", audit)
        self.assertIn("review worktree path", audit)
        self.assertIn("## Review <branch> <base>..<head>", branch)
        self.assertIn("review packet", flat(branch))
        self.assertIn("base commit", flat(branch))

    def test_state_template_defines_append_only_logs_and_ledger(self):
        state = read("scripts/review/state.template.md")
        for needle in [
            "every log file in order",
            "`-2`, `-3`, … suffixes",
            "`- F<NN>.<k> [bug|risk|drift|nit] <file>:<line> — <claim> — open`",
            "## Friction",
            "omit slices that reported none",
        ]:
            self.assertIn(needle, state)

    def test_docs_name_the_right_reviewers_and_commands(self):
        docs = {
            "docs/review-loop.md": read("docs/review-loop.md"),
            "docs/worktrees.md": read("docs/worktrees.md"),
            "AGENTS.md": read("AGENTS.md"),
            "scripts/review/queue.md": read("scripts/review/queue.md"),
        }
        for name, text in docs.items():
            self.assertNotIn("`/review`", text, name)
        self.assertIn("`/audit` freezes", docs["scripts/review/queue.md"])
        self.assertIn(
            ".opencode/agents/nile-audit-review.md", docs["scripts/review/queue.md"]
        )
        self.assertIn("`nile-review` pass", docs["docs/worktrees.md"])
        self.assertIn("run `nile-review` on the branch", docs["AGENTS.md"])
        self.assertIn("nile-audit-review", docs["docs/review-loop.md"])
        self.assertIn("nile-review", docs["docs/review-loop.md"])

    def test_queue_covers_new_surfaces_and_the_registry(self):
        queue = read("scripts/review/queue.md")
        for needle in [
            "docs/standards.toml",
            "### S16 text titles and drawtext",
            "### S17 keyed effects, geometry and CV checks",
            "### S18 interchange: ATEM, OTIO, EDL and detection",
            "### S19 experts, intents and runs",
            "### S20 durable jobs and batches",
            "### S21 standards registry and boundary guards",
            "docs/pitfalls/text.md",
            "docs/pitfalls/atem.md",
            "docs/pitfalls/otio.md",
            "docs/pitfalls/crop-keyframes.md",
            "docs/pitfalls/intents.md",
            "docs/pitfalls/protocol.md",
            "scripts/standards-boundaries.sh",
        ]:
            self.assertIn(needle, queue)


if __name__ == "__main__":
    unittest.main()
