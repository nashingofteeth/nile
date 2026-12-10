//! Behaviour: `nile intent` read commands must not write project state.
//!
//! Listing/showing an intent is a read. Loading the session for it must not
//! copy legacy sidecars into `.nile/<project>/`, which a later write would
//! then treat as the current state.

mod common;

use common::*;

#[test]
fn intent_read_does_not_migrate_legacy_sidecars() {
    let s = Sandbox::new();
    s.base();
    std::fs::write(s.file("p.history.json"), r#"{"version":29,"stacks":{}}"#)
        .expect("seed legacy history");
    std::fs::write(s.file("p.clipboard.json"), r#"{"version":1,"entries":[]}"#)
        .expect("seed legacy clipboard");

    let out = s.ok(&["intent", "ls"]);
    assert!(out.contains("no intents"), "{out}");
    let state = s.state_dir();
    assert!(
        !state.join("history.json").exists(),
        "a read migrated the legacy history"
    );
    assert!(
        !state.join("clipboard.json").exists(),
        "a read migrated the legacy clipboard"
    );
}
