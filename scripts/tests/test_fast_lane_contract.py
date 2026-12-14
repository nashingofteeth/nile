#!/usr/bin/env python3
"""The fast-lane contract must stay discoverable from the files agents read."""

from __future__ import annotations

import shutil
import subprocess
import tempfile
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
        for needle in [
            "--init",
            "--status",
            "--sync",
            "--release",
            "--debug",
            "--no-install",
            "local-only",
        ]:
            self.assertIn(needle, out)


if __name__ == "__main__":
    unittest.main()


class FastScriptSafety(unittest.TestCase):
    """Scratch git repos: --init/--status/--sync state handling."""

    def run_script(self, repo: Path, *args: str) -> subprocess.CompletedProcess:
        return subprocess.run(
            [str(repo / "scripts/fast.sh"), *args],
            cwd=repo,
            capture_output=True,
            text=True,
        )

    def git(self, repo: Path, *args: str) -> str:
        return subprocess.run(
            ["git", "-C", str(repo), *args],
            check=True,
            capture_output=True,
            text=True,
        ).stdout.strip()

    def repo(self, root: Path) -> Path:
        repo = root / "repo"
        (repo / "scripts").mkdir(parents=True)
        shutil.copy2(ROOT / "scripts/fast.sh", repo / "scripts/fast.sh")
        self.git(root, "init", "-q", str(repo))
        self.git(repo, "config", "user.email", "test@example.com")
        self.git(repo, "config", "user.name", "test")
        self.git(repo, "checkout", "-q", "-b", "main")
        (repo / "a.txt").write_text("base\n")
        self.git(repo, "add", "-A")
        self.git(repo, "commit", "-q", "-m", "base")
        return repo

    def advance(self, repo: Path, name: str, text: str) -> str:
        (repo / name).write_text(text)
        self.git(repo, "add", "-A")
        self.git(repo, "commit", "-q", "-m", name)
        return self.git(repo, "rev-parse", "HEAD")

    def test_init_syncs_a_clean_commit_free_fast(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo = self.repo(Path(tmp))
            self.git(repo, "branch", "fast")
            main = self.advance(repo, "moved.txt", "main moved")
            out = self.run_script(repo, "--init")
            self.assertEqual(out.returncode, 0, out.stderr)
            self.assertEqual(self.git(repo, "rev-parse", "fast"), main)
            self.assertIn("synced fast to main", out.stdout)
            status = self.run_script(repo, "--status")
            self.assertIn("base: main", status.stdout)
            self.assertIn("ahead of main: 0", status.stdout)

    def test_init_refuses_a_plain_fast_directory(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo = self.repo(Path(tmp))
            self.git(repo, "branch", "fast")
            (repo / ".worktrees/fast").mkdir(parents=True)
            out = self.run_script(repo, "--init")
            self.assertNotEqual(out.returncode, 0)
            self.assertIn("not a git worktree", out.stderr)

    def test_sync_refuses_dirty_and_ahead_fast(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo = self.repo(Path(tmp))
            self.assertEqual(self.run_script(repo, "--init").returncode, 0)
            fast_wt = repo / ".worktrees/fast"
            (fast_wt / "dirty.txt").write_text("dirty")
            self.assertNotEqual(self.run_script(repo, "--sync").returncode, 0)
            (fast_wt / "dirty.txt").unlink()
            self.assertEqual(self.run_script(repo, "--sync").returncode, 0)
            self.advance(fast_wt, "fast.txt", "local commit")
            self.assertNotEqual(self.run_script(repo, "--sync").returncode, 0)
