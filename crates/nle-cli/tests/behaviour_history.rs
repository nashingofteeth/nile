//! Behaviour: `nile history` reads the sidecar log of one sequence.
//!
//! Every edit is a real CLI action, so the sidecar is the one the TUI and
//! server write; no fixture pokes at `HistoryEntry` directly.

mod common;

use common::*;
use serde_json::Value;
use std::path::Path;

#[test]
fn an_untouched_sequence_has_no_history() {
    let s = Sandbox::new();
    s.base();
    assert_eq!(s.ok(&["history"]), "no history for sequence #1\n");
}

#[test]
fn history_lists_applied_edits_newest_first_then_redos() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["split", "--at", "1"]);
    s.ok(&["trim-in", "--at", "0.5"]);

    let out = s.ok(&["history"]);
    assert!(out.contains("#1 done"), "{out}");
    assert!(out.contains("#2 done"), "{out}");
    assert!(out.contains("human"), "{out}");
    assert!(out.contains("frame "), "{out}");
    assert!(!out.contains("── now ──"), "nothing is undone yet:\n{out}");

    s.ok(&["undo"]);
    let out = s.ok(&["history"]);
    assert!(
        out.contains("── now ──"),
        "the redo divider appears:\n{out}"
    );
    assert!(out.contains("#1 redo"), "{out}");
    assert!(out.contains("#1 done"), "{out}");
    // The divider sits before the redo half, not between the applied rows.
    let divider = out.find("── now ──").expect("divider");
    let done = out.find("#1 done").expect("applied row");
    let redo = out.find("#1 redo").expect("redo row");
    assert!(done < divider && divider < redo, "{out}");
}

#[test]
fn a_cli_extend_undo_returns_to_the_stored_cursor() {
    // Extend has no time of its own in the CLI: the edit is made from the
    // stored cursor, so undo restores it rather than the old clip tail edge.
    let s = Sandbox::new();
    s.base();
    s.ok(&["seek", "1.5"]);
    s.ok(&["extend", "--clip", "1", "--edge", "out", "--to", "3"]);
    s.ok(&["undo"]);
    let json: Value = serde_json::from_str(&s.ok(&["show", "--json"])).expect("show json");
    assert_eq!(
        json["sequences"][0]["playhead"], "3/2",
        "undo lands on the stored cursor, not the armed edge"
    );
}

#[test]
fn a_cli_transition_undo_returns_to_its_at() {
    // A one-shot edit is made from its own `--at`; `transition` was the one
    // verb missing from that list, so its undo returned to the stored cursor.
    let s = Sandbox::new();
    s.base();
    s.ok(&["seek", "1"]);
    s.ok(&["transition", "--at", "2", "--frames", "10"]);
    s.ok(&["undo"]);
    let json: Value = serde_json::from_str(&s.ok(&["show", "--json"])).expect("show json");
    assert_eq!(
        json["sequences"][0]["playhead"], "2/1",
        "undo lands on the transition's --at, not the old cursor"
    );
}

#[test]
fn history_json_is_the_wire_shape() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["split", "--at", "1"]);
    s.ok(&["trim-in", "--at", "0.5"]);
    s.ok(&["undo"]);

    let json: Value = serde_json::from_str(&s.ok(&["history", "--json"])).expect("history json");
    assert_eq!(json["sequence"], 1);
    assert_eq!(json["depth"], 1);
    let entries = json["entries"].as_array().expect("entries");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["state"], "done");
    assert_eq!(entries[0]["position"], 1);
    assert_eq!(entries[1]["state"], "undone");
    assert_eq!(entries[1]["position"], 1);
    assert_eq!(entries[0]["provenance"]["actor"], "Human");
    assert!(entries[0]["provenance"]["at"].as_u64().unwrap() > 0);
    assert!(entries[0]["desc"].is_string());
}

#[test]
fn history_limit_keeps_the_newest_entries() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["split", "--at", "1"]);
    s.ok(&["split", "--at", "3"]);
    s.ok(&["trim-in", "--at", "0.5"]);

    let out = s.ok(&["history", "--limit", "1"]);
    assert!(out.contains("#1 done"), "{out}");
    assert!(!out.contains("#2 done"), "older rows are truncated:\n{out}");

    let json: Value =
        serde_json::from_str(&s.ok(&["history", "--json", "--limit", "2"])).expect("json");
    assert_eq!(json["entries"].as_array().unwrap().len(), 2);
    assert_eq!(json["depth"], 3, "depth still reports the whole stack");
}

#[cfg(unix)]
#[test]
fn history_reads_a_symlinked_projects_legacy_sidecar() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["split", "--at", "1"]);
    let current = s.state_dir().join("history.json");
    let legacy = s.file("p.history.json");
    std::fs::copy(&current, &legacy).expect("seed the legacy sidecar");
    std::fs::remove_file(&current).expect("remove the current sidecar");
    std::os::unix::fs::symlink("p.json", s.path().join("alias.json")).expect("alias");

    let out = s.ok_on("alias.json", &["history"]);
    assert!(
        out.contains("#1 done"),
        "a symlink spelling reads the real project's legacy history: {out}"
    );
    assert!(
        !current.exists(),
        "a read must not migrate the legacy sidecar"
    );
}

#[test]
fn history_read_does_not_migrate_a_legacy_sidecar() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["split", "--at", "1"]);

    // Move the only sidecar to the pre-state-directory location.
    let current = s.state_dir().join("history.json");
    let legacy = s.file("p.history.json");
    std::fs::copy(&current, &legacy).expect("seed the legacy sidecar");
    std::fs::remove_file(&current).expect("remove the current sidecar");

    let out = s.ok(&["history"]);
    assert!(out.contains("#1 done"), "{out}");
    assert!(
        !current.exists(),
        "a read must not migrate (create) the current sidecar"
    );
    assert!(legacy.exists(), "the legacy sidecar is left where it was");
}

// The middle `.nile/<stem>/history.json` layout shipped before the keyed
// state dir. It must not look like "no history": a read refuses it, and
// migrate backs it up/resets it (the v26→v32 path already runs that).
#[test]
fn an_old_stem_history_is_refused_then_migrated() {
    let s = Sandbox::new();
    s.base();
    let old = s.path().join(".nile").join("p").join("history.json");
    std::fs::create_dir_all(old.parent().expect("old stem dir")).expect("old stem dir");
    std::fs::write(&old, r#"{"version":28,"stacks":{}}"#).expect("write old history");

    let error = s.err(&["history"]);
    assert!(
        error.contains("old .nile/<stem>/ layout") && error.contains("nile project migrate"),
        "an old-layout sidecar is refused with the fix:\n{error}"
    );

    let out = s.ok(&["project", "migrate"]);
    assert!(out.contains("already v34"), "{out}");
    assert!(!old.exists(), "migrate removed the old-layout sidecar");
    assert!(
        Path::new(&format!("{}.v28.bak", old.display())).exists(),
        "the old-layout sidecar was backed up"
    );
    assert_eq!(
        s.ok(&["history"]),
        "no history for sequence #1\n",
        "history reads empty after the reset"
    );
}

#[test]
fn history_rejects_a_corrupt_or_old_sidecar() {
    let s = Sandbox::new();
    s.base();
    let current = s.state_dir().join("history.json");
    std::fs::create_dir_all(current.parent().expect("state dir")).expect("state dir");
    std::fs::write(&current, "not json").expect("write corrupt sidecar");

    let corrupt = s.err(&["history"]);
    assert!(
        corrupt.contains("corrupt history file"),
        "a corrupt sidecar is reported, not treated as empty:\n{corrupt}"
    );

    std::fs::write(&current, r#"{"version":9999,"stacks":{}}"#).expect("write old sidecar");
    let old = s.err(&["history"]);
    assert!(
        old.contains("history version 9999 unsupported"),
        "an old sidecar is rejected with its version:\n{old}"
    );
}

#[test]
fn history_sequence_reads_a_stack_without_switching() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["split", "--at", "1"]);
    s.ok(&["sequence", "add", "Second", "--fps", "30/1"]);
    s.ok(&["sequence", "use", "2"]);

    let second = s.ok(&["history"]);
    assert_eq!(second, "no history for sequence #2\n");
    let first = s.ok(&["history", "--sequence", "1"]);
    assert!(first.contains("#1 done"), "{first}");
    let listing = s.ok(&["sequence", "ls"]);
    assert!(
        listing.contains("* #2"),
        "reading a history does not switch the active sequence:\n{listing}"
    );
    assert!(
        s.err(&["history", "--sequence", "99"])
            .contains("no sequence #99")
    );
}

/// A write path must refuse an old/corrupt sidecar, not reset it: the next
/// save would otherwise overwrite the user's undo history with one entry.
#[test]
fn a_write_refuses_an_old_sidecar_instead_of_resetting_it() {
    let s = Sandbox::new();
    s.base();
    let current = s.state_dir().join("history.json");
    std::fs::create_dir_all(current.parent().expect("state dir")).expect("state dir");
    let old = br#"{"version":9999,"stacks":{}}"#;
    std::fs::write(&current, old).expect("write old sidecar");

    let err = s.err(&["trim-in", "--at", "0.5"]);
    assert!(
        err.contains("history version 9999 unsupported"),
        "the write refuses the old sidecar:\n{err}"
    );
    assert_eq!(
        std::fs::read(&current).expect("read sidecar"),
        old,
        "the old sidecar is not overwritten"
    );
}

#[test]
fn an_adjacent_old_history_is_reset_by_migrate() {
    let s = Sandbox::new();
    s.base();
    let adjacent = s.file("p.history.json");
    std::fs::write(&adjacent, r#"{"version":28,"stacks":{}}"#).expect("old adjacent");
    let out = s.ok(&["project", "migrate"]);
    assert!(out.contains("already v34"), "{out}");
    assert!(!adjacent.exists(), "migrate removed the adjacent sidecar");
    assert!(
        Path::new(&format!("{}.v28.bak", adjacent.display())).exists(),
        "the adjacent sidecar was backed up"
    );
    assert_eq!(s.ok(&["history"]), "no history for sequence #1\n");
}

#[test]
fn refused_commands_do_not_migrate_a_legacy_history_sidecar() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["split", "--at", "1"]);
    let current = s.state_dir().join("history.json");
    let legacy = s.file("p.history.json");
    std::fs::copy(&current, &legacy).expect("copy legacy sidecar");
    std::fs::remove_file(&current).expect("remove current sidecar");
    assert!(!current.exists());
    let before = s.read(P);

    let refused: &[&[&str]] = &[
        &["sequence", "rm", "99"],
        &["sequence", "regenerate", "1"],
        &["group", "rm", "99"],
        &["add", "nope.mp4"],
        &["import", "nope.mp4"],
    ];
    for argv in refused {
        let error = s.err(argv);
        assert!(!error.contains("panicked"), "{argv:?}: {error}");
        assert!(
            !current.exists(),
            "{argv:?} migrated the legacy history on a refused command:\n{error}"
        );
        assert!(legacy.exists(), "{argv:?} removed the legacy sidecar");
        assert_eq!(s.read(P), before, "{argv:?} wrote the project");
    }

    // A successful write still lands the current sidecar from the legacy stack.
    s.ok(&["trim-in", "--at", "0.5"]);
    assert!(
        current.is_file(),
        "a successful history save migrates the legacy sidecar"
    );
}

#[test]
fn a_v28_project_migrates_effect_keys_through_the_cli() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["effect", "eq", "--clip", "1", "--brightness", "0.25"]);
    let mut v: serde_json::Value = serde_json::from_str(&s.read(P)).expect("project json");
    v["version"] = serde_json::json!(28);
    s.write(P, &serde_json::to_string_pretty(&v).expect("json"));
    let out = s.ok(&["project", "migrate"]);
    assert!(out.contains("v28") || out.contains("upgraded"), "{out}");
    let after: serde_json::Value = serde_json::from_str(&s.read(P)).expect("migrated json");
    assert_eq!(after["version"], 34);
    assert!(s.file("p.json.v28.bak").exists());
    let effects = &after["sequences"][0]["timeline"]["tracks"][0]["segments"][0]["Clip"]["effects"];
    assert_eq!(effects[0]["Eq"]["brightness"], 0.25);
    assert!(effects[0]["Eq"].get("keys").is_none());
}
