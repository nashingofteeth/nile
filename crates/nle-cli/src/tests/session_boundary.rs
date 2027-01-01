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

/// Core-root edit re-exports (`nle_core::delete_under`, `nle_core::run_action`,
/// …) that must not be imported or called unqualified in the CLI.
const FORBIDDEN_ROOT_ITEMS: &[&str] = &[
    "add_transition",
    "clamp_project",
    "clamp_project_all",
    "clamp_to_media",
    "delete_ripple",
    "delete_under",
    "paste",
    "paste_ripple",
    "run_action",
    "split",
    "trim_in",
    "trim_in_ripple",
    "trim_out",
    "trim_out_ripple",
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

/// Whitespace-free view of stripped code so `document . apply(` and
/// `action :: run_action` match the same needles as the canonical spelling.
fn squash(code: &str) -> String {
    code.chars().filter(|c| !c.is_ascii_whitespace()).collect()
}

fn source_tokens(code: &str) -> Vec<String> {
    let bytes = code.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
        } else if is_ident(b) {
            let start = i;
            while i < bytes.len() && is_ident(bytes[i]) {
                i += 1;
            }
            out.push(code[start..i].to_string());
        } else if b == b':' && bytes.get(i + 1) == Some(&b':') {
            out.push("::".to_string());
            i += 2;
        } else {
            let ch = code[i..].chars().next().expect("char boundary");
            out.push(ch.to_string());
            i += ch.len_utf8();
        }
    }
    out
}

/// The last identifier of one brace-list item before any `as` alias.
fn item_name(item: &[String]) -> Option<String> {
    let mut name = None;
    for token in item {
        if token == "as" {
            break;
        }
        if token == "::" || token == "{" || token == "}" || token == "*" {
            continue;
        }
        if token.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            name = Some(token.clone());
        }
    }
    name
}

/// Names in a `{ ... }` import group starting at `open`; returns `(names, close)`.
fn brace_items(tokens: &[String], open: usize) -> (Vec<String>, usize) {
    let mut names = Vec::new();
    let mut depth = 0usize;
    let mut close = tokens.len().saturating_sub(1);
    let mut start = open + 1;
    let mut j = open;
    while j < tokens.len() {
        match tokens[j].as_str() {
            "{" => depth += 1,
            "}" => {
                depth -= 1;
                if depth == 0 {
                    if tokens[start..j].iter().any(|token| token == "*") {
                        names.push("*".to_string());
                    } else if let Some(name) = item_name(&tokens[start..j]) {
                        names.push(name);
                    }
                    close = j;
                    break;
                }
            }
            "," if depth == 1 => {
                if tokens[start..j].iter().any(|token| token == "*") {
                    names.push("*".to_string());
                } else if let Some(name) = item_name(&tokens[start..j]) {
                    names.push(name);
                }
                start = j + 1;
            }
            _ => {}
        }
        j += 1;
    }
    (names, close)
}

/// Import/call tokens that cross the core edit/action boundary or alias a core
/// type/module to hide such a call. Works on a token stream so whitespace,
/// newlines, `::` spacing and brace-group/self aliases cannot bypass it.
fn scan_token_boundary(code: &str, rel: &str, allowed_edit: &[&str]) -> Vec<String> {
    let tokens = source_tokens(code);
    let mut violations = Vec::new();
    let check_edit = |name: &str, violations: &mut Vec<String>| {
        if !ALLOWED_EDIT_ITEMS
            .iter()
            .any(|(allowed, _)| *allowed == name)
            && !allowed_edit.contains(&name)
        {
            violations.push(format!("{rel}: direct edit::{name}"));
        }
    };
    let mut i = 0;
    while i < tokens.len() {
        let tok = tokens[i].as_str();
        let next = tokens.get(i + 1).map(String::as_str);
        if tok == "nle_core" && next == Some("::") {
            match tokens.get(i + 2).map(String::as_str) {
                Some("*") => violations.push(format!("{rel}: nle_core root glob import")),
                Some("{") => {
                    let (names, _) = brace_items(&tokens, i + 2);
                    if names
                        .iter()
                        .any(|name| name == "*" || FORBIDDEN_ROOT_ITEMS.contains(&name.as_str()))
                    {
                        violations.push(format!("{rel}: nle_core root edit import"));
                    }
                }
                Some(name) if FORBIDDEN_ROOT_ITEMS.contains(&name) => {
                    violations.push(format!("{rel}: nle_core root {name}"));
                }
                _ => {}
            }
        }
        if tok == "edit" && next == Some("::") {
            match tokens.get(i + 2).map(String::as_str) {
                Some("*") => {
                    violations.push(format!("{rel}: direct edit::*"));
                    i += 3;
                    continue;
                }
                Some("{") => {
                    let (names, close) = brace_items(&tokens, i + 2);
                    for name in names {
                        if name == "*" {
                            violations.push(format!("{rel}: direct edit::*"));
                        } else if name != "self" {
                            check_edit(&name, &mut violations);
                        }
                    }
                    i = close.saturating_add(1);
                    continue;
                }
                Some(name) if name != "self" => check_edit(name, &mut violations),
                _ => {}
            }
            i += 3;
            continue;
        }
        if tok == "edit"
            && next == Some(".")
            && i.checked_sub(1)
                .and_then(|prev| tokens.get(prev))
                .map(String::as_str)
                != Some(".")
            && let Some(name) = tokens.get(i + 2)
        {
            check_edit(name, &mut violations);
            i += 3;
            continue;
        }
        if tok == "action" && next == Some("::") {
            match tokens.get(i + 2).map(String::as_str) {
                Some("*") => {
                    violations.push(format!("{rel}: direct action::run_action"));
                    i += 3;
                    continue;
                }
                Some("{") => {
                    let (names, close) = brace_items(&tokens, i + 2);
                    if names.iter().any(|name| name == "run_action" || name == "*") {
                        violations.push(format!("{rel}: direct action::run_action"));
                    }
                    i = close.saturating_add(1);
                    continue;
                }
                Some("run_action") => {
                    violations.push(format!("{rel}: direct action::run_action"));
                }
                _ => {}
            }
            i += 3;
            continue;
        }
        if tok == "action"
            && next == Some(".")
            && tokens.get(i + 2).map(String::as_str) == Some("run_action")
        {
            violations.push(format!("{rel}: direct action::run_action"));
            i += 3;
            continue;
        }
        i += 1;
    }
    // `use` statements: any alias of the core crate/modules/types that could
    // hide one of the calls above.
    let forbidden_aliases = ["edit", "action", "Document", "EditOp", "nle_core"];
    let mut at = 0;
    while at < tokens.len() {
        if tokens[at] == "extern"
            && tokens.get(at + 1).map(String::as_str) == Some("crate")
            && tokens.get(at + 2).map(String::as_str) == Some("nle_core")
        {
            violations.push(format!("{rel}: aliased core import (nle_core)"));
        }
        if tokens[at] == "use" {
            let mut end = at + 1;
            while end < tokens.len() && tokens[end] != ";" {
                end += 1;
            }
            let stmt = &tokens[at..end];
            if stmt.iter().any(|token| token == "nle_core") {
                for (pos, token) in stmt.iter().enumerate() {
                    if token != "as" {
                        continue;
                    }
                    let prev = pos.checked_sub(1).and_then(|p| stmt.get(p));
                    let target = if prev.map(String::as_str) == Some("self") {
                        let mut found = None;
                        let mut k = pos;
                        while k > 0 {
                            if stmt[k - 1] == "::" {
                                found = k.checked_sub(2).and_then(|p| stmt.get(p));
                                break;
                            }
                            k -= 1;
                        }
                        found
                    } else {
                        prev
                    };
                    if let Some(target) = target
                        && forbidden_aliases.contains(&target.as_str())
                    {
                        violations.push(format!("{rel}: aliased core import ({target})"));
                    }
                }
            }
            at = end.saturating_add(1);
        } else {
            at += 1;
        }
    }
    violations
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
        for violation in scan_token_boundary(&code, rel, allowed_edit) {
            if violation.contains("action::run_action")
                && allowed_forbidden.contains(&"action::run_action")
            {
                continue;
            }
            violations.push(violation);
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
        (
            "allowed aliased edit item",
            "use nle_core::edit::{EditError as E}; fn f(e: E) {}",
        ),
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
        (
            "spaced brace group edit alias",
            "use nle_core :: { edit as e }; fn f() { e.delete_under(&p, 0.0); }",
        ),
        (
            "multiline brace group edit alias",
            "use\nnle_core::{edit as e}; fn f() { e.delete_under(&p, 0.0); }",
        ),
        (
            "action self alias",
            "use nle_core::action::{self as a}; fn f() { a::run_action(&mut p, &mut h, &mut None, a, 0.0); }",
        ),
        (
            "action self alias dot call",
            "use nle_core::action::{self as a}; fn f() { a.run_action(&mut p, &mut h, &mut None, a, 0.0); }",
        ),
        (
            "nle_core crate alias",
            "use nle_core as nc; fn f() { nc::action::run_action(&mut p, &mut h, &mut None, a, 0.0); }",
        ),
        (
            "braced wildcard edit import",
            "use nle_core::edit::{*}; fn f() { delete_under(&p, 0.0); }",
        ),
        (
            "braced wildcard action import",
            "use nle_core::action::{*}; fn f() { run_action(&mut p, &mut h, &mut None, a, 0.0); }",
        ),
        (
            "edit function item reference",
            "use nle_core::edit; fn f() { let g = edit.delete_under; }",
        ),
        (
            "parenthesized edit module call",
            "use nle_core::edit; fn f() { (edit.delete_under)(&p, 0.0); }",
        ),
        (
            "extern crate alias chain",
            "extern crate nle_core as nc; use nc::edit as e; fn f() { e.delete_under(&p, 0.0); }",
        ),
        (
            "core root glob import",
            "use nle_core::*; fn f() { delete_under(&p, 0.0); }",
        ),
        (
            "core brace root glob",
            "use nle_core::{*}; fn f() { delete_under(&p, 0.0); }",
        ),
        (
            "core root edit item import",
            "use nle_core::delete_under; fn f() { delete_under(&p, 0.0); }",
        ),
        (
            "core root edit brace import",
            "use nle_core::{delete_under, add_transition}; fn f() { delete_under(&p, 0.0); }",
        ),
        (
            "core root run_action import",
            "use nle_core::run_action; fn f() { run_action(&mut p, &mut h, &mut None, a, 0.0); }",
        ),
    ] {
        let violations = scan_sources(&[("cmd/fake.rs".to_string(), source.to_string())]);
        assert!(
            !violations.is_empty(),
            "{label} must be caught by the boundary guard: {violations:?}"
        );
    }
}
