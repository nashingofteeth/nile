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


ATEM_TOKEN = re.compile(r"(?<![A-Za-z])atem(?![A-Za-z])", re.I)


def is_atem_guard(root: Path, rel: str) -> bool:
    target = root / rel
    if not target.is_file():
        return False
    text = target.read_text()
    return "#[test]" in text and bool(ATEM_TOKEN.search(rel) or ATEM_TOKEN.search(text))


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

    def test_agents_13_and_14_cite_clamp_and_select_sequence_guards(self):
        by_id = {r["id"]: r for r in rules()}
        refs13 = by_id["AGENTS.13"]["enforced_by"]
        for expected in (
            "test:crates/nle-cli/tests/behaviour_project.rs::"
            "a_sub_frame_video_clip_is_dropped_with_a_note",
            "test:crates/nle-cli/tests/hostile_project.rs::hostile_frame_fields",
            "test:crates/nle-store/src/tests/document_persist.rs::"
            "save_clamps_a_clip_that_reads_past_its_media",
            "test:crates/nle-core/src/edit/tests/history/edits.rs::"
            "edit_tracks_clamps_clip_bounds_before_recording",
        ):
            self.assertIn(expected, refs13)
        refs14 = by_id["AGENTS.14"]["enforced_by"]
        for expected in (
            "test:crates/nle-cli/tests/behaviour_sequence.rs::"
            "cli_undo_follows_the_active_sequence",
            "test:crates/nle-cli/tests/hostile_project.rs::"
            "migrate_refuses_an_invalid_active_without_panicking",
            "test:crates/nle-store/src/tests/document_persist.rs::"
            "save_clamps_sequences_that_are_not_active",
            "test:crates/nle-core/src/document/tests/sequence.rs::"
            "undo_is_scoped_to_the_active_sequence",
        ):
            self.assertIn(expected, refs14)

    def test_agents_23_cites_pool_and_gap_guards(self):
        rule = next(r for r in rules() if r["id"] == "AGENTS.23")
        refs = rule["enforced_by"]
        for expected in (
            "test:crates/nle-cli/src/tui/tests/pool.rs::pool_source_marks_are_per_asset",
            "test:crates/nle-cli/src/tui/tests/command/filmstrip.rs::"
            "filmstrip_command_from_the_pool_keeps_the_pool_open",
            "test:crates/nle-core/src/action/tests/parse_track.rs::"
            "track_zero_is_refused_at_the_boundary_and_stale_indices_stay_not_found",
            "test:crates/nle-cli/src/tui/tests/render/timeline.rs::"
            "shorter_track_pads_with_a_trailing_gap",
            "test:crates/nle-cli/src/tui/tests/command/edit.rs::"
            "colon_add_refuses_track_zero",
        ):
            self.assertIn(expected, refs)
        for unrelated in (
            "a_yank_writes_the_shared_register_file",
            "crop_keys_mode_marks_keyframes_on_the_marker_row",
        ):
            self.assertFalse(
                any(unrelated in ref for ref in refs),
                f"AGENTS.23 still cites unrelated test {unrelated}",
            )

    def test_s13_registry_citations_name_real_guards(self):
        by_id = {r["id"]: r for r in rules()}
        expected = {
            "PITFALLS.sequences.011": [
                "test:crates/nle-core/src/project/tests/validate.rs::validate_rejects_a_segment_id_shared_across_tracks",
                "test:crates/nle-core/src/project/tests/validate.rs::validate_rejects_a_clip_and_transition_sharing_an_id",
                "test:crates/nle-core/src/project/tests/validate.rs::validate_rejects_a_clip_and_transition_sharing_an_id_across_tracks",
                "test:crates/nle-core/src/project/tests/validate.rs::validate_rejects_a_transition_id_shared_across_tracks",
                "test:crates/nle-core/src/project/tests/validate.rs::validate_accepts_unique_segment_ids_across_tracks",
            ],
            "PITFALLS.analysis.071": [
                "test:crates/nle-cli/tests/hostile_io.rs::the_analysis_analyzer_survives_malformed_and_oversized_lines",
                "test:crates/nle-cli/src/analysis/tests/protocol.rs::a_malformed_line_is_a_typed_bad_request",
                "test:crates/nle-cli/src/analysis/tests/protocol.rs::an_oversized_line_is_refused_without_truncation",
                "test:crates/nle-cli/src/analysis/tests/protocol.rs::a_relative_input_or_stage_path_is_refused",
                "test:crates/nle-cli/src/analysis/tests/protocol.rs::a_request_kind_must_agree_with_its_mode",
                "test:crates/nle-cli/src/analysis/tests/protocol.rs::the_analyzer_parses_grid_and_index_requests",
                "test:crates/nle-cli/src/analysis/tests/cache.rs::the_stage_file_name_is_one_plain_component",
            ],
            "PITFALLS.analysis.033": [
                "test:crates/nle-cli/tests/hostile_analysis.rs::the_analysis_analyzer_enforces_handshake_order_and_increasing_ids",
                "test:crates/nle-cli/tests/serve_analysis_run.rs::analysis_run_stores_an_allowlisted_external_product",
                "test:crates/nle-cli/tests/serve_analysis_run.rs::a_sidecar_speaking_protocol_3_is_refused_by_the_v4_host",
                "test:crates/nle-cli/src/analysis/tests/protocol.rs::an_external_task_names_the_advertised_capability_and_opaque_params",
                "test:crates/nle-cli/src/analysis/tests/protocol.rs::the_wire_request_names_the_mode_and_its_fields",
                "test:crates/nle-cli/src/analysis/tests/analyzer.rs::the_analyzer_answers_an_external_task_with_an_echo_payload",
            ],
        }
        for rule_id, refs in expected.items():
            for ref in refs:
                self.assertIn(
                    ref,
                    by_id[rule_id]["enforced_by"],
                    f"{rule_id} must cite {ref}",
                )
        stale = {
            "PITFALLS.sequences.011": [
                "project/tests/sequence.rs::a_new_project_has_one_root_sequence",
                "document/tests/invariants.rs::deterministic_seeded_edits_preserve_invariants_and_undo_redo",
                "project/tests/id.rs::clip_ids_are_fresh_across_inserts",
            ],
            "PITFALLS.analysis.033": [
                "behaviour_analysis.rs::analysis_import_stores_a_transcript_and_words_complete_uses_it",
            ],
        }
        for rule_id, refs in stale.items():
            for ref in refs:
                self.assertFalse(
                    any(ref in candidate for candidate in by_id[rule_id]["enforced_by"]),
                    f"{rule_id} still cites stale {ref}",
                )

    def test_annotations_doc_matches_work_in_frame_rule(self):
        doc = read("docs/pitfalls/annotations.md")
        self.assertNotIn("for cover centring", doc)
        self.assertNotIn("checks model `cover`", doc)
        self.assertIn("checks resolve `stretch`/`contain`/`cover` fit geometry", doc)
        self.assertIn("contain adds the letterbox padding", doc)
        self.assertIn("stretch needs no canvas", doc)
        rule = next(r for r in rules() if r["id"] == "PITFALLS.annotations.035")
        self.assertIn(
            "Work-in-frame needs canvas for contain/cover or adjustment geometry; "
            "subject-in-frame only for cover or adjustment geometry",
            rule["statement"],
        )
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

    def test_protocol_jobs_docs_publish_and_cancel_race_residuals(self):
        cli = read("docs/cli.md")
        self.assertIn(
            "Publish, CAS, cancel-race and retention edge cases are specified in\n"
            "`docs/pitfalls/protocol.md`.",
            cli,
        )
        doc = read("docs/pitfalls/protocol.md")
        jobs = doc.split("## Jobs", 1)[1].split("## Time", 1)[0]
        self.assertIn("publishes by atomic hard link", jobs)
        self.assertIn("concurrent creator between the check and rename", jobs)
        self.assertIn("no no-replace rename", jobs)
        self.assertIn("cancel racing that final commit/rename", jobs)
        self.assertIn("may land `done`", jobs)

    def test_core_jobs_module_doc_claims_no_io(self):
        source = read("crates/nle-core/src/jobs/mod.rs")
        doc = source.split("\nuse ", 1)[0]
        self.assertNotIn("pure data and file I/O", doc)
        self.assertIn("pure data and model", doc)
        self.assertIn("no filesystem I/O", doc)
        self.assertIn("nle_store::jobs", doc)

    def test_playhead_008_cites_pool_and_classification_guards(self):
        rule = next(r for r in rules() if r["id"] == "PITFALLS.playhead.008")
        refs = rule["enforced_by"]
        for expected in (
            "test:crates/nle-cli/src/tui/tests/pool.rs::"
            "toggling_the_pool_leaves_the_timeline_playhead_put",
            "test:crates/nle-cli/src/session/playhead.rs::"
            "non_media_actions_do_not_reanchor",
        ):
            self.assertIn(expected, refs)
        guards = read("docs/pitfalls/playhead.md").split("Guards:", 1)[1].split("\n", 1)[0]
        self.assertIn("`crates/nle-cli/src/tui/tests/pool.rs`", guards)
        self.assertIn("`crates/nle-cli/src/session/playhead.rs`", guards)

    def test_playhead_doc_scopes_extend_edge_landing_to_tui(self):
        doc = read("docs/pitfalls/playhead.md")
        rule = next(r for r in rules() if r["id"] == "PITFALLS.playhead.003")
        self.assertIn("TUI extend commit lands on the edge", rule["statement"])
        self.assertIn("shared media frame", rule["statement"])
        self.assertNotIn(
            "Normal edits follow the media frame (clip id + source); "
            "extend commits land on the edge",
            doc,
        )
        self.assertIn(
            "TUI armed extend commits land on the edge, serve/one-shot Extend "
            "follows the shared media anchor (source frame), and undo returns "
            "to the caller's `from`",
            doc,
        )
        for expected in (
            "test:crates/nle-cli/src/serve/tests/actions.rs::"
            "serve_applies_media_anchor_to_a_sole_extend",
            "test:crates/nle-cli/tests/behaviour_playhead_cli.rs::"
            "cli_extend_follows_the_media_frame_not_the_committed_edge",
        ):
            self.assertIn(expected, rule["enforced_by"])
        agents = " ".join(read("AGENTS.md").split())
        self.assertIn(
            "TUI armed extend lands on the edge while serve/one-shot Extend "
            "anchors by the media frame",
            agents,
        )
        self.assertNotIn("extend lands on the edge; undo/redo restore pre-edit", agents)
        agents_rule = next(r for r in rules() if r["id"] == "AGENTS.44")
        self.assertIn("TUI armed extend lands on edge", agents_rule["statement"])
        self.assertIn(
            "serve/one-shot Extend anchors by media frame",
            agents_rule["statement"],
        )
        self.assertIn("deletes keep offset or land on seam", agents_rule["statement"])
        for expected in (
            "test:crates/nle-cli/src/serve/tests/actions.rs::"
            "serve_applies_media_anchor_to_a_sole_extend",
            "test:crates/nle-cli/tests/behaviour_playhead_cli.rs::"
            "cli_extend_follows_the_media_frame_not_the_committed_edge",
        ):
            self.assertIn(expected, agents_rule["enforced_by"])
        plan = " ".join(read("PLAN.md").split())
        self.assertIn(
            "TUI armed extend commits land on the *edge* while "
            "serve/one-shot Extend anchors by the shared media frame",
            plan,
        )

    def test_atem_doc_guards_resolve_to_atem_tests(self):
        doc = read("docs/pitfalls/atem.md")
        self.assertIn("Guards:", doc)
        guards = doc.split("Guards:", 1)[1]
        refs = re.findall(r"`([^`]+)`", guards)
        paths = [ref for ref in refs if ref.endswith(".rs") or "*" in ref]
        self.assertTrue(paths, "atem.md must cite guard files")
        for rel in paths:
            self.assertNotIn("*", rel, f"atem.md guard must name real files: {rel}")
            self.assertTrue((ROOT / rel).is_file(), f"atem.md guard {rel} does not exist")
            self.assertTrue(
                is_atem_guard(ROOT, rel),
                f"atem.md guard {rel} is not an ATEM test file",
            )

        # An unrelated file mentioning ffmpeg `atempo` (or even named atempo.rs)
        # is not an ATEM guard: require a real `atem` token, not a substring.
        with tempfile.TemporaryDirectory() as td:
            fixture = Path(td)
            effects = fixture / "crates/nle-ffmpeg/src/graph/effects.rs"
            effects.parent.mkdir(parents=True)
            effects.write_text("#[test]\nfn audio_atempo() {}\n")
            self.assertFalse(
                is_atem_guard(fixture, "crates/nle-ffmpeg/src/graph/effects.rs")
            )
            atempo = fixture / "crates/nle-ffmpeg/src/atempo.rs"
            atempo.write_text("#[test]\nfn unrelated() {}\n")
            self.assertFalse(is_atem_guard(fixture, "crates/nle-ffmpeg/src/atempo.rs"))

    def test_transitions_doc_guards_include_delete_matrix(self):
        doc = read("docs/pitfalls/transitions.md")
        guards = doc.split("Guards:", 1)[1]
        for rel, symbols in [
            (
                "crates/nle-core/src/edit/tests/matrix.rs",
                ["fn deleting_a_gap_left_of_a_blend_restores_the_clip_side"],
            ),
            (
                "crates/nle-core/src/edit/tests/clip/delete.rs",
                ["fn range_delete_restores_boundary_transition_handles"],
            ),
            (
                "crates/nle-core/src/edit/tests/rational.rs",
                [
                    "fn retime_transition_refuses_a_hostile_denominator_instead_of_panicking",
                    "fn retime_incoming_side_refuses_a_hostile_denominator_instead_of_panicking",
                ],
            ),
        ]:
            self.assertIn(
                f"`{rel}`",
                guards,
                f"transitions.md guard citation missing {rel}",
            )
            source = read(rel)
            for symbol in symbols:
                self.assertIn(
                    symbol,
                    source,
                    f"transitions guard {rel} lost {symbol}",
                )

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

    def test_registry_validation_ignores_comment_and_string_test_ghosts(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td) / "repo"
            copy_repo(repo)
            registry = repo / "docs" / "standards.toml"
            text = registry.read_text()
            old = (
                "test:crates/nle-core/src/time.rs::"
                "checked_frame_conversion_refuses_an_unrepresentable_grid"
            )
            self.assertIn(old, text)
            ghost = repo / "crates/nle-core/src/ghost.rs"
            ghost.write_text(
                "/// #[test]\n"
                "/// fn ghost_doc() {}\n"
                'const GHOST: &str = "#[test] fn ghost_str() {}";\n'
            )
            for fn_name in ("ghost_doc", "ghost_str"):
                registry.write_text(
                    text.replace(
                        old,
                        f"test:crates/nle-core/src/ghost.rs::{fn_name}",
                        1,
                    )
                )
                result = run_standards(repo)
                self.assertNotEqual(result.returncode, 0, result.stdout)
                self.assertIn(
                    f"test function '{fn_name}' is not a #[test]",
                    result.stderr,
                )
            real = repo / "crates/nle-core/src/real_tests.rs"
            real.write_text(
                "#[test] /* comment */\n"
                "fn real_block() {}\n"
                "#[test]\n"
                '#[should_panic(expected = "a ] b")]\n'
                "fn real_panic_attr() {}\n"
            )
            for fn_name in ("real_block", "real_panic_attr"):
                registry.write_text(
                    text.replace(
                        old,
                        f"test:crates/nle-core/src/real_tests.rs::{fn_name}",
                        1,
                    )
                )
                result = run_standards(repo)
                self.assertEqual(result.returncode, 0, result.stderr)

    def test_expected_spawn_allowlist_matches_actual_spawn_counts(self):
        baseline = run_boundaries(ROOT)
        self.assertEqual(baseline.returncode, 0, baseline.stderr)
        script = read("scripts/standards-boundaries.sh")
        self.assertNotIn('"crates/nle-ffmpeg/src/graph/normalize.rs": 1', script)
        entry = '    "crates/nle-ffmpeg/src/trim.rs": 1,\n'
        self.assertIn(entry, script)
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td) / "repo"
            copy_repo(repo)
            guard = repo / "scripts" / "standards-boundaries.sh"
            original = guard.read_text()
            # A stale budget for a file with zero actual spawns (the former
            # normalize.rs entry) may not pass.
            guard.write_text(
                original.replace(
                    entry,
                    entry + '    "crates/nle-ffmpeg/src/graph/normalize.rs": 1,\n',
                    1,
                )
            )
            result = run_boundaries(repo)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn("stale ffmpeg/ffprobe spawn allowlist entry", result.stderr)
            self.assertIn("crates/nle-ffmpeg/src/graph/normalize.rs", result.stderr)
            # An actual spawn over budget also fails.
            guard.write_text(
                original.replace(entry, '    "crates/nle-ffmpeg/src/trim.rs": 0,\n', 1)
            )
            result = run_boundaries(repo)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn("unexpected ffmpeg/ffprobe spawn site(s)", result.stderr)
            # Removing a needed budget row fails as an unlisted site.
            guard.write_text(original.replace(entry, "", 1))
            result = run_boundaries(repo)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn(
                "new production ffmpeg/ffprobe spawn site is not in the checked invocation allowlist",
                result.stderr,
            )

    def test_mpv_ffmpeg_doc_scopes_measurement_progress_to_callback_callers(self):
        doc = read("docs/pitfalls/mpv-ffmpeg.md")
        self.assertIn("callback-aware deliverable/job exports", doc)
        self.assertIn(
            "normalize measurement reports progress and honours cancel only when "
            "the caller supplies a progress callback/cancel flag",
            doc,
        )
        self.assertIn("plain export/export_quiet keep the blocking no-progress measurement", doc)
        self.assertNotIn(
            "deliverable/job measurement reports progress and honours cancel);",
            doc,
        )
        rule = next(r for r in rules() if r["id"] == "PITFALLS.mpv-ffmpeg.045")
        self.assertEqual(
            rule["statement"],
            "Proxy previews never measure; audio master and callback-aware deliverable/job exports do, threading progress/cancel into normalize measurement while plain export stays blocking.",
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
            calls = {
                "exists": "std::path::Path::exists(p)",
                "try_exists": "Path::try_exists(p)",
                "is_file": "Path::is_file(p)",
                "is_dir": "Path::is_dir(p)",
                "metadata": "std::path::Path::metadata(p)",
            }
            for name, call in calls.items():
                (repo / f"crates/nle-protocol/src/bad_ufcs_{name}.rs").write_text(
                    "fn bad(p: &std::path::Path) {"
                    f" let _ = {call}; }}\n"
                )
            (repo / "crates/nle-protocol/src/bad_alias_ufcs.rs").write_text(
                "use std::path::Path as P;\n"
                "fn bad(p: &P) { let _ = P::exists(p); }\n"
            )
            (repo / "crates/nle-protocol/src/bad_metadata_x.rs").write_text(
                "fn bad(x: &std::path::Path) { let _ = x.metadata(); }\n"
            )
            result = run_boundaries(repo)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn(
                "nle-protocol must not probe the filesystem through Path methods",
                result.stderr,
            )
            self.assertIn("bad_probe.rs", result.stderr)
            for name in calls:
                self.assertIn(f"bad_ufcs_{name}.rs", result.stderr)
            self.assertIn("bad_alias_ufcs.rs", result.stderr)
            self.assertIn("bad_metadata_x.rs", result.stderr)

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
            (repo / "crates/nle-core/src/bad_process_alias.rs").write_text(
                "use std::process::{self as p};\nfn bad() { p::exit(1); }\n"
            )
            (repo / "crates/nle-core/src/bad_env.rs").write_text(
                "fn bad() {\n"
                "    let _ = std::env::current_dir();\n"
                "    let _ = std::env::temp_dir();\n"
                '    let _ = std::env::var("X");\n'
                "    let _ = std::env::args();\n"
                "    let _ = std::env::vars();\n"
                "    let _ = std::env::vars_os();\n"
                "    let _ = std::env::current_exe();\n"
                '    let _ = std::env::set_current_dir("/tmp");\n'
                "}\n"
            )
            (repo / "crates/nle-core/src/bad_env_alias.rs").write_text(
                "use std::env as e;\nfn bad() { let _ = e::current_dir(); }\n"
            )
            (repo / "crates/nle-core/src/bad_env_glob.rs").write_text(
                "use std::env::{self, *};\nfn bad() { let _ = current_dir(); }\n"
            )
            (repo / "crates/nle-core/src/bad_stdio.rs").write_text(
                "fn bad() {\n"
                "    let _ = std::io::stdin();\n"
                "    let _ = std::io::stdout();\n"
                "    let _ = std::io::stderr();\n"
                "}\n"
            )
            (repo / "crates/nle-core/src/bad_io_alias.rs").write_text(
                "use std::io as i;\nfn bad() { let _ = i::stdin(); }\n"
            )
            (repo / "crates/nle-core/src/bad_io_glob.rs").write_text(
                "use std::io::*;\nfn bad() { let _ = stdin(); }\n"
            )
            (repo / "crates/nle-core/src/bad_io_group_glob.rs").write_text(
                "use std::io::{self, *};\nfn bad() { let _ = stderr(); }\n"
            )
            (repo / "crates/nle-core/src/bad_io_bare.rs").write_text(
                "fn bad() { let _ = stdout(); }\n"
            )
            (repo / "crates/nle-core/src/good_macro.rs").write_text(
                'const V: &str = env!("CARGO_PKG_VERSION");\n'
                'const O: Option<&str> = option_env!("X");\n'
                "fn ok(_: std::io::Error) -> (&'static str, Option<&'static str>) { (V, O) }\n"
            )
            result = run_boundaries(repo)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            for name in (
                "bad_exit.rs",
                "bad_process_alias.rs",
                "bad_env.rs",
                "bad_env_alias.rs",
                "bad_env_glob.rs",
                "bad_stdio.rs",
                "bad_io_alias.rs",
                "bad_io_glob.rs",
                "bad_io_group_glob.rs",
                "bad_io_bare.rs",
            ):
                self.assertIn(name, result.stderr)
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
                + '\n[replace]\n"serde:1.0.0" = { path = "vendor/serde" }\n'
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
                + '\n[replace]\n"serde:1.0.0" = { path = "../serde" }\n'
            )
            config = repo / ".cargo" / "config.toml"
            config.write_text(
                config.read_text()
                + '\n[source.crates-io]\nreplace-with = "evil"\n'
                + '\n[source.evil]\ngit = "https://example.com/repo"\n'
            )
            legacy_config = repo / ".cargo" / "config"
            legacy_config.write_text(
                '[source.crates-io]\nreplace-with = "evil"\n'
            )
            result = run_boundaries(repo)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn(
                "workspace [patch.*] dependency source overrides are forbidden",
                result.stderr,
            )
            self.assertIn(
                "workspace [replace] dependency source overrides are forbidden",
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
            self.assertIn(
                "[replace] dependency source overrides are forbidden",
                result.stderr,
            )
            self.assertIn(
                ".cargo/config.toml:1: cargo config must not define"
                " [source.*], replace-with or git source overrides",
                result.stderr,
            )
            self.assertIn(
                ".cargo/config:1: cargo config must not define"
                " [source.*], replace-with or git source overrides",
                result.stderr,
            )

    def test_boundary_guard_expert_scan_ignores_ancestor_tests_dir(self):
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td) / "tests" / "repo"
            copy_repo(repo)
            baseline = run_boundaries(repo)
            self.assertEqual(baseline.returncode, 0, baseline.stderr)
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
            violations = [
                line
                for line in result.stderr.splitlines()
                if line.startswith("standards-boundaries: ")
                and "violation(s)" not in line
            ]
            self.assertTrue(violations, result.stderr)
            for line in violations:
                self.assertIn("experts/clip/build.rs:", line)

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


def rust_code_only(text: str) -> str:
    """Blank Rust comments and string/char literals, preserving length."""
    out: list[str] = []
    i = 0
    n = len(text)

    def blank(start: int, end: int) -> None:
        for ch in text[start:end]:
            out.append("\n" if ch == "\n" else " ")

    while i < n:
        if text.startswith("//", i):
            end = text.find("\n", i)
            end = n if end == -1 else end
            blank(i, end)
            i = end
            continue
        if text.startswith("/*", i):
            depth = 1
            j = i + 2
            while j < n and depth:
                if text.startswith("/*", j):
                    depth += 1
                    j += 2
                elif text.startswith("*/", j):
                    depth -= 1
                    j += 2
                else:
                    j += 1
            blank(i, j)
            i = j
            continue
        c = text[i]
        prev_ident = i > 0 and (text[i - 1].isalnum() or text[i - 1] == "_")
        raw_start = None
        if not prev_ident:
            if c == "r":
                raw_start = i + 1
            elif c in "bc" and i + 1 < n and text[i + 1] == "r":
                raw_start = i + 2
        if raw_start is not None:
            j = raw_start
            hashes = 0
            while j < n and text[j] == "#":
                hashes += 1
                j += 1
            if j < n and text[j] == '"':
                close = '"' + "#" * hashes
                end = text.find(close, j + 1)
                end = n if end == -1 else end + len(close)
                blank(i, end)
                i = end
                continue
        if c == '"' or (
            c in "bc" and i + 1 < n and text[i + 1] == '"' and not prev_ident
        ):
            start = i
            j = i + (2 if c in "bc" else 1)
            while j < n:
                ch = text[j]
                if ch == "\\":
                    j += 2
                    continue
                if ch == '"':
                    j += 1
                    break
                j += 1
            blank(start, min(j, n))
            i = min(j, n)
            continue
        if c == "b" and i + 1 < n and text[i + 1] == "'" and not prev_ident:
            start = i
            j = i + 2
            if j < n and text[j] == "\\":
                j += 2
                while j < n and text[j] != "'":
                    j += 1
            elif j < n:
                j += 1
            if j < n and text[j] == "'":
                j += 1
            blank(start, j)
            i = j
            continue
        if c == "'":
            j = i + 1
            literal = False
            if j < n and text[j] == "\\":
                k = j + 1
                if k < n and text[k] == "u" and k + 1 < n and text[k + 1] == "{":
                    close_brace = text.find("}", k + 2)
                    k = n if close_brace == -1 else close_brace + 1
                else:
                    k += 1
                if k < n and text[k] == "'":
                    j = k + 1
                    literal = True
            elif j + 1 < n and text[j] != "\n" and text[j + 1] == "'":
                j += 2
                literal = True
            if literal:
                blank(i, j)
                i = j
                continue
        out.append(c)
        i += 1
    return "".join(out)


TEST_ATTR_RE = re.compile(r"#\s*\[\s*(?:[A-Za-z_][\w:]*::)?test\b[^\]]*\]")
ATTR_RE = re.compile(r"#\s*\[[^\]]*\]\s*")
FN_RE = re.compile(
    r"(?:pub(?:\s*\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?"
    r"fn\s+([A-Za-z_]\w*)"
)


def test_functions(path: Path) -> set[str]:
    text = rust_code_only(path.read_text())
    names: set[str] = set()
    for match in TEST_ATTR_RE.finditer(text):
        i = match.end()
        while True:
            while i < len(text) and text[i].isspace():
                i += 1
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
