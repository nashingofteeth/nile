#!/usr/bin/env python3
"""The standards maintenance loop must stay documented, registered and wired."""

from __future__ import annotations

import os
import re
import shutil
import subprocess
import tempfile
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

    def test_agents_11_cites_round_trip_guards(self):
        rule = next(r for r in rules() if r["id"] == "AGENTS.11")
        self.assertTrue(
            cites_test(rule, "crates/nle-store/src/tests/project_io.rs"),
            rule["enforced_by"],
        )
        self.assertTrue(
            cites_test(rule, "crates/nle-core/src/time.rs"),
            rule["enforced_by"],
        )

    def test_agents_28_cites_settings_write_guard(self):
        rule = next(r for r in rules() if r["id"] == "AGENTS.28")
        self.assertTrue(
            cites_test(rule, "crates/nle-core/src/document/tests/sequence.rs"),
            rule["enforced_by"],
        )

    def test_annotations_035_cites_source_word_guards(self):
        rule = next(r for r in rules() if r["id"] == "PITFALLS.annotations.035")
        self.assertTrue(
            cites_test(rule, "crates/nle-core/src/expect/tests/words.rs"),
            rule["enforced_by"],
        )

    def test_annotations_doc_matches_work_in_frame_rule(self):
        doc = read("docs/pitfalls/annotations.md")
        self.assertNotIn("for cover centring", doc)
        self.assertNotIn("checks model `cover`", doc)
        self.assertIn("checks resolve `stretch`/`contain`/`cover` fit geometry", doc)
        self.assertIn("contain adds the letterbox padding", doc)
        self.assertIn("stretch needs no canvas", doc)
        rule = next(r for r in rules() if r["id"] == "PITFALLS.annotations.035")
        self.assertIn("fit and canvas geometry for cover/contain", rule["statement"])
        self.assertNotIn("cover fit and canvas", rule["statement"])

    def test_plan_registry_totals_match_report(self):
        report = subprocess.run(
            [str(ROOT / "scripts/standards.sh"), "--report"],
            cwd=ROOT,
            check=True,
            capture_output=True,
            text=True,
        ).stdout
        match = re.search(r"standards: (\d+) rules \((\d+) enforced, (\d+) enforceable, (\d+) code-shape, (\d+) rationale\)", report)
        self.assertIsNotNone(match, report[:300])
        total, enforced, enforceable, code, rationale = match.groups()
        plan = read("PLAN.md")
        for text in (f"({total} rules: {enforced} enforced", f"{enforceable} enforceable", f"{code} code-shape", f"{rationale} rationale"):
            self.assertIn(text, plan, f"PLAN.md standards summary is stale: missing {text!r}")
        self.assertNotIn("401 enforced", plan)

    def test_readme_cache_tree_lists_every_pruned_cache_dir(self):
        readme = read("README.md")
        source = read("crates/nle-cli/src/cache_prune.rs")
        names = set(re.findall(r'cache_subdir\(project_path, "([^"]+)"\)', source))
        self.assertGreaterEqual(len(names), 6, names)
        for name in names:
            self.assertIn(f"{name}/", readme, f"README cache tree omits {name}/")

    def test_readme_text_refusals_include_extend(self):
        line = next(l for l in read("README.md").splitlines() if l.startswith("**Text titles.**"))
        self.assertIn("extend", line)

    def test_readme_does_not_claim_legacy_history_copies_on_load(self):
        readme = read("README.md")
        self.assertNotIn("Legacy adjacent\n`*.history.json` files are copied in on first load", readme)
        self.assertIn("read without writing until the first history save", readme)

    def test_render_report_worktree_concurrency_matches_policy(self):
        doc = read("docs/pitfalls/render-report.md")
        self.assertNotIn("Split agents stay at 2–3 because `CARGO_BUILD_JOBS=4`", doc)
        self.assertIn("usable = nproc/2", doc)
        self.assertIn("CARGO_BUILD_JOBS=usable/agents", doc)

    def test_render_report_write_failure_wording(self):
        doc = read("docs/pitfalls/render-report.md")
        self.assertIn("report <path> not written: <error>", doc)
        self.assertIn("`· report failed`", doc)
        self.assertIn("job #N report not written: <error>", doc)
        self.assertNotIn("logs `report failed`", doc)
        export = read("crates/nle-cli/src/cmd/export.rs")
        self.assertIn('"report {} not written: {e}"', export)
        self.assertIn('" · report failed"', export)
        jobs = read("crates/nle-cli/src/jobs/render.rs")
        self.assertIn('"job #{} report not written: {e}"', jobs)

    def test_text_doc_matches_trim_and_validation_rules(self):
        doc = read("docs/pitfalls/text.md")
        self.assertNotIn("trim clamps to one frame and ripples", doc)
        self.assertIn("plain (`i`/`o`) text trims clamp to one frame and leave/grow a gap", doc)
        self.assertIn("control characters other than newline/tab", doc)
        self.assertIn("`CompileError::MissingFont` at compile", doc)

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
            statement = rule["statement"].strip()
            self.assertNotRegex(statement, r"^\d+\.?$", rule["id"])
            words = re.findall(r"[A-Za-z0-9]+(?:['’-][A-Za-z0-9]+)*", statement)
            self.assertGreaterEqual(len(words), 6, f"{rule['id']} is a stub: {statement!r}")
            self.assertNotIn("...", statement, f"{rule['id']} is truncated: {statement!r}")
            self.assertNotIn("…", statement, f"{rule['id']} is truncated: {statement!r}")

    def test_registry_cannot_drop_a_rule(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td) / "repo"
            copy_repo(repo)
            registry = repo / "docs" / "standards.toml"
            text = registry.read_text()
            pattern = re.compile(
                r'\[\[rule\]\]\nid = "PITFALLS\.edl\.001"\n.*?(?=\n\[\[rule\]\])',
                re.S,
            )
            mutated, count = pattern.subn("", text, count=1)
            self.assertEqual(count, 1, "fixture did not find PITFALLS.edl.001")
            registry.write_text(mutated)
            result = run_standards(repo)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn("required rule dropped", result.stderr)

    def test_missing_or_malformed_required_lock_reports_error(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td) / "repo"
            copy_repo(repo)
            lock = repo / "scripts" / "standards-required.txt"
            lock.unlink()
            result = run_standards(repo)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn("missing scripts/standards-required.txt", result.stderr)
            self.assertNotIn("NameError", result.stderr)
            self.assertNotIn("Traceback", result.stderr)
            lock.write_text("bad id\n")
            result = run_standards(repo)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn("invalid id", result.stderr)
            self.assertNotIn("NameError", result.stderr)

    def test_transitions_rules_cite_doc_guard_files(self):
        required = {
            "PITFALLS.transitions.001": ["crates/nle-core/src/edit/tests/transitions.rs"],
            "PITFALLS.transitions.002": ["crates/nle-core/src/edit/tests/transitions.rs"],
            "PITFALLS.transitions.003": [
                "crates/nle-core/src/edit/tests/blend_trim.rs",
                "crates/nle-core/src/edit/tests/fade_trim.rs",
                "crates/nle-core/src/edit/tests/transition_ownership.rs",
            ],
            "PITFALLS.transitions.004": ["crates/nle-core/src/edit/tests/blend_trim.rs"],
            "PITFALLS.transitions.005": [
                "crates/nle-core/src/edit/tests/effects.rs",
                "crates/nle-core/src/edit/tests/transition_ownership.rs",
            ],
            "PITFALLS.transitions.006": [
                "crates/nle-core/src/edit/tests/transitions.rs",
                "crates/nle-core/src/edit/tests/fade_trim.rs",
            ],
            "PITFALLS.transitions.007": [
                "crates/nle-core/src/edit/tests/blend_speed.rs",
                "crates/nle-core/src/edit/tests/blend_trim.rs",
                "crates/nle-core/src/edit/tests/fade_trim.rs",
            ],
            "PITFALLS.transitions.008": [
                "crates/nle-core/src/edit/tests/transitions.rs",
                "crates/nle-core/src/edit/tests/transition_ownership.rs",
            ],
            "PITFALLS.transitions.009": [
                "crates/nle-core/src/edit/tests/transitions.rs",
                "crates/nle-core/src/edit/tests/fade_trim.rs",
            ],
            "PITFALLS.transitions.010": [
                "crates/nle-core/src/edit/tests/clip/delete.rs"
            ],
            "PITFALLS.transitions.011": [
                "crates/nle-core/src/edit/tests/clip/lift.rs",
                "crates/nle-core/src/edit/tests/matrix.rs",
            ],
            "PITFALLS.transitions.012": [
                "crates/nle-ffmpeg/src/graph/tests/compile.rs"
            ],
            "PITFALLS.transitions.013": [
                "crates/nle-core/src/edit/tests/blend_trim.rs",
                "crates/nle-core/src/edit/tests/fade_trim.rs",
                "crates/nle-core/src/edit/tests/transition_ownership.rs",
                "crates/nle-core/src/edit/tests/clip/insert.rs",
            ],
            "PITFALLS.transitions.014": [
                "crates/nle-core/src/edit/tests/transitions.rs",
                "crates/nle-core/src/edit/tests/fade_trim.rs",
            ],
            "PITFALLS.transitions.015": [
                "crates/nle-core/src/edit/tests/blend_speed.rs"
            ],
            "PITFALLS.transitions.016": [
                "crates/nle-core/src/edit/tests/fade_trim.rs",
                "crates/nle-core/src/edit/tests/blend_trim.rs",
            ],
            "PITFALLS.transitions.017": [
                "crates/nle-cli/src/tui/tests/render/timeline.rs"
            ],
            "PITFALLS.transitions.018": [
                "crates/nle-ffmpeg/src/graph/tests/compile.rs"
            ],
        }
        by_id = {rule["id"]: rule for rule in rules()}
        for rule_id, paths in required.items():
            refs = by_id[rule_id]["enforced_by"]
            for path in paths:
                self.assertTrue(
                    any(ref.startswith(f"test:{path}::") for ref in refs),
                    f"{rule_id} must cite {path} with a test name",
                )

    def test_registry_enforced_by_citations_name_real_tests(self):
        for rule in rules():
            if rule["kind"] != "enforced":
                continue
            refs = rule.get("enforced_by") or []
            self.assertTrue(refs, rule["id"])
            for ref in refs:
                if ref.startswith("script:"):
                    continue
                self.assertTrue(
                    ref.startswith("test:"),
                    f"{rule['id']} has unexpected enforced_by {ref!r}",
                )
                body = ref[len("test:") :]
                self.assertIn(
                    "::",
                    body,
                    f"{rule['id']} test citation must name a test: {ref}",
                )
                path_text, _, fn_name = body.partition("::")
                target = ROOT / path_text
                self.assertTrue(
                    target.is_file(),
                    f"{rule['id']} cites missing test file {path_text}",
                )
                self.assertIn(
                    fn_name,
                    test_functions(target),
                    f"{rule['id']} cites {fn_name!r}, not a #[test] in {path_text}",
                )

    def test_boundary_guard_checks_mpv_spawn_args_not_test_code(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td) / "repo"
            copy_repo(repo)
            mpv = repo / "crates/nle-cli/src/mpv.rs"
            text = mpv.read_text()
            old = '        "--no-config".to_string(),\n'
            self.assertIn(old, text)
            mpv.write_text(text.replace(old, "", 1))
            result = run_boundaries(repo)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn("spawn_args must include --no-config", result.stderr)

    def test_boundary_guard_rejects_const_tainted_expert_paths(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td) / "repo"
            copy_repo(repo)
            (repo / "experts/clip/src/bad_const.rs").write_text(
                'const TOOL: &str = "ffmpeg";\n'
                'const PROJECT: &str = "nile.json";\n'
                "fn bad() {\n"
                "    let _ = Command::new(TOOL);\n"
                '    std::fs::write(PROJECT, b"x");\n'
                "}\n"
            )
            result = run_boundaries(repo)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn("experts must not spawn ffmpeg/mpv", result.stderr)
            self.assertIn("experts must not read/write nile.json", result.stderr)

    def test_boundary_guard_rejects_nonliteral_ffmpeg_and_mpv_spawns(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td) / "repo"
            copy_repo(repo)
            (repo / "crates/nle-cli/src/bad_spawn.rs").write_text(
                'const TOOL: &str = "ffmpeg";\n'
                'fn bad() { let _ = Command::new(TOOL).args(["-i", "x"]); }\n'
            )
            (repo / "crates/nle-cli/src/bad_mpv.rs").write_text(
                'fn bad() { let _ = Command::new("mpv"); }\n'
            )
            result = run_boundaries(repo)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn("ffmpeg/ffprobe spawn", result.stderr)
            self.assertIn("mpv spawn site", result.stderr)

    def test_boundary_guard_scans_build_rs_and_grouped_process_imports(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td) / "repo"
            copy_repo(repo)
            (repo / "crates/nle-core/src/bad_alias.rs").write_text(
                'use std::{process::Command as C};\n'
                'fn bad() { let _ = C::new("sh"); }\n'
            )
            (repo / "crates/nle-protocol/build.rs").write_text(
                'fn main() { let _ = std::fs::read_to_string("nile.json"); }\n'
            )
            result = run_boundaries(repo)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn("nle-core must not import process command", result.stderr)
            self.assertIn("nle-protocol must not do filesystem I/O", result.stderr)

    def test_boundary_guard_enforces_dependencies_under_review_path(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td) / ".review" / "repo"
            copy_repo(repo)
            cargo = repo / "crates" / "nle-core" / "Cargo.toml"
            cargo.write_text(
                cargo.read_text().replace(
                    "[dependencies]\n", '[dependencies]\nevil = "1"\n', 1
                )
            )
            result = run_boundaries(repo)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn("not on the frozen allowlist", result.stderr)

    def test_boundary_guard_rejects_io_crate_dependencies_for_pure_crates(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td) / "repo"
            copy_repo(repo)
            core = repo / "crates" / "nle-core" / "Cargo.toml"
            core.write_text(
                core.read_text().replace(
                    "[dependencies]\n",
                    '[dependencies]\nnle-store = { path = "../nle-store" }\n',
                    1,
                )
            )
            protocol = repo / "crates" / "nle-protocol" / "Cargo.toml"
            protocol.write_text(
                protocol.read_text().replace(
                    "[dependencies]\n",
                    '[dependencies]\nnle-ffmpeg = { path = "../nle-ffmpeg" }\n',
                    1,
                )
            )
            result = run_boundaries(repo)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn("nle-store", result.stderr)
            self.assertIn("nle-ffmpeg", result.stderr)

    def test_boundary_guard_rejects_cli_allowlist_for_non_cli_path(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td) / "repo"
            copy_repo(repo)
            evil = repo / "crates" / "evil"
            (evil / "src").mkdir(parents=True)
            (evil / "src" / "lib.rs").write_text("pub fn ok() {}\n")
            (evil / "Cargo.toml").write_text(
                '[package]\nname = "nile"\n\n[dependencies]\n'
                'serde.workspace = true\n'
                'nle-ffmpeg = { path = "../nle-ffmpeg" }\n'
            )
            result = run_boundaries(repo)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn("dependency 'nle-ffmpeg' is not allowed for nile", result.stderr)

    def test_boundary_guard_rejects_renamed_internal_dependency(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td) / "repo"
            copy_repo(repo)
            protocol = repo / "crates" / "nle-protocol" / "Cargo.toml"
            text = protocol.read_text()
            old = 'nle-core = { path = "../nle-core" }'
            self.assertIn(old, text)
            protocol.write_text(
                text.replace(
                    old,
                    'nle-core = { package = "nle-store", path = "../nle-store" }',
                    1,
                )
            )
            result = run_boundaries(repo)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn(
                "dependency 'nle-store' is not allowed for nle-protocol",
                result.stderr,
            )

        with tempfile.TemporaryDirectory() as td:
            repo = Path(td) / "repo"
            copy_repo(repo)
            workspace = repo / "Cargo.toml"
            text = workspace.read_text()
            old = 'serde = { version = "1", features = ["derive"] }'
            self.assertIn(old, text)
            workspace.write_text(
                text.replace(
                    old,
                    'serde = { package = "nle-store", path = "crates/nle-store" }',
                    1,
                )
            )
            result = run_boundaries(repo)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn(
                "workspace dependency 'nle-store' is not on the frozen allowlist",
                result.stderr,
            )

    def test_boundary_guard_rejects_renamed_package_in_known_crate_dir(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td) / "repo"
            copy_repo(repo)
            core = repo / "crates" / "nle-core" / "Cargo.toml"
            text = core.read_text()
            self.assertIn('name = "nle-core"', text)
            core.write_text(text.replace('name = "nle-core"', 'name = "fake-core"', 1))
            result = run_boundaries(repo)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn(
                "package name 'fake-core' does not match workspace crate 'nle-core'",
                result.stderr,
            )

    def test_boundary_guard_rejects_protocol_path_probe(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td) / "repo"
            copy_repo(repo)
            (repo / "crates/nle-protocol/src/bad_probe.rs").write_text(
                "fn bad(p: &std::path::Path) { let _ = p.try_exists(); }\n"
                "fn also_bad(p: &std::path::Path) { let _ = p.canonicalize(); }\n"
            )
            result = run_boundaries(repo)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn(
                "nle-protocol must not probe the filesystem through Path methods",
                result.stderr,
            )

    def test_boundary_guard_scans_expert_build_scripts(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td) / "repo"
            copy_repo(repo)
            (repo / "experts/clip/build.rs").write_text(
                "fn main() {\n"
                '    let _ = Command::new("ffmpeg");\n'
                '    std::fs::write(".nile/x", b"x");\n'
                "}\n"
            )
            result = run_boundaries(repo)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn("experts must not spawn ffmpeg/mpv", result.stderr)
            self.assertIn(
                "experts must not read/write nile.json or .nile directly",
                result.stderr,
            )

    def test_boundary_guard_rejects_core_env_and_stdio(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td) / "repo"
            copy_repo(repo)
            (repo / "crates/nle-core/src/bad_exit.rs").write_text(
                "fn bad() { std::process::exit(1); }\n"
            )
            (repo / "crates/nle-core/src/bad_env.rs").write_text(
                "fn bad() {\n"
                "    let _ = std::env::current_dir();\n"
                "    let _ = std::env::temp_dir();\n"
                '    let _ = std::env::var("X");\n'
                "    let _ = std::env::args();\n"
                "}\n"
            )
            (repo / "crates/nle-core/src/bad_stdio.rs").write_text(
                "fn bad() {\n"
                "    let _ = std::io::stdin();\n"
                "    let _ = std::io::stdout();\n"
                "    let _ = std::io::stderr();\n"
                "}\n"
            )
            (repo / "crates/nle-core/src/good_macro.rs").write_text(
                'const V: &str = env!("CARGO_PKG_VERSION");\n'
                'const O: Option<&str> = option_env!("X");\n'
                "fn ok(_: std::io::Error) -> (&'static str, Option<&'static str>) { (V, O) }\n"
            )
            result = run_boundaries(repo)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn("nle-core must not exit the process", result.stderr)
            self.assertIn(
                "nle-core must not read process environment or cwd",
                result.stderr,
            )
            self.assertIn(
                "nle-core must not use process stdio handles", result.stderr
            )
            self.assertNotIn("good_macro.rs", result.stderr)

    def test_boundary_guard_rejects_dependency_source_overrides(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td) / "repo"
            copy_repo(repo)
            root_manifest = repo / "Cargo.toml"
            root_manifest.write_text(
                root_manifest.read_text()
                + '\n[patch.crates-io]\nserde = { path = "vendor/serde" }\n'
            )
            cli = repo / "crates/nle-cli/Cargo.toml"
            text = cli.read_text()
            self.assertIn("clap.workspace = true", text)
            cli.write_text(
                text.replace(
                    "clap.workspace = true",
                    'clap = { git = "https://example.com/clap" }',
                    1,
                )
            )
            store = repo / "crates/nle-store/Cargo.toml"
            text = store.read_text()
            self.assertIn("thiserror.workspace = true", text)
            store.write_text(
                text.replace(
                    "thiserror.workspace = true",
                    'thiserror = { version = "2", registry = "evil" }',
                    1,
                )
            )
            ffmpeg = repo / "crates/nle-ffmpeg/Cargo.toml"
            text = ffmpeg.read_text()
            self.assertIn("tempfile.workspace = true", text)
            ffmpeg.write_text(
                text.replace(
                    "tempfile.workspace = true",
                    'tempfile = { path = "../outside-tempfile" }',
                    1,
                )
            )
            protocol = repo / "crates/nle-protocol/Cargo.toml"
            text = protocol.read_text()
            self.assertIn('nle-core = { path = "../nle-core" }', text)
            protocol.write_text(
                text.replace(
                    'nle-core = { path = "../nle-core" }',
                    'nle-core = { path = "../../../outside/nle-core" }',
                    1,
                )
            )
            kit = repo / "crates/nle-expert-kit/Cargo.toml"
            kit.write_text(
                kit.read_text()
                + '\n[patch.crates-io]\nserde = { path = "../serde" }\n'
            )
            result = run_boundaries(repo)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn(
                "workspace [patch.*] dependency source overrides are forbidden",
                result.stderr,
            )
            self.assertIn(
                "must not use a git source", result.stderr
            )
            self.assertIn(
                "must not override its registry", result.stderr
            )
            self.assertIn(
                "path source must point at an internal workspace crate",
                result.stderr,
            )
            self.assertIn(
                "path source escapes the workspace", result.stderr
            )
            self.assertIn(
                "[patch.*] dependency source overrides are forbidden",
                result.stderr,
            )

    def test_boundary_guard_enforces_expert_internal_allowlist(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td) / "repo"
            copy_repo(repo)
            expert = repo / "experts" / "clip" / "Cargo.toml"
            text = expert.read_text()
            baseline = run_boundaries(repo)
            self.assertEqual(baseline.returncode, 0, baseline.stderr)
            self.assertIn(
                "nle-store = { path = \"../../crates/nle-store\" }",
                text,
            )
            expert.write_text(
                text.replace(
                    "[dependencies]\n",
                    '[dependencies]\nnle-store = { path = "../../crates/nle-store" }\n',
                    1,
                )
            )
            result = run_boundaries(repo)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn(
                "dependency 'nle-store' is not allowed for clip-expert",
                result.stderr,
            )

    def test_audit_boundary_ticket_matches_guard_and_gate_claims(self):
        text = read("tickets/done/T-20261230-audit-boundary-guards.md")
        self.assertIn("ALLOWED_INTERNAL_BY_DIR", text)
        self.assertNotIn("ALLOWED_INTERNAL_BY_PACKAGE", text)
        self.assertIn("scripts/check.sh --quick", text)
        self.assertIn("full `scripts/check.sh` gate", text)
        self.assertIn("after merge", text)
        self.assertNotIn("full gate passes", text)


def cites_test(rule: dict, path: str) -> bool:
    return any(
        ref.startswith(f"test:{path}::") for ref in rule["enforced_by"]
    )


TEST_ATTR_RE = re.compile(r"#\s*\[\s*(?:[A-Za-z_][\w:]*::)?test\b[^\]]*\]")
ATTR_RE = re.compile(r"#\s*\[[^\]]*\]\s*")
FN_RE = re.compile(
    r"(?:pub(?:\s*\([^)]*\))?\s+)?(?:async\s+)?fn\s+([A-Za-z_]\w*)"
)


def test_functions(path: Path) -> set[str]:
    text = path.read_text()
    names: set[str] = set()
    for match in TEST_ATTR_RE.finditer(text):
        i = match.end()
        while True:
            while i < len(text):
                if text[i].isspace():
                    i += 1
                elif text.startswith("//", i):
                    nl = text.find("\n", i)
                    i = len(text) if nl == -1 else nl + 1
                else:
                    break
            attr = ATTR_RE.match(text, i)
            if attr is None:
                break
            i = attr.end()
        fn = FN_RE.match(text, i)
        if fn is not None:
            names.add(fn.group(1))
    return names


def copy_repo(dst: Path) -> None:
    shutil.copytree(
        ROOT,
        dst,
        symlinks=True,
        ignore=shutil.ignore_patterns(
            "target", ".git", ".worktrees", ".review", "demo-sandbox", "__pycache__"
        ),
    )


def run_standards(repo: Path) -> subprocess.CompletedProcess:
    env = os.environ.copy()
    env["STANDARDS_ROOT"] = str(repo)
    return subprocess.run(
        ["bash", "scripts/standards.sh"],
        cwd=repo,
        env=env,
        capture_output=True,
        text=True,
    )


def run_boundaries(repo: Path) -> subprocess.CompletedProcess:
    env = os.environ.copy()
    env["BOUNDARY_ROOT"] = str(repo)
    return subprocess.run(
        ["bash", "scripts/standards-boundaries.sh"],
        cwd=repo,
        env=env,
        capture_output=True,
        text=True,
    )


if __name__ == "__main__":
    unittest.main()
