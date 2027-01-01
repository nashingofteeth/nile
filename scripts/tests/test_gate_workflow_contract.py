#!/usr/bin/env python3
"""CI must call the gate script instead of maintaining a drifting copy."""

from __future__ import annotations

import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def read(rel: str) -> str:
    return (ROOT / rel).read_text()


def code_lines(text: str) -> str:
    """Workflow text without whole-line YAML comments."""
    return "\n".join(
        line for line in text.splitlines() if not line.lstrip().startswith("#")
    )


class GateWorkflowContract(unittest.TestCase):
    STATIC_COMMANDS = [
        "./scripts/line-budget.sh",
        "./scripts/doc-budget.sh --self-test",
        "./scripts/doc-budget.sh",
        "./scripts/standards.sh --self-test",
        "./scripts/standards.sh",
        "./scripts/standards-boundaries.sh --self-test",
        "./scripts/standards-boundaries.sh",
        "./scripts/complexity-budget.sh --self-test",
        "./scripts/complexity-budget.sh",
        "./scripts/docs-paths.sh --self-test",
        "./scripts/docs-paths.sh",
        "./scripts/version-check.sh --self-test",
        "./scripts/version-check.sh",
        "./scripts/tickets.sh --self-test",
        "./scripts/tickets.sh check",
    ]

    def test_check_script_runs_the_full_gate_surface(self):
        text = read("scripts/check.sh")
        lines = {
            re.sub(r"\s+#.*$", "", line).strip()
            for line in text.splitlines()
        }
        for command in self.STATIC_COMMANDS:
            self.assertIn(command, lines)
        for command in [
            "./scripts/refuse-live-session demo-sandbox/nile.json",
            "cargo fmt --all --check",
            "./scripts/shellcheck-targets | xargs shellcheck",
            "cargo clippy --locked --all-targets -- -D warnings",
            "cargo clippy --locked -p nile --no-default-features --all-targets -- -D warnings",
            'RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps',
        ]:
            self.assertIn(command, text)
        for suite in ("python/ml", "scripts/tests"):
            self.assertIn(
                f"python3 -m unittest discover -s {suite} -p 'test_*.py'", text
            )
        self.assertIn('run_tests "tests (default)" cargo test --locked', text)
        self.assertIn(
            'run_tests "tests (headless)" cargo test --locked -p nile --no-default-features',
            text,
        )
        for command in [
            "cargo build --locked --release",
            "./scripts/install.sh",
            "./demo.sh",
        ]:
            self.assertIn(command, text)

    def test_docs_mode_runs_doc_tests_without_the_full_gate(self):
        text = read("scripts/check.sh")
        self.assertIn("scripts/check.sh [--quick|--docs|--changed]", text)
        self.assertIn("CHECK_REQUIRE_SHELLCHECK", text)
        docs_exit = text.index("check.sh --docs: docs gate complete")
        for command in self.STATIC_COMMANDS:
            self.assertLess(text.index(command), docs_exit, command)
        for command in [
            "git diff --check",
            'RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps',
            "python3 -m unittest discover -s scripts/tests -p 'test_*.py'",
            'run_docs_tests "nile docs grammar"',
            "cargo test --locked -p nile --bin nile tests::docs_grammar",
            'run_docs_tests "course skill docs"',
            "cargo test --locked -p course-expert --test course help_and_skill_list_the_model_flags",
        ]:
            self.assertLess(text.index(command), docs_exit, command)
        self.assertIn("matched no tests", text)
        guarded = text.split('if [ "$docs" = 0 ]; then\n', 1)[1].split("\nfi\n", 1)[0]
        self.assertIn("./scripts/refuse-live-session demo-sandbox/nile.json", guarded)
        self.assertIn("cargo fmt --all --check", guarded)
        for command in [
            "./scripts/shellcheck-targets | xargs shellcheck",
            'elif [ "${CHECK_REQUIRE_SHELLCHECK:-0}" = 1 ]; then',
            "cargo clippy --locked --all-targets -- -D warnings",
            'run_tests "tests (default)" cargo test --locked',
            "cargo build --locked --release",
            "./scripts/install.sh",
            "./demo.sh",
        ]:
            self.assertGreater(text.index(command), docs_exit, command)

    def test_linux_and_macos_run_gate_modes_not_duplicate_commands(self):
        check = code_lines(read(".github/workflows/check.yml"))
        self.assertIn("\n  macos:\n", check)
        linux, macos = check.split("\n  macos:\n", 1)

        for label, job in (("linux", linux), ("macos", macos)):
            self.assertIn("./scripts/live-session-guard", job, label)
            self.assertNotIn("./scripts/refuse-live-session", job, label)
            self.assertIn('CHECK_REQUIRE_SHELLCHECK: "1"', job, label)

        self.assertIn("run: ./scripts/check.sh\n", linux)
        self.assertIn('CHECK_SKIP_INSTALL: "1"', linux)
        self.assertNotIn("run: ./scripts/check.sh --quick", linux)
        self.assertIn("./scripts/install.sh", linux)
        self.assertIn("nile --version", linux)
        self.assertIn("nle --version", linux)

        self.assertIn("run: ./scripts/check.sh --quick\n", macos)
        self.assertIn("cargo build --locked --release", macos)
        self.assertNotIn("scripts/install.sh", macos)
        # A pinned, available runner label; macos-26 never started steps and
        # `-latest` moves silently under the pixel/toolchain contracts.
        self.assertRegex(macos, r"(?m)^    runs-on: macos-15$")
        self.assertNotIn("macos-26", macos)
        self.assertNotRegex(macos, r"runs-on: macos-latest")

        for command in [
            "cargo fmt --all --check",
            "scripts/line-budget.sh",
            "scripts/doc-budget.sh",
            "scripts/standards.sh",
            "scripts/complexity-budget.sh",
            "scripts/docs-paths.sh",
            "scripts/version-check.sh",
            "scripts/tickets.sh",
            "cargo clippy --locked",
            "cargo test --locked",
            "python3 -m unittest",
        ]:
            self.assertNotIn(command, check, command)


    def test_live_session_guard_script_handles_clean_refusal_and_exit_cleanup(self):
        script = read("scripts/live-session-guard")
        self.assertIn("trap cleanup EXIT", script)
        self.assertIn('kill "$pid" 2>/dev/null || true', script)
        self.assertIn('wait "$pid" 2>/dev/null || true', script)
        self.assertNotIn("pid=\n", script.split("trap cleanup EXIT", 1)[1])
        # Run the executable exactly as CI does. The live refusal leaves `pid`
        # set, so the EXIT trap exercises the kill/wait branch and must still
        # return 0 and reap the child (the macOS bash 3.2 trap regression).
        result = subprocess.run(
            ["./scripts/live-session-guard"],
            cwd=ROOT,
            capture_output=True,
            text=True,
            timeout=30,
        )
        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
        self.assertIn("refusing: a live nile serve", result.stderr)
        self.assertNotIn("a live serve.lock did not refuse", result.stderr)
        match = re.search(r"pid (\d+)", result.stderr)
        self.assertIsNotNone(match, result.stderr)
        child = int(match.group(1))
        with self.assertRaises(ProcessLookupError):
            os.kill(child, 0)

    def test_docs_mode_rust_filters_match_real_tests(self):
        self.assertIn("mod docs_grammar;", read("crates/nle-cli/src/tests/mod.rs"))
        self.assertRegex(
            read("crates/nle-cli/src/tests/docs_grammar.rs"),
            r"#\[test\]\s*\nfn ",
        )
        self.assertRegex(
            read("experts/course/tests/course.rs"),
            r"#\[test\]\s*\nfn help_and_skill_list_the_model_flags\(",
        )

    def test_docs_workflow_uses_the_docs_gate_mode(self):
        docs = code_lines(read(".github/workflows/docs.yml"))
        self.assertIn("run: ./scripts/check.sh --docs", docs)
        for setup in [
            "dtolnay/rust-toolchain@stable",
            "Swatinem/rust-cache@v2",
            "lld",
            "RUSTFLAGS",
        ]:
            self.assertIn(setup, docs)
        for command in [
            "scripts/docs-paths.sh",
            "scripts/doc-budget.sh",
            "scripts/standards.sh",
            "scripts/version-check.sh",
            "scripts/tickets.sh",
        ]:
            self.assertNotIn(command, docs, command)

    def test_gate_and_docs_describe_the_shared_modes(self):
        worktrees = read("docs/worktrees.md")
        for needle in [
            "scripts/complexity-budget.sh",
            "scripts/check.sh --quick",
            "CHECK_SKIP_INSTALL=1",
            "CHECK_REQUIRE_SHELLCHECK=1",
            "--docs",
            "install/alias",
        ]:
            self.assertIn(needle, worktrees)

    def test_complexity_budget_fails_when_git_listing_fails(self):
        import subprocess

        result = subprocess.run(
            [str(ROOT / "scripts/complexity-budget.sh")],
            cwd=ROOT,
            env={"PATH": "/usr/bin:/bin", "GIT_DIR": "/nonexistent"},
            capture_output=True,
            text=True,
        )
        self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_complexity_budget_avoids_gnu_only_pipeline_flags(self):
        text = read("scripts/complexity-budget.sh")
        for line in text.splitlines():
            if line.lstrip().startswith("#"):
                continue
            self.assertNotIn("grep -z", line)
            self.assertNotIn("xargs -0r", line)
            self.assertNotIn("xargs -r", line)
        self.assertIn("git ls-files -z -- crates", text)
        self.assertIn('"${files[@]}"', text)


class ChangedModeContract(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.repo = Path(tmp.name)
        (self.repo / "scripts").mkdir()
        shutil.copy(ROOT / "scripts" / "check.sh", self.repo / "scripts" / "check.sh")
        self.git("init", "-q")
        self.git("symbolic-ref", "HEAD", "refs/heads/main")
        (self.repo / "README.md").write_text("hi\n")
        self.commit("base")

    def git(self, *args):
        subprocess.run(
            ["git", *args], cwd=self.repo, check=True, capture_output=True, text=True
        )

    def commit(self, message):
        self.git("add", "-A")
        self.git(
            "-c", "user.name=test", "-c", "user.email=test@example.com",
            "commit", "-q", "-m", message,
        )

    def run_changed(self, *args):
        return subprocess.run(
            [str(self.repo / "scripts" / "check.sh"), *args],
            cwd=self.repo,
            capture_output=True,
            text=True,
        )

    def mode(self):
        proc = self.run_changed("--changed", "--print-mode")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        return proc.stdout.strip()

    def test_docs_only_change_selects_docs_gate(self):
        (self.repo / "README.md").write_text("hi\nmore\n")
        self.assertEqual(self.mode(), "docs")

    def test_committed_docs_only_change_selects_docs_gate(self):
        self.git("checkout", "-q", "-b", "feat/docs")
        (self.repo / "README.md").write_text("hi\ncommitted\n")
        self.commit("docs")
        self.assertEqual(self.mode(), "docs")

    def test_untracked_docs_only_change_selects_docs_gate(self):
        (self.repo / "newdoc.md").write_text("new\n")
        self.assertEqual(self.mode(), "docs")

    def test_code_change_selects_quick_gate(self):
        (self.repo / "src").mkdir()
        (self.repo / "src" / "main.rs").write_text("fn main() {}\n")
        self.assertEqual(self.mode(), "quick")

    def test_large_mixed_diff_selects_quick_gate(self):
        (self.repo / "a.txt").write_text("code\n")
        docs = self.repo / "docs"
        docs.mkdir()
        for i in range(300):
            (docs / f"{i:04d}-{'a' * 210}.md").write_text("")
        self.assertEqual(self.mode(), "quick")

    def test_mixed_change_selects_quick_gate(self):
        (self.repo / "README.md").write_text("hi\nmore\n")
        (self.repo / "src").mkdir()
        (self.repo / "src" / "main.rs").write_text("fn main() {}\n")
        self.assertEqual(self.mode(), "quick")

    def test_empty_diff_is_reported_deterministically(self):
        self.assertEqual(self.mode(), "empty")
        proc = self.run_changed("--changed")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("no changes against main", proc.stderr)

    def test_help_documents_changed_mode(self):
        proc = self.run_changed("--help")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("--changed", proc.stdout)
        self.assertIn("--print-mode", proc.stdout)

    def test_changed_uses_origin_main_when_present(self):
        (self.repo / "src").mkdir()
        (self.repo / "src" / "main.rs").write_text("fn main() {}\n")
        self.commit("code on main")
        self.git("update-ref", "refs/remotes/origin/main", "HEAD")
        (self.repo / "README.md").write_text("hi\ndocs only\n")
        self.assertEqual(self.mode(), "docs")


if __name__ == "__main__":
    unittest.main()
