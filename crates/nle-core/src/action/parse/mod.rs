//! The `:cmd` grammar: flags, defaults and the action parser shared by the
//! TUI's `:` line and the CLI. The CLI still uses clap for help/usage and
//! process commands, then routes every catalog verb here with its argv, so
//! both front-ends run one validation path.

use super::{Action, Edge};
use crate::project::SegmentId;

pub use annotation::{AnnotationAddArgs, ExpectArgs, annotation_add, expect_from_args};
pub use effect::{EFFECT_USAGE, EffectArgs, effect_from_args, parse_ease};
pub use media::TRACK_USAGE;
pub use transition::parse_dip_color;

mod adjustment;
mod annotation;
mod effect;
mod gap;
mod linked;
mod media;
mod replace;
mod sequence;
mod text;
mod transition;
mod trim;
mod values;

pub use values::{SpeedPercent, normalize_time_ranges, parse_speed_percent, parse_time_ranges};
use values::{
    default_segment_id, opt_segment_id, opt_usize, parse_pos, parse_target, parse_track, zero_based,
};

/// Defaults for the `:cmd` parser — the TUI supplies the playhead, the
/// active track, and the clip under the playhead so commands can omit
/// `--at`/`--track`/`--clip`. The CLI keeps every flag explicit.
#[derive(Debug, Clone, Copy, Default)]
pub struct ParseDefaults {
    /// Timeline position when `--at` is omitted, in seconds.
    pub at: Option<f64>,
    /// Track index when `--track` is omitted (the TUI's active track).
    pub track: usize,
    /// Clip id when `--clip` is omitted (the clip under the playhead).
    pub clip: Option<u32>,
}

/// Why a `:cmd` line didn't parse. [`Unknown`](ParseError::Unknown) verbs
/// are not edit actions at all (a front-end may know them as its own);
/// [`Invalid`](ParseError::Invalid) means the verb is right and the
/// arguments are not.
#[derive(Debug, Clone, PartialEq)]
pub enum ParseError {
    /// The verb is not an edit action; front-ends may handle it themselves.
    Unknown(String),
    /// The verb is known but its arguments are not.
    Invalid(String),
}

/// Strict valueless booleans (bare `--flag`, exactly as clap declares them);
/// the optional pair is below. Every strict `bool` in the CLI's clap
/// definitions belongs here, including flags only a process command reads:
/// `split_args` is shared, so a missing name would treat `--flag=false` as a
/// value and silently mean `true` (`cache prune --dry-run=false`).
pub const BOOL_FLAGS: &[&str] = &[
    "append",
    "bake-effects",
    "black",
    "cache",
    "copy",
    "diarize",
    "linked",
    "dry-run",
    "dump",
    "force",
    "inherit",
    "invert",
    "json",
    "lift",
    "list",
    "maps",
    "monitor-pane",
    "no-audio",
    "no-stream",
    "no-gaps",
    "no-hold-size",
    "no-lock",
    "range",
    "refresh",
    "ripple",
    "stdio",
    "strict",
    "timeline",
    "timestamps",
    "unset",
    "video-only",
];

/// Options whose value is optional: bare, `=VALUE`, or a following non-flag
/// word. A bare flag parses with no value; the caller decides what that means
/// (`normalize` true, `marker` no title). The CLI spells both `[--flag [V]]`.
pub const OPTIONAL_BOOL_FLAGS: &[&str] = &["normalize", "marker"];

/// Short flags the CLI uses, spelled `-o` in the `:cmd` line too
/// (`:export -o out.mp4`). Only the ones that exist on the CLI.
pub const SHORT_FLAGS: &[(&str, &str)] = &[("o", "out")];

/// Split a command line into its verb and arguments.
///
/// Whitespace separates arguments; a quoted section (`"…"` or `'…'`) keeps
/// its spaces and drops the quotes, and a backslash escapes the next
/// character. The `:cmd` grammar is the CLI grammar, but there the shell has
/// already done this split — in the TUI it is this tokenizer's job, so a
/// Tab-completed path with spaces round-trips to `:import`/`:add`.
pub fn split_args(input: &str) -> Result<(String, Flags), ParseError> {
    let mut tokens = tokenize(input)?;
    if tokens.is_empty() {
        return Err(ParseError::Invalid("empty command".into()));
    }
    let verb = tokens.remove(0).to_lowercase();
    collect(verb, tokens)
}

/// Build a [`Flags`] bag from already-split tokens (no shell quoting), for a
/// front-end whose argv the shell already tokenized. `--` switches the rest
/// to positionals, matching the CLI.
fn collect(verb: String, raw: Vec<String>) -> Result<(String, Flags), ParseError> {
    let (mut opts, mut pos) = (Vec::new(), Vec::new());
    let mut i = 0;
    let mut positional_only = false;
    while i < raw.len() {
        let tok = &raw[i];
        i += 1;
        if positional_only {
            pos.push(tok.clone());
            continue;
        }
        if tok == "--" {
            positional_only = true;
            continue;
        }
        let Some(name) = tok.strip_prefix("--") else {
            // `-o out.mp4`: a short flag with a known long form. Anything
            // else single-dashed is a positional (`--to -1` values never
            // reach here — they are consumed by their flag).
            if let Some(stripped) = tok.strip_prefix('-')
                && !stripped.is_empty()
                && !stripped.starts_with('-')
                && !stripped.chars().next().is_some_and(|c| c.is_ascii_digit())
            {
                let name = SHORT_FLAGS
                    .iter()
                    .find(|(s, _)| *s == stripped)
                    .map(|(_, long)| (*long).to_string())
                    .ok_or_else(|| ParseError::Invalid(format!("unknown option {tok:?}")))?;
                let v = raw
                    .get(i)
                    .ok_or_else(|| ParseError::Invalid(format!("{tok} needs a value")))?;
                i += 1;
                opts.push((name, Some(v.clone())));
                continue;
            }
            pos.push(tok.clone());
            continue;
        };
        let (name, inline) = match name.split_once('=') {
            Some((n, v)) => (n.to_string(), Some(v.to_string())),
            None => (name.to_string(), None),
        };
        if name.is_empty() {
            return Err(ParseError::Invalid(format!("bad option {tok:?}")));
        }
        let value = if BOOL_FLAGS.contains(&name.as_str()) {
            // A strict bool is bare (`--ripple`), exactly as clap spells it.
            // Dropping an inline value would turn `--range=false` into
            // `--range`, so the two front-ends would disagree.
            if let Some(v) = inline {
                return Err(ParseError::Invalid(format!(
                    "--{name} takes no value (got {v:?}) — write --{name} or drop it"
                )));
            }
            None
        } else if OPTIONAL_BOOL_FLAGS.contains(&name.as_str()) {
            match inline {
                Some(v) => Some(v),
                // `--normalize false` consumes the explicit value (and a
                // bad value is reported by the command, not left as a stray
                // positional); a following flag means bare `true`.
                None => match raw.get(i) {
                    Some(v) if !v.starts_with('-') => {
                        let v = v.clone();
                        i += 1;
                        Some(v)
                    }
                    _ => None,
                },
            }
        } else {
            Some(match inline {
                Some(v) => v,
                None => {
                    let v = raw
                        .get(i)
                        .ok_or_else(|| ParseError::Invalid(format!("--{name} needs a value")))?;
                    i += 1;
                    v.clone()
                }
            })
        };
        opts.push((name, value));
    }
    Ok((verb, Flags { opts, pos }))
}

/// Parse a verb plus already-split tokens. The CLI routes catalog verbs here
/// with its own argv, so both front-ends run one grammar.
pub fn parse_tokens(
    verb: &str,
    tokens: Vec<String>,
    d: &ParseDefaults,
) -> Result<Action, ParseError> {
    let (verb, mut f) = collect(verb.to_lowercase(), tokens)?;
    parse_verb(&verb, &mut f, d)
}

/// Split a command line on unquoted whitespace. Quotes are removed and
/// backslashes escape the next character (inside double quotes too, matching
/// `split_paths`); an unterminated quote or a trailing backslash is an error.
fn tokenize(input: &str) -> Result<Vec<String>, ParseError> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut started = false;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in input.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            started = true;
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
                '\'' | '"' => {
                    quote = Some(ch);
                    started = true;
                }
                '\\' => {
                    escaped = true;
                    started = true;
                }
                c if c.is_whitespace() => {
                    if started {
                        out.push(std::mem::take(&mut cur));
                        started = false;
                    }
                }
                c => {
                    cur.push(c);
                    started = true;
                }
            },
        }
    }
    if escaped {
        return Err(ParseError::Invalid("trailing backslash".into()));
    }
    if let Some(q) = quote {
        return Err(ParseError::Invalid(format!("unterminated {q} quote")));
    }
    if started {
        out.push(cur);
    }
    Ok(out)
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ParseError::Unknown(v) => write!(f, "unknown command: {v}"),
            ParseError::Invalid(m) => f.write_str(m),
        }
    }
}

/// One command line: its verb, `--flag` options, and bare positional
/// words (`:speed 50`, `:track mute 2`). The grammar mirrors the CLI
/// flags — an agent that knows `nile delete --at 3 --ripple` knows
/// `:delete --at 3 --ripple`. Public so the front-ends' own (non-edit)
/// commands tokenize the same way.
pub struct Flags {
    opts: Vec<(String, Option<String>)>,
    pos: Vec<String>,
}

impl Flags {
    /// Remove `--name` and return its value, or `None` when absent (a bare
    /// flag also yields `None`).
    pub fn take(&mut self, name: &str) -> Option<String> {
        let i = self.opts.iter().position(|(n, _)| n == name)?;
        self.opts.remove(i).1
    }

    /// Remove `--name`, preserving whether it carried a value: `Some(None)` is
    /// a bare flag, `None` means it was absent. Needed for `[--flag [VALUE]]`
    /// options where presence and value are separate decisions.
    pub fn take_opt(&mut self, name: &str) -> Option<Option<String>> {
        let i = self.opts.iter().position(|(n, _)| n == name)?;
        Some(self.opts.remove(i).1)
    }

    /// Whether `--name` was supplied, without removing it. Used when a
    /// conflict must be named before the value is parsed.
    pub fn has(&self, name: &str) -> bool {
        self.opts.iter().any(|(n, _)| n == name)
    }

    /// Every occurrence of a repeatable flag (`--map A=B --map C=D`).
    pub fn take_all(&mut self, name: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.opts.len() {
            if self.opts[i].0 == name {
                if let Some(v) = self.opts.remove(i).1 {
                    out.push(v);
                }
            } else {
                i += 1;
            }
        }
        out
    }

    /// Remove `--name` and report whether it was present (a valueless flag).
    pub fn take_bool(&mut self, name: &str) -> bool {
        match self.opts.iter().position(|(n, _)| n == name) {
            Some(i) => {
                self.opts.remove(i);
                true
            }
            None => false,
        }
    }

    /// Remove and return the first bare positional word.
    pub fn positional(&mut self) -> Option<String> {
        (!self.pos.is_empty()).then(|| self.pos.remove(0))
    }

    /// Take every bare positional word, in order (`:marker Intro chapter`).
    pub fn positionals(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pos)
    }

    /// Error on anything unread — a typo'd flag must not vanish silently.
    pub fn finish(&self, usage: &str) -> Result<(), ParseError> {
        if let Some((n, _)) = self.opts.first() {
            return Err(ParseError::Invalid(format!(
                "unknown option --{n} — {usage}"
            )));
        }
        if let Some(w) = self.pos.first() {
            return Err(ParseError::Invalid(format!(
                "unexpected argument {w:?} — {usage}"
            )));
        }
        Ok(())
    }
}

/// Parse one `:cmd` line into an [`Action`].
pub fn parse(input: &str, d: &ParseDefaults) -> Result<Action, ParseError> {
    let (verb, mut f) = split_args(input)?;
    parse_verb(&verb, &mut f, d)
}

fn parse_verb(verb: &str, f: &mut Flags, d: &ParseDefaults) -> Result<Action, ParseError> {
    match verb {
        "trim-in" => trim::trim_in(f, d),
        "trim-out" => trim::trim_out(f, d),
        "split" => trim::split(f, d),
        "split-all" => trim::split_all(f, d),
        "gap" => gap::parse(f, d),
        "transition" => transition::parse(f, d),
        "effect" => effect::parse(f, d),
        "annotation" => annotation::parse(f, d),
        "text" => text::parse(f, d),
        "adjustment" => adjustment::parse(f, d),
        "add-linked" | "add_linked" => linked::add_linked(f, d),
        "link" => linked::link(f),
        "unlink" => linked::unlink(f, d),
        "delete" | "del" => sequence::delete(f, d),
        "yank" => sequence::yank(f, d),
        "paste" => sequence::paste(f, d),
        "replace-range" | "replace_range" => replace::replace_range(f, d),
        "speed" => {
            // `:speed 50` (the `r` prompt's spelling) or `:speed --rate 50 --clip 3`.
            // The value is a percentage: 100 = normal, 50 = half, 200 = double.
            let rate = f.positional().or_else(|| f.take("rate")).ok_or_else(|| {
                ParseError::Invalid("usage: :speed PERCENT [--clip N]".to_string())
            })?;
            let rate = SpeedPercent::parse(&rate)?.rate();
            let clip = match opt_segment_id(f, "clip")? {
                Some(id) => Some(id),
                None => default_segment_id(d.clip)?,
            }
            .map(SegmentId::get)
            .ok_or_else(|| {
                ParseError::Invalid(
                    ":speed addresses a clip — pass --clip N (or run it with the playhead on one)"
                        .to_string(),
                )
            })?;
            let track = parse_track(f, d)?;
            f.finish(":speed PERCENT [--clip N] [--track N]")?;
            Ok(Action::SetSpeed { track, clip, rate })
        }
        "extend" => {
            let target = parse_target(f, d, "which edge to move")?;
            let edge = match f.take("edge").as_deref() {
                Some("in") | Some("head") => Edge::In,
                Some("out") | Some("tail") => Edge::Out,
                Some(other) => {
                    return Err(ParseError::Invalid(format!(
                        "--edge expects in|out, got {other:?}"
                    )));
                }
                None => {
                    return Err(ParseError::Invalid(
                        "usage: :extend (--clip N | --at T | --seg N) --edge in|out --to T"
                            .to_string(),
                    ));
                }
            };
            let to = match f.take("to") {
                Some(v) => parse_pos(&v)?,
                None => return Err(ParseError::Invalid("extend needs --to T".to_string())),
            };
            let (t, r) = (parse_track(f, d)?, f.take_bool("ripple"));
            f.finish(":extend … --edge in|out --to T [--track N] [--ripple]")?;
            Ok(Action::Extend {
                track: t,
                target,
                edge,
                to,
                ripple: r,
            })
        }
        "purge" | "clean" | "purge-stumps" => {
            let track = match opt_usize(f, "track")? {
                Some(n) => Some(zero_based(n, "--track")?),
                None => None,
            };
            f.finish(":purge [--track N]")?;
            Ok(Action::PurgeStumps { track })
        }
        "undo" => {
            f.finish(":undo")?;
            Ok(Action::Undo)
        }
        "redo" => {
            f.finish(":redo")?;
            Ok(Action::Redo)
        }
        "media" => media::parse_media(f, d),
        "track" => media::parse_track(f, d),
        other => Err(ParseError::Unknown(other.to_string())),
    }
}
