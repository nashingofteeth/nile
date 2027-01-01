#!/usr/bin/env python3
"""measure-code must see every top-level function, not only the long ones."""

from __future__ import annotations

import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def run_script(cwd: Path) -> subprocess.CompletedProcess[str]:
    env = {**os.environ, "PYTHONDONTWRITEBYTECODE": "1"}
    return subprocess.run(
        [str(cwd / "scripts" / "measure-code.sh")],
        cwd=cwd,
        capture_output=True,
        text=True,
        env=env,
    )


def git_repo(root: Path, files: dict[str, str]) -> None:
    for rel, body in files.items():
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(body)
    subprocess.run(["git", "init", "-q"], cwd=root, check=True)
    subprocess.run(["git", "add", "-A"], cwd=root, check=True)
    subprocess.run(
        [
            "git",
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-q",
            "-m",
            "fixture",
        ],
        cwd=root,
        check=True,
    )


class MeasureCodeContract(unittest.TestCase):
    def test_reports_the_current_tree(self):
        proc = run_script(ROOT)
        self.assertEqual(proc.returncode, 0, proc.stderr)
        out = proc.stdout
        for marker in (
            "# nile code measurement",
            "group",
            "total",
            "public items:",
            "allow(dead_code):",
            "line-budget:",
        ):
            self.assertIn(marker, out)
        self.assertNotIn("function scan missed", proc.stderr)

    def test_short_main_still_counts_as_a_scanned_function(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            root.mkdir()
            shutil.copytree(ROOT / "scripts", root / "scripts")
            (root / "scripts" / "line-budget.sh").write_text("#!/usr/bin/env bash\nexit 0\n")
            git_repo(
                root,
                {
                    "crates/nle-cli/src/main.rs": (
                        "fn main() {\n    let _x = 1;\n}\n"
                    ),
                },
            )
            proc = run_script(root)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertIn("# nile code measurement", proc.stdout)

    def test_missing_top_level_function_fails_loudly(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            root.mkdir()
            shutil.copytree(ROOT / "scripts", root / "scripts")
            (root / "scripts" / "line-budget.sh").write_text("#!/usr/bin/env bash\nexit 0\n")
            git_repo(
                root,
                {
                    "crates/nle-cli/src/main.rs": "fn helper() {}\n",
                },
            )
            proc = run_script(root)
            self.assertNotEqual(proc.returncode, 0)
            self.assertIn("function scan missed", proc.stderr)


if __name__ == "__main__":
    unittest.main()
