#!/usr/bin/env python3
"""The audit/branch review contracts, state format and queue stay aligned."""

from __future__ import annotations

import re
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

    def test_audit_verifies_review_tree_on_all_post_slice_paths(self):
        audit = flat(read(".opencode/commands/audit.md"))
        verify = audit.index(
            "First verify the review tree is still clean and still at the pin"
        )
        failure = audit.index("If the subagent failed before returning a report")
        validate = audit.index("Validate the report's")
        self.assertLess(verify, failure)
        self.assertLess(verify, validate)
        self.assertIn("stop and say which without changing state", audit)

    def test_audit_first_run_validates_queue_before_writing_state(self):
        audit = flat(read(".opencode/commands/audit.md"))
        check = audit.index(
            "before writing any state, verify the queue file exists and has at least one `### S…` heading; stop otherwise"
        )
        write = audit.index('mkdir -p "$REVIEW_HOME/log"')
        self.assertLess(check, write)

    def test_retry_reports_do_not_duplicate_ledger_or_clean_entries(self):
        audit = flat(read(".opencode/commands/audit.md"))
        self.assertIn(
            "append each finding whose id is not already in the ledger", audit
        )
        self.assertIn(
            "append each `Checked clean` bullet not already in the verified-clean list",
            audit,
        )
        state = flat(read("scripts/review/state.template.md"))
        self.assertIn("One line per unique finding id", state)
        self.assertIn("do not duplicate an existing id in the ledger", state)
        self.assertIn("One bullet per unique `Checked clean` line", state)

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

    def test_branch_reviewer_inputs_match_report_header(self):
        branch = flat(read(".opencode/agents/nile-review.md"))
        self.assertIn(
            "the ticket or scope, the branch name, the review worktree path, the base commit, the head SHA",
            branch,
        )
        self.assertIn("## Review <branch> <base>..<head>", branch)
        review = flat(read("docs/review-loop.md"))
        self.assertIn(
            "ticket/scope, branch name, worktree, base..head and packet", review
        )
        self.assertIn("base and head SHA", review)
        self.assertIn("base and head SHA", flat(read("docs/worktrees.md")))

    def test_state_template_defines_append_only_logs_and_ledger(self):
        state = read("scripts/review/state.template.md")
        for needle in [
            "every log file in order",
            "`-2`, `-3`, … suffixes",
            "`- F<NN>.<k> [bug|risk|drift|nit] <file>:<line> — <claim> — open`",
            "partial (slice too big — …)",
            "partial (bad worktree)",
            "partial (subagent failed)",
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

    def test_no_live_review_command_references(self):
        paths = [
            ROOT / "AGENTS.md",
            ROOT / "README.md",
            ROOT / "PLAN.md",
            ROOT / "tickets" / "README.md",
        ]
        paths += sorted((ROOT / "docs").rglob("*.md"))
        paths += sorted((ROOT / ".opencode").rglob("*.md"))
        paths += sorted((ROOT / "scripts" / "review").glob("*.md"))
        stale = re.compile(r"(?<![A-Za-z0-9_./-])/review(?![A-Za-z0-9_-])")
        for path in paths:
            text = path.read_text()
            self.assertIsNone(
                stale.search(text), f"stale /review in {path.relative_to(ROOT)}"
            )

    def test_pitfall_guards_resolve(self):
        doc = read("docs/pitfalls/detect-edits.md")
        guards = doc.split("Guards:", 1)[1]
        for path, symbol in [
            ("crates/nle-core/src/detect.rs", "fn no_cuts_is_one_shot"),
            (
                "crates/nle-cli/tests/behaviour_detect.rs",
                "fn detect_edits_append_snaps_to_the_project_grid",
            ),
            (
                "crates/nle-cli/src/cmd/detect.rs",
                "fn detect_work_refuses_unpaired_track_and_force_without_clap",
            ),
        ]:
            self.assertIn(path, guards, f"detect-edits guard citation missing {path}")
            target = ROOT / path
            self.assertTrue(target.is_file(), f"pitfall guard path missing: {path}")
            self.assertIn(
                symbol,
                target.read_text(),
                f"pitfall guard citation {path} no longer names the test",
            )
        edl_guards = read("docs/pitfalls/edl.md").split("Guards:", 1)[1]
        self.assertIn(
            "crates/nle-cli/src/tests/import.rs",
            edl_guards,
            "edl guard citation missing import tests",
        )
        self.assertIn(
            "ambiguous_exact_matches_do_not_fall_through_to_fuzzy",
            (ROOT / "crates/nle-cli/src/tests/import.rs").read_text(),
        )

    def test_export_otio_docs_list_lossy_kinds(self):
        text = read("docs/cli.md")
        block = text.split("# clip dissolves + sequence markers map", 1)[1].split("\n", 3)[:3]
        joined = " ".join(block)
        for needle in ("adjustments", "track sync-off", "clip link groups"):
            self.assertIn(needle, joined, f"export-otio docs omit {needle}")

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
