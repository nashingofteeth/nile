#!/usr/bin/env python3
"""CI must call the gate script instead of maintaining a drifting copy."""

from __future__ import annotations

import re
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
        self.assertIn('echo "usage: $0 [--quick|--docs]"', text)
        self.assertIn("CHECK_REQUIRE_SHELLCHECK", text)
        docs_exit = text.index("check.sh --docs: docs gate complete")
        for command in self.STATIC_COMMANDS:
            self.assertLess(text.index(command), docs_exit, command)
        for command in [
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
            self.assertIn("./scripts/refuse-live-session", job, label)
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


if __name__ == "__main__":
    unittest.main()
