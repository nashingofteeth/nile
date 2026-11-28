//! Flag helpers and the command-line path tokenizer shared by the `:`
//! command families.

use nle_core::action;

use super::super::super::secs;

/// Split a `:import` argument string into paths. Quoted paths keep their
/// spaces; a backslash escapes the next character, so `a\ b.mp4` works too.
pub(crate) fn split_paths(input: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in input.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                } else if q == '"' && ch == '\\' {
                    escaped = true;
                } else {
                    cur.push(ch);
                }
            }
            None => match ch {
                '\'' | '"' => quote = Some(ch),
                '\\' => escaped = true,
                c if c.is_whitespace() => {
                    if !cur.is_empty() {
                        out.push(std::mem::take(&mut cur));
                    }
                }
                c => cur.push(c),
            },
        }
    }
    if escaped {
        return Err("trailing backslash".to_string());
    }
    if let Some(q) = quote {
        return Err(format!("unterminated {q} quote"));
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    Ok(out)
}

/// A repeatable option value, parsed: `--at T`-style flags the io
/// commands accept. `None` = absent.
pub(crate) fn flag_time(f: &mut action::Flags, name: &str) -> Result<Option<f64>, String> {
    match f.take(name) {
        Some(v) => nle_core::parse_signed_time(&v)
            .map(|t| Some(secs(&t)))
            .map_err(|e| format!("invalid --{name} {v:?} ({e})")),
        None => Ok(None),
    }
}

pub(crate) fn flag_usize(f: &mut action::Flags, name: &str) -> Result<Option<usize>, String> {
    match f.take(name) {
        Some(v) => v
            .parse()
            .map(Some)
            .map_err(|_| format!("--{name} expects a number, got {v:?}")),
        None => Ok(None),
    }
}
