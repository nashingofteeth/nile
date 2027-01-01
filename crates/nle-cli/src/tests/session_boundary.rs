//! The CLI/TUI/serve edit-and-save boundary stays on `crate::session`.

use std::path::Path;

/// Production files allowed to use direct Document/save/edit APIs: whole-project
/// rebuilds/imports and scratch dumps use the shared `session::WriteGuard`
/// helpers; reloads rebuild a `Session` from the files it just read; the
/// session itself is the one allowed edit/save frontend.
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
    (
        "session/edit.rs",
        "session action/batch/preflight and transition query frontend",
    ),
    (
        "session/mod.rs",
        "session load/save and history lifecycle frontend",
    ),
    ("session/state.rs", "session snapshot save/rollback"),
];

/// `edit` module items that are data types, sidecar plumbing or shared
/// whole-project clamps; operations and read queries need a session helper.
const ALLOWED_EDIT_ITEMS: &[(&str, &str)] = &[
    ("Actor", "provenance actor type"),
    ("EditError", "error type"),
    ("Histories", "undo sidecar store"),
    ("History", "undo stack type"),
    ("HistoryEntryState", "history view type"),
    ("HISTORY_VERSION", "history format version"),
    ("UndoOutcome", "undo result type"),
    ("clamp_project", "whole-project rebuild/import clamp"),
    ("clamp_project_all", "whole-project migration clamp"),
];

const FORBIDDEN: &[(&str, &str)] = &[
    ("Document::edit", "raw Document edit"),
    (".edit(", "raw Document edit"),
    (".edit_actions(", "raw Document batch edit"),
    ("Project::save(", "raw project save"),
    ("Document::save(", "raw document save"),
    ("doc.save(", "raw document save"),
    ("copy_project.save(", "raw scratch save"),
    ("Document::rebuild(", "raw document rebuild"),
    ("Document::with_histories(", "raw document construction"),
    ("Document::new(", "raw document construction"),
    (".save(project_path", "raw project save"),
    ("Document::apply", "raw Document apply"),
    ("EditOp::", "raw edit op"),
    ("action::run_action", "direct action executor"),
];

fn is_ident(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Strip comments and string/char literals so prose and fixtures cannot
/// trigger (or hide) a boundary reference.
fn strip_code(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let mut depth = 1;
            i += 2;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            out.push(' ');
            continue;
        }
        if b == b'"' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                } else if bytes[i] == b'"' {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            out.push_str("\"\"");
            continue;
        }
        if b == b'r' && (bytes.get(i + 1) == Some(&b'#') || bytes.get(i + 1) == Some(&b'"')) {
            let mut j = i + 1;
            let mut hashes = 0;
            while bytes.get(j) == Some(&b'#') {
                hashes += 1;
                j += 1;
            }
            if bytes.get(j) == Some(&b'"') {
                j += 1;
                let mut end = bytes.len();
                while j < bytes.len() {
                    if bytes[j] == b'"' {
                        let mut h = 0;
                        while h < hashes && bytes.get(j + 1 + h) == Some(&b'#') {
                            h += 1;
                        }
                        if h == hashes {
                            end = j + 1 + hashes;
                            break;
                        }
                    }
                    j += 1;
                }
                i = end;
                out.push_str("\"\"");
                continue;
            }
        }
        if b == b'\'' {
            let mut j = i + 1;
            if bytes.get(j) == Some(&b'\\') {
                j += 2;
            } else {
                j += 1;
            }
            if bytes.get(j) == Some(&b'\'') {
                i = j + 1;
                out.push_str("''");
                continue;
            }
        }
        let ch = source[i..].chars().next().expect("char boundary");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// `.apply(` receivers that are not the serve handler or protocol client are
/// raw model applies; `Document::apply` is caught by [`FORBIDDEN`].
fn disallowed_apply(code: &str) -> Option<String> {
    let bytes = code.as_bytes();
    let mut i = 0;
    while let Some(pos) = code[i..].find(".apply(") {
        let at = i + pos;
        let mut j = at;
        while j > 0 && bytes[j - 1].is_ascii_whitespace() {
            j -= 1;
        }
        let end = j;
        while j > 0 && is_ident(bytes[j - 1]) {
            j -= 1;
        }
        let receiver = &code[j..end];
        if !matches!(receiver, "self" | "client") {
            return Some(receiver.to_string());
        }
        i = at + ".apply(".len();
    }
    None
}

/// Every item named after `edit::`, including brace imports.
fn referenced_edit_items(code: &str) -> Vec<String> {
    let bytes = code.as_bytes();
    let mut items = Vec::new();
    let mut i = 0;
    while let Some(pos) = code[i..].find("edit::") {
        let at = i + pos;
        if at > 0 && is_ident(bytes[at - 1]) {
            i = at + "edit::".len();
            continue;
        }
        let mut j = at + "edit::".len();
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if bytes.get(j) == Some(&b'{') {
            let start = j + 1;
            let end = code[j..].find('}').map(|off| j + off).unwrap_or(code.len());
            for item in code[start..end].split(',') {
                let item = item.trim();
                if !item.is_empty() {
                    let name = item.rsplit("::").next().unwrap_or(item).trim();
                    items.push(name.to_string());
                }
            }
            i = end.saturating_add(1);
        } else {
            let start = j;
            while j < bytes.len() && is_ident(bytes[j]) {
                j += 1;
            }
            if j > start {
                items.push(code[start..j].to_string());
            }
            i = j.max(at + "edit::".len());
        }
    }
    items
}

fn production_sources(dir: &Path, root: &Path, out: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(dir).expect("read src") {
        let path = entry.expect("entry").path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if path.is_dir() {
            if name == "tests" {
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

fn scan_sources(sources: &[(String, String)]) -> Vec<String> {
    let mut violations = Vec::new();
    for (rel, raw) in sources {
        if let Some((_, reason)) = ALLOWED.iter().find(|(path, _)| path == rel) {
            assert!(!reason.is_empty(), "allowed entry {rel} needs a rationale");
            continue;
        }
        let code = strip_code(raw);
        for (needle, why) in FORBIDDEN {
            if code.contains(needle) {
                violations.push(format!("{rel}: {why} ({needle})"));
            }
        }
        if let Some(receiver) = disallowed_apply(&code) {
            violations.push(format!("{rel}: raw .apply on `{receiver}`"));
        }
        for item in referenced_edit_items(&code) {
            if !ALLOWED_EDIT_ITEMS.iter().any(|(name, _)| *name == item) {
                violations.push(format!("{rel}: direct edit::{item}"));
            }
        }
        for alias in ["use nle_core::edit as", "use nle_core::action as"] {
            if code.contains(alias) {
                violations.push(format!("{rel}: aliased core import ({alias})"));
            }
        }
    }
    violations
}

#[test]
fn edits_and_saves_stay_behind_the_session_boundary() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut sources = Vec::new();
    production_sources(&src, &src, &mut sources);
    assert!(!sources.is_empty(), "the source walk must find files");
    let violations = scan_sources(&sources);
    assert!(
        violations.is_empty(),
        "session boundary violations:\n{}",
        violations.join("\n")
    );
    let read = |rel: &str| std::fs::read_to_string(src.join(rel)).expect(rel);
    assert!(read("session/mod.rs").contains("edits go through this one"));
    assert!(read("cmd/mod.rs").contains("Session::load"));
    assert!(read("serve/mod.rs").contains("Session::load"));
    assert!(read("cmd/project/launcher.rs").contains("Session::open_or_new"));
}

#[test]
fn the_session_boundary_guard_catches_direct_core_mutations_and_queries() {
    let cases = [
        (
            "direct run_action",
            "fn f() { nle_core::action::run_action(&mut p, &mut h, &mut None, a, 0.0); }",
        ),
        ("Document::apply", "fn f() { Document::apply(batch, 0); }"),
        ("raw document apply", "fn f() { document.apply(batch, 0); }"),
        ("raw edit op", "fn f() { probe.ops[0].apply(&mut p); }"),
        (
            "raw edit operation",
            "fn f() { edit::delete_under(&p, 0.0); }",
        ),
        ("raw edit query", "fn f() { edit::transition_at(&p, 0.0); }"),
        (
            "raw edit import",
            "use nle_core::edit::{add_transition, EditError};",
        ),
    ];
    for (label, source) in cases {
        let violations = scan_sources(&[("cmd/fake.rs".to_string(), source.to_string())]);
        assert!(
            !violations.is_empty(),
            "{label} must be caught by the boundary guard"
        );
    }

    // Comments, strings, allowed error types and whole-project clamps are not
    // boundary bypasses; the session frontend itself is allowed.
    for (label, source) in [
        ("comment", "// edit::transition_at and Document::apply\n"),
        ("string", "const X: &str = \"edit::delete_under\";"),
        ("error type", "fn f(e: &edit::EditError) {}"),
        ("clamp", "fn f(p: &mut Project) { edit::clamp_project(p); }"),
    ] {
        let violations = scan_sources(&[("cmd/fake.rs".to_string(), source.to_string())]);
        assert!(violations.is_empty(), "{label}: {violations:?}");
    }
    let allowed = scan_sources(&[(
        "session/edit.rs".to_string(),
        "fn f() { edit::delete_under(&p, 0.0); }".to_string(),
    )]);
    assert!(allowed.is_empty(), "session frontend: {allowed:?}");
}
