//! The CLI/TUI/serve edit-and-save boundary stays on `crate::session`.

use std::path::Path;

/// Production files with item-scoped exemptions from the boundary scan. Every
/// allowed file is still scanned for raw applies, `EditOp::`, `action::run_action`
/// and non-allowlisted `edit::` items; only the listed needles/items are
/// permitted (whole-project rebuilds, scratch dumps and the session frontend).
type Allowed = (
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
    &'static [&'static str],
);

const ALLOWED: &[Allowed] = &[
    (
        "cmd/project/init.rs",
        "whole-project rebuild",
        &["Document::rebuild(", "doc.save("],
        &[],
        &[],
    ),
    (
        "cmd/import/mod.rs",
        "import rebuild via session write guards",
        &["Document::with_histories("],
        &[],
        &[],
    ),
    (
        "cmd/project/add.rs",
        "legacy add via session write guards",
        &["Document::with_histories("],
        &[],
        &[],
    ),
    (
        "cmd/project/sequence.rs",
        "sequence settings via session write guards",
        &["Document::new(", "Document::with_histories(", "doc.save("],
        &[],
        &[],
    ),
    (
        "cmd/project/show.rs",
        "project settings via session write guards",
        &["Document::new("],
        &[],
        &[],
    ),
    (
        "tui/run.rs",
        "scratch dump copy",
        &["copy_project.save("],
        &[],
        &[],
    ),
    (
        "tui/persist.rs",
        "reload into Session::from_histories",
        &[],
        &[],
        &[],
    ),
    (
        "cmd/project/migrate.rs",
        "whole-project migration with backup/rollback",
        &[".save(project_path"],
        &[],
        &[],
    ),
    (
        "serve/mod.rs",
        "serve action handler owns the direct-session apply path",
        &[],
        &[],
        &["self"],
    ),
    (
        "session/edit.rs",
        "session action/batch/preflight and transition query frontend",
        &[
            ".edit(",
            ".edit_actions(",
            "action::run_action",
            "Document::with_histories(",
        ],
        &["transition_at_on"],
        &["document", "op", "client"],
    ),
    (
        "session/mod.rs",
        "session load/save and history lifecycle frontend",
        &["doc.save(", "Document::with_histories("],
        &["action_would_apply", "project_after_batch"],
        &[],
    ),
    (
        "session/state.rs",
        "session snapshot save/rollback",
        &["Document::with_histories("],
        &[],
        &[],
    ),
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

/// Receivers of `.apply(` calls; each file must allowlist its own legitimate
/// receivers (the serve handler's `self`, the protocol client and the session's
/// `document`/preflight `op`). `Document::apply` is caught by [`FORBIDDEN`].
fn apply_receivers(code: &str) -> Vec<String> {
    let bytes = code.as_bytes();
    let mut receivers = Vec::new();
    let mut i = 0;
    while let Some(pos) = code[i..].find(".apply(") {
        let at = i + pos;
        let mut j = at;
        let end = j;
        while j > 0 && is_ident(bytes[j - 1]) {
            j -= 1;
        }
        receivers.push(code[j..end].to_string());
        i = at + ".apply(".len();
    }
    receivers
}

/// Every item named after `edit::`, including brace imports and wildcards.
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
        } else if bytes.get(j) == Some(&b'*') {
            items.push("*".to_string());
            i = j + 1;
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

/// Whitespace-free view of stripped code so `document . apply(` and
/// `action :: run_action` match the same needles as the canonical spelling.
fn squash(code: &str) -> String {
    code.chars().filter(|c| !c.is_ascii_whitespace()).collect()
}

/// Module-qualified calls after `use nle_core::edit;`: `edit.delete_under`.
fn referenced_edit_module_items(code: &str) -> Vec<String> {
    let bytes = code.as_bytes();
    let mut items = Vec::new();
    let mut i = 0;
    while let Some(pos) = code[i..].find("edit.") {
        let at = i + pos;
        if at > 0 && is_ident(bytes[at - 1]) {
            i = at + "edit.".len();
            continue;
        }
        let mut j = at + "edit.".len();
        let start = j;
        while j < bytes.len() && is_ident(bytes[j]) {
            j += 1;
        }
        if j > start {
            items.push(code[start..j].to_string());
        }
        i = j.max(at + "edit.".len());
    }
    items
}

/// Any direct import or call of `action::run_action`, including brace imports
/// and wildcards; returns a label when found.
fn direct_run_action(code: &str) -> bool {
    let bytes = code.as_bytes();
    let mut i = 0;
    while let Some(pos) = code[i..].find("action::") {
        let at = i + pos;
        if at > 0 && is_ident(bytes[at - 1]) {
            i = at + "action::".len();
            continue;
        }
        let mut j = at + "action::".len();
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if bytes.get(j) == Some(&b'{') {
            let end = code[j..].find('}').map(|off| j + off).unwrap_or(code.len());
            for item in code[j + 1..end].split(',') {
                let name = item.split_whitespace().next().unwrap_or("");
                if name == "run_action" || name.starts_with("run_action") {
                    return true;
                }
            }
            i = end.saturating_add(1);
        } else if bytes.get(j) == Some(&b'*') {
            return true;
        } else {
            let start = j;
            while j < bytes.len() && is_ident(bytes[j]) {
                j += 1;
            }
            if &code[start..j] == "run_action" {
                return true;
            }
            i = j.max(at + "action::".len());
        }
    }
    false
}

/// Aliased imports of the core edit/action modules or `Document`/`EditOp`
/// bind a new name that hides the boundary call from literal scans.
fn aliased_core_imports(code: &str) -> Vec<String> {
    let mut aliases = Vec::new();
    for (token, label) in [
        ("edit", "edit"),
        ("action", "action"),
        ("Document", "Document"),
        ("EditOp", "EditOp"),
    ] {
        let direct = format!("use nle_core::{token} as");
        if code.contains(&direct) {
            aliases.push(label.to_string());
        }
    }
    let mut rest = code;
    while let Some(at) = rest.find("use nle_core::{") {
        let start = at + "use nle_core::{".len();
        let end = rest[start..]
            .find('}')
            .map(|off| start + off)
            .unwrap_or(rest.len());
        for item in rest[start..end].split(',') {
            let mut words = item.split_whitespace();
            let head = words.next().unwrap_or("");
            if words.next() == Some("as") {
                for (token, label) in [
                    ("edit", "edit"),
                    ("action", "action"),
                    ("Document", "Document"),
                    ("EditOp", "EditOp"),
                ] {
                    if head == token {
                        aliases.push(label.to_string());
                    }
                }
            }
        }
        rest = &rest[end..];
    }
    aliases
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
        let allowed = ALLOWED.iter().find(|(path, ..)| path == rel);
        if let Some((_, reason, ..)) = allowed {
            assert!(!reason.is_empty(), "allowed entry {rel} needs a rationale");
        }
        let (allowed_forbidden, allowed_edit, allowed_apply): (&[&str], &[&str], &[&str]) =
            allowed.map_or((&[], &[], &[]), |(_, _, f, e, a)| (*f, *e, *a));
        let code = strip_code(raw);
        let compact = squash(&code);
        for (needle, why) in FORBIDDEN {
            if compact.contains(needle) && !allowed_forbidden.contains(needle) {
                violations.push(format!("{rel}: {why} ({needle})"));
            }
        }
        for receiver in apply_receivers(&compact) {
            if !allowed_apply.contains(&receiver.as_str()) {
                violations.push(format!("{rel}: raw .apply on `{receiver}`"));
            }
        }
        for item in referenced_edit_items(&compact)
            .into_iter()
            .chain(referenced_edit_module_items(&compact))
        {
            if !ALLOWED_EDIT_ITEMS.iter().any(|(name, _)| *name == item)
                && !allowed_edit.contains(&item.as_str())
            {
                violations.push(format!("{rel}: direct edit::{item}"));
            }
        }
        if (direct_run_action(&compact) || compact.contains("action.run_action"))
            && !allowed_forbidden.contains(&"action::run_action")
        {
            violations.push(format!("{rel}: direct action::run_action"));
        }
        for alias in aliased_core_imports(&code) {
            violations.push(format!("{rel}: aliased core import ({alias})"));
        }
        for (token, label) in [
            ("edit", "edit"),
            ("action", "action"),
            ("Document", "Document"),
            ("EditOp", "EditOp"),
        ] {
            if compact.contains(&format!("usenle_core::{token}as")) {
                violations.push(format!("{rel}: aliased core import ({label})"));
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
    assert!(
        !allowed.is_empty(),
        "session frontend must still refuse raw edit::delete_under: {allowed:?}"
    );
    for (rel, source) in [
        (
            "cmd/project/add.rs",
            "fn f() { nle_core::action::run_action(&mut p, &mut h, &mut None, a, 0.0); }",
        ),
        ("session/edit.rs", "fn f() { edit::delete_under(&p, 0.0); }"),
    ] {
        let violations = scan_sources(&[(rel.to_string(), source.to_string())]);
        assert!(
            !violations.is_empty(),
            "allowed file {rel} must still be scanned: {violations:?}"
        );
    }
    for (label, source) in [
        ("wildcard edit import", "use nle_core::edit::*;"),
        (
            "brace action import",
            "use nle_core::action::{run_action, Action};",
        ),
        (
            "module edit import + method",
            "use nle_core::edit; fn f() { edit.delete_under(&p, 0.0); }",
        ),
        ("spaced raw apply", "fn f() { document . apply(batch, 0); }"),
        (
            "spaced run_action",
            "fn f() { nle_core::action :: run_action(&mut p, &mut h, &mut None, a, 0.0); }",
        ),
        (
            "self.apply outside serve",
            "fn f() { self.apply(base, actions, from); }",
        ),
        (
            "spaced alias import",
            "use nle_core::edit  as  e; fn f() { e.delete_under(&p, 0.0); }",
        ),
        ("spaced wildcard edit import", "use nle_core::edit :: *;"),
        (
            "spaced brace edit import",
            "use nle_core::edit :: { delete_under };",
        ),
        (
            "spaced module edit call",
            "use nle_core::edit; fn f() { edit :: delete_under(&p, 0.0); }",
        ),
        (
            "spaced brace action import",
            "use nle_core::action :: { run_action, Action };",
        ),
        (
            "spaced wildcard action import",
            "use nle_core::action :: *;",
        ),
        (
            "module action run_action",
            "use nle_core::action; fn f() { action.run_action(&mut p, &mut h, &mut None, a, 0.0); }",
        ),
        (
            "brace group edit alias",
            "use nle_core::{edit as e}; fn f() { e.delete_under(&p, 0.0); }",
        ),
        (
            "brace group action alias",
            "use nle_core::{action as a}; fn f() { a::run_action(&mut p, &mut h, &mut None, a, 0.0); }",
        ),
        (
            "aliased Document apply",
            "use nle_core::Document as D; fn f() { D::apply(batch, 0); }",
        ),
        (
            "aliased EditOp",
            "use nle_core::EditOp as E; fn f() { E::Replace; }",
        ),
    ] {
        let violations = scan_sources(&[("cmd/fake.rs".to_string(), source.to_string())]);
        assert!(
            !violations.is_empty(),
            "{label} must be caught by the boundary guard: {violations:?}"
        );
    }
}
