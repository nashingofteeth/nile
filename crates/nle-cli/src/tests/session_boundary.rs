//! The CLI/TUI/serve edit-and-save boundary stays on `crate::session`.

use std::path::Path;

/// Production files allowed to use direct Document/save APIs: whole-project
/// rebuilds/imports and scratch dumps use the shared `session::WriteGuard`
/// helpers; reloads rebuild a `Session` from the files it just read.
const ALLOWED: &[(&str, &str)] = &[
    ("cmd/project/init.rs", "whole-project rebuild"),
    (
        "cmd/import/mod.rs",
        "import rebuild via session write guards",
    ),
    ("cmd/project/add.rs", "legacy add via session write guards"),
    (
        "cmd/project/sequence.rs",
        "sequence settings via session write guards",
    ),
    (
        "cmd/project/show.rs",
        "project settings via session write guards",
    ),
    ("tui/run.rs", "scratch dump copy"),
    ("tui/persist.rs", "reload into Session::from_histories"),
    (
        "cmd/project/migrate.rs",
        "whole-project migration with backup/rollback",
    ),
];

fn production_sources(dir: &Path, root: &Path, out: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(dir).expect("read src") {
        let path = entry.expect("entry").path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if path.is_dir() {
            if name == "tests" || name == "session" {
                continue;
            }
            production_sources(&path, root, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") && name != "tests.rs" {
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, std::fs::read_to_string(&path).expect("read")));
        }
    }
}

#[test]
fn edits_and_saves_stay_behind_the_session_boundary() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut sources = Vec::new();
    production_sources(&src, &src, &mut sources);
    assert!(!sources.is_empty(), "the source walk must find files");
    let forbidden = [
        "Document::edit",
        ".edit_actions(",
        "Project::save(",
        "Document::save(",
        "doc.save(",
        "copy_project.save(",
        "Document::rebuild(",
        "Document::with_histories(",
        "Document::new(",
        ".save(project_path",
    ];
    for (rel, text) in &sources {
        let allowed = ALLOWED.iter().find(|(path, _)| path == rel);
        for needle in forbidden {
            if text.contains(needle) {
                let Some((_, reason)) = allowed else {
                    panic!("{rel} bypasses crate::session with {needle}");
                };
                assert!(!reason.is_empty());
            }
        }
    }
    let read = |rel: &str| std::fs::read_to_string(src.join(rel)).expect(rel);
    assert!(read("session/mod.rs").contains("edits go through this one"));
    assert!(read("cmd/mod.rs").contains("Session::load"));
    assert!(read("serve/mod.rs").contains("Session::load"));
    assert!(read("cmd/project/launcher.rs").contains("Session::open_or_new"));
}
