//! The `:cmd` grammar: flags, defaults and the action parser. It is the same
//! grammar the CLI uses — `to_action` calls this, not a second parser.

use crate::annotation::{Anchor, AnnotationKind, SourceRef};
use crate::expect::Expectation;
use crate::timeline::{TrackKind, TransitionKind};

use super::{Action, DEFAULT_TRANSITION_FRAMES, Edge, GapLen, TransitionLen};

pub use effect::{EFFECT_USAGE, EffectArgs, effect_from_args};

mod effect;
mod values;

use values::{
    opt_f64, opt_i64, opt_seg_range, opt_time, opt_u32, opt_usize, parse_exact, parse_pos,
    parse_rate, parse_target, parse_track, reject_target_flags, zero_based,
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
    "black",
    "copy",
    "dry-run",
    "dump",
    "force",
    "json",
    "list",
    "maps",
    "no-gaps",
    "no-hold-size",
    "range",
    "ripple",
    "stdio",
    "timeline",
    "unset",
    "video-only",
];

/// Options whose boolean value is optional: bare means `true`, `=false`
/// (or a following `false`) means `false`. `normalize` is the audio-post
/// toggle; the CLI's `[--normalize [BOOL]]` spells the same grammar.
const OPTIONAL_BOOL_FLAGS: &[&str] = &["normalize"];

/// Short flags the CLI uses, spelled `-o` in the `:cmd` line too
/// (`:export -o out.mp4`). Only the ones that exist on the CLI.
const SHORT_FLAGS: &[(&str, &str)] = &[("o", "out")];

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
    let raw = tokens;
    let (mut opts, mut pos) = (Vec::new(), Vec::new());
    let mut i = 0;
    while i < raw.len() {
        let tok = &raw[i];
        i += 1;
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



/// The parameters of an `--expect` call, before the check kind picks which of
/// them apply. Shared by the CLI and the `:cmd` grammar so a new flag cannot
/// drift between the two.
#[derive(Debug, Clone, Default)]
pub struct ExpectArgs {
    /// The check name, either spelling (`crop-stable` or `crop_stable`).
    pub check: String,
    /// Asset whose media the check inspects.
    pub asset: Option<u32>,
    /// Media group whose recording the check inspects.
    pub group: Option<u32>,
    /// Allowed drift of a detected box, in frames.
    pub tolerance_frames: Option<i64>,
    /// Maximum box movement per second, as a percentage.
    pub max_move_pct_per_sec: Option<f64>,
    /// The negative flag (`--no-hold-size`), so an absent flag means "hold".
    pub no_hold_size: bool,
    /// Required margin around a subject box, as a percentage.
    pub margin_pct: Option<f64>,
    /// Minimum fraction of the frame a subject box must cover.
    pub min_coverage: Option<f64>,
    /// Named transcript the words check reads.
    pub transcript: Option<String>,
    /// Expected analysis product hash.
    pub product: Option<String>,
    /// Human label for the expectation.
    pub label: Option<String>,
    /// Tracker id the subject check follows.
    pub subject_id: Option<String>,
    /// Minimum detector confidence for a subject box.
    pub min_confidence: Option<f64>,
    /// Expect the range to be black.
    pub black: bool,
    /// Minimum number of frames the check must cover.
    pub min_frames: Option<i64>,
}

/// The flags set on this call, by their long name — the set a check either
/// owns or refuses.
fn expect_flags_set(a: &ExpectArgs) -> Vec<&'static str> {
    let mut set = Vec::new();
    if a.asset.is_some() {
        set.push("asset");
    }
    if a.group.is_some() {
        set.push("group");
    }
    if a.tolerance_frames.is_some() {
        set.push("tolerance-frames");
    }
    if a.max_move_pct_per_sec.is_some() {
        set.push("max-move");
    }
    if a.no_hold_size {
        set.push("no-hold-size");
    }
    if a.margin_pct.is_some() {
        set.push("margin");
    }
    if a.min_coverage.is_some() {
        set.push("min-coverage");
    }
    if a.transcript.is_some() {
        set.push("transcript");
    }
    if a.product.is_some() {
        set.push("product");
    }
    if a.label.is_some() {
        set.push("label");
    }
    if a.subject_id.is_some() {
        set.push("subject-id");
    }
    if a.min_confidence.is_some() {
        set.push("min-confidence");
    }
    if a.black {
        set.push("black");
    }
    if a.min_frames.is_some() {
        set.push("min-frames");
    }
    set
}

/// Build a typed [`Expectation`] from a check name and its flags.
///
/// The check owns its flags: `--black` is an `absent` argument, `--margin` a
/// `work-in-frame` one, and passing it to another check is refused rather
/// than silently dropped. The *values* are not range-checked here — the model
/// does that in `Expectation::validation_error` — so `--margin 99` lands on
/// the project and is refused there with the same message a hand-edited file
/// gets.
pub fn expect_from_args(a: ExpectArgs) -> Result<Expectation, ParseError> {
    // `:cmd` also accepts the model spelling (`crop_stable`): the check names
    // are wire values there, and normalising is cheaper than a second alias
    // table. The CLI's ValueEnum offers only the dashed spelling; this
    // superset is deliberate (the annotations doc records it).
    let check = a.check.replace('-', "_");
    // The display name is the user's spelling, not the normalised key.
    let display = a.check.clone();
    let owned: &[&str] = match check.as_str() {
        "cam" => &["asset", "group", "tolerance-frames"],
        "crop_stable" => &["max-move", "no-hold-size"],
        "work_in_frame" => &["margin"],
        "subject_in_frame" => &[
            "asset",
            "product",
            "label",
            "subject-id",
            "min-confidence",
            "margin",
            "tolerance-frames",
        ],
        "words_complete" => &["min-coverage", "transcript"],
        "absent" => &["asset", "group", "black", "tolerance-frames"],
        "no_sliver" => &["min-frames", "asset"],
        other => {
            return Err(ParseError::Invalid(format!(
                "unknown expect check {other:?} — use cam, crop-stable, work-in-frame, \
                 subject-in-frame, words-complete, absent or no-sliver"
            )));
        }
    };
    for flag in expect_flags_set(&a) {
        if !owned.contains(&flag) {
            return Err(ParseError::Invalid(format!(
                "--{flag} does not apply to the {display} check"
            )));
        }
    }
    let tolerance = a.tolerance_frames.unwrap_or(0);
    Ok(match check.as_str() {
        "cam" => Expectation::Cam {
            asset: a.asset,
            group: a.group,
            tolerance_frames: tolerance,
        },
        "crop_stable" => Expectation::CropStable {
            max_move_pct_per_sec: a.max_move_pct_per_sec.unwrap_or(25.0),
            hold_size: !a.no_hold_size,
        },
        "work_in_frame" => Expectation::WorkInFrame {
            margin_pct: a.margin_pct.unwrap_or(5.0),
        },
        "subject_in_frame" => Expectation::SubjectInFrame {
            product: a.product.ok_or_else(|| {
                ParseError::Invalid("subject-in-frame needs --product a1-…".to_string())
            })?,
            asset: a.asset.ok_or_else(|| {
                ParseError::Invalid("subject-in-frame needs --asset N".to_string())
            })?,
            label: a.label.ok_or_else(|| {
                ParseError::Invalid("subject-in-frame needs --label NAME".to_string())
            })?,
            subject_id: a.subject_id,
            margin_pct: a.margin_pct.unwrap_or(5.0),
            min_confidence: a.min_confidence.unwrap_or(0.0),
            tolerance_frames: tolerance,
        },
        "words_complete" => Expectation::WordsComplete {
            min_coverage: a.min_coverage.unwrap_or(1.0),
            transcript: a.transcript,
        },
        "absent" => Expectation::Absent {
            asset: a.asset,
            group: a.group,
            black: a.black,
            tolerance_frames: tolerance,
        },
        "no_sliver" => Expectation::NoSliver {
            min_frames: a.min_frames.unwrap_or(2),
            asset: a.asset,
        },
        // `owned` above already refused everything else.
        _ => unreachable!("checked above"),
    })
}

/// Parse one `:cmd` line into an [`Action`].
pub fn parse(input: &str, d: &ParseDefaults) -> Result<Action, ParseError> {
    let (verb, mut f) = split_args(input)?;
    let at = |f: &mut Flags, d: &ParseDefaults| -> Result<f64, ParseError> {
        match opt_time(f, "at")? {
            Some(t) => Ok(t),
            None => d
                .at
                .ok_or_else(|| ParseError::Invalid("no position given — pass --at T".to_string())),
        }
    };
    match verb.as_str() {
        "trim-in" => {
            let (a, t, r) = (
                at(&mut f, d)?,
                parse_track(&mut f, d)?,
                f.take_bool("ripple"),
            );
            f.finish(":trim-in [--at T] [--track N] [--ripple]")?;
            Ok(Action::TrimIn {
                track: t,
                at: a,
                ripple: r,
            })
        }
        "trim-out" => {
            let (a, t, r) = (
                at(&mut f, d)?,
                parse_track(&mut f, d)?,
                f.take_bool("ripple"),
            );
            f.finish(":trim-out [--at T] [--track N] [--ripple]")?;
            Ok(Action::TrimOut {
                track: t,
                at: a,
                ripple: r,
            })
        }
        "split" => {
            let (a, t) = (at(&mut f, d)?, parse_track(&mut f, d)?);
            f.finish(":split [--at T] [--track N]")?;
            Ok(Action::Split { track: t, at: a })
        }
        "gap" => {
            let (a, t) = (at(&mut f, d)?, parse_track(&mut f, d)?);
            let len = match (opt_usize(&mut f, "frames")?, opt_time(&mut f, "dur")?) {
                (Some(_), Some(_)) => {
                    return Err(ParseError::Invalid(
                        "use either --frames N or --dur T".to_string(),
                    ));
                }
                (Some(n), None) => GapLen::Frames(n as i64),
                (None, Some(s)) => GapLen::Seconds(s),
                (None, None) => GapLen::Frames(1),
            };
            match len {
                GapLen::Frames(n) if n < 1 => {
                    return Err(ParseError::Invalid(
                        "a gap needs at least one frame".to_string(),
                    ));
                }
                GapLen::Seconds(s) if s <= 0.0 => {
                    return Err(ParseError::Invalid(
                        "a gap needs a positive length".to_string(),
                    ));
                }
                _ => {}
            }
            f.finish(":gap [--at T] [--frames N | --dur T] [--track N]")?;
            Ok(Action::InsertGap {
                track: t,
                at: a,
                len,
            })
        }
        "transition" => {
            let (a, t) = (at(&mut f, d)?, parse_track(&mut f, d)?);
            let kind = match f.positional().as_deref() {
                None | Some("dissolve") => TransitionKind::Dissolve,
                Some("fade") => TransitionKind::FadeBlack,
                Some(other) => {
                    return Err(ParseError::Invalid(format!(
                        "unknown kind {other:?} — use dissolve or fade"
                    )));
                }
            };
            let len = match (
                opt_usize(&mut f, "frames")?,
                opt_time(&mut f, "dur")?,
                opt_time(&mut f, "percent")?,
            ) {
                (Some(_), Some(_), _) | (Some(_), _, Some(_)) | (_, Some(_), Some(_)) => {
                    return Err(ParseError::Invalid(
                        "use only one of --frames N, --dur T, or --percent P".to_string(),
                    ));
                }
                (Some(n), None, None) => TransitionLen::Frames(n as i64),
                (None, Some(s), None) => TransitionLen::Seconds(s),
                (None, None, Some(p)) => {
                    if !p.is_finite() || p <= 0.0 {
                        return Err(ParseError::Invalid(format!(
                            "transition percent must be positive (got {p})"
                        )));
                    }
                    TransitionLen::Percent(p)
                }
                (None, None, None) => TransitionLen::Frames(DEFAULT_TRANSITION_FRAMES),
            };
            f.finish(
                ":transition [dissolve|fade] [--at T] [--track N] \
                 [--frames N | --dur T | --percent P]",
            )?;
            Ok(Action::Transition {
                track: t,
                at: a,
                kind,
                len,
            })
        }
        "effect" => effect::parse(&mut f, d),
        "annotation" => {
            let sub = f.positional().ok_or_else(|| {
                ParseError::Invalid(
                    "usage: :annotation add TEXT (--asset N | --group N) --time T | \
                     :annotation add --expect CHECK --timeline [--at T] | \
                     :annotation ls | :annotation check --report FILE | \
                     :annotation rm N | :annotation resolve N"
                        .to_string(),
                )
            })?;
            match sub.as_str() {
                "add" => {
                    let expect_check = f.take("expect");
                    let text = f.positional();
                    if expect_check.is_some() && text.is_some() {
                        return Err(ParseError::Invalid(
                            ":annotation add takes TEXT or --expect CHECK, not both".to_string(),
                        ));
                    }
                    let timeline = f.take_bool("timeline");
                    if let Some(check) = expect_check {
                        if !timeline {
                            return Err(ParseError::Invalid(
                                ":annotation add --expect needs --timeline (a render span)"
                                    .to_string(),
                            ));
                        }
                        let args = ExpectArgs {
                            check,
                            asset: opt_u32(&mut f, "asset")?,
                            group: opt_u32(&mut f, "group")?,
                            tolerance_frames: opt_i64(&mut f, "tolerance-frames")?,
                            max_move_pct_per_sec: opt_f64(&mut f, "max-move")?,
                            no_hold_size: f.take_bool("no-hold-size"),
                            margin_pct: opt_f64(&mut f, "margin")?,
                            min_coverage: opt_f64(&mut f, "min-coverage")?,
                            transcript: f.take("transcript"),
                            product: f.take("product"),
                            label: f.take("label"),
                            subject_id: f.take("subject-id"),
                            min_confidence: opt_f64(&mut f, "min-confidence")?,
                            black: f.take_bool("black"),
                            min_frames: opt_i64(&mut f, "min-frames")?,
                        };
                        let expect = expect_from_args(args)?;
                        let at = opt_time(&mut f, "at")?.or(d.at).ok_or_else(|| {
                            ParseError::Invalid(
                                ":annotation add --timeline needs --at T".to_string(),
                            )
                        })?;
                        let to = opt_time(&mut f, "to")?;
                        let track = parse_track(&mut f, d)?;
                        f.finish(ANNOTATION_EXPECT_USAGE)?;
                        return Ok(Action::AnnotationAddAt {
                            track,
                            at,
                            to,
                            kind: AnnotationKind::Expectation { expect },
                        });
                    }
                    let text = text.ok_or_else(|| {
                        ParseError::Invalid(
                            ":annotation add needs TEXT (or --expect CHECK)".to_string(),
                        )
                    })?;
                    if timeline {
                        // `--asset`/`--group` select a check's subject; a note
                        // is anchored to the timeline, so carrying them would
                        // silently ignore the flag.
                        let asset = opt_u32(&mut f, "asset")?;
                        let group = opt_u32(&mut f, "group")?;
                        if asset.is_some() || group.is_some() {
                            return Err(ParseError::Invalid(
                                ":annotation add --timeline cannot carry --asset/--group — \
                                 drop them, or use --expect for a check"
                                    .to_string(),
                            ));
                        }
                        let at = opt_time(&mut f, "at")?.or(d.at).ok_or_else(|| {
                            ParseError::Invalid(
                                ":annotation add --timeline needs --at T".to_string(),
                            )
                        })?;
                        let to = opt_time(&mut f, "to")?;
                        let track = parse_track(&mut f, d)?;
                        f.finish(":annotation add TEXT --timeline [--at T] [--to T] [--track N]")?;
                        return Ok(Action::AnnotationAddAt {
                            track,
                            at,
                            to,
                            kind: AnnotationKind::Note { text },
                        });
                    }
                    let asset = opt_u32(&mut f, "asset")?;
                    let group = opt_u32(&mut f, "group")?;
                    let source = match (asset, group) {
                        (Some(id), None) => SourceRef::Asset { id },
                        (None, Some(id)) => SourceRef::Group { id },
                        _ => {
                            return Err(ParseError::Invalid(
                                ":annotation add needs exactly one of --asset N or --group N"
                                    .to_string(),
                            ));
                        }
                    };
                    let time = f
                        .take("time")
                        .ok_or_else(|| {
                            ParseError::Invalid(
                                ":annotation add needs --time T (source time)".to_string(),
                            )
                        })
                        .and_then(|t| parse_exact(&t))?;
                    f.finish(":annotation add TEXT (--asset N | --group N) --time T")?;
                    Ok(Action::AnnotationAdd {
                        anchor: Anchor::Source { source, time },
                        kind: AnnotationKind::Note { text },
                    })
                }
                "rm" => {
                    let id = f
                        .positional()
                        .ok_or_else(|| ParseError::Invalid(":annotation rm needs ID".to_string()))?
                        .parse::<u32>()
                        .map_err(|_| {
                            ParseError::Invalid(":annotation rm expects a number".to_string())
                        })?;
                    f.finish(":annotation rm ID")?;
                    Ok(Action::AnnotationRemove { id })
                }
                "resolve" => {
                    let id = f
                        .positional()
                        .ok_or_else(|| {
                            ParseError::Invalid(":annotation resolve needs ID".to_string())
                        })?
                        .parse::<u32>()
                        .map_err(|_| {
                            ParseError::Invalid(":annotation resolve expects a number".to_string())
                        })?;
                    f.finish(":annotation resolve ID")?;
                    Ok(Action::AnnotationResolve { id })
                }
                // Reads, handled by the front-end: `ls` lists annotations,
                // `check` evaluates them against a render report. Neither
                // changes the project, so neither is an action.
                "ls" | "check" => Err(ParseError::Unknown("annotation".to_string())),
                other => Err(ParseError::Invalid(format!(
                    "unknown annotation command {other:?} — use add, ls, check, rm or resolve"
                ))),
            }
        }
        "delete" | "del" => {
            let t = parse_track(&mut f, d)?;
            let r = f.take_bool("ripple");
            if let Some((start, end)) = opt_seg_range(&mut f, ":delete")? {
                reject_target_flags(&mut f, ":delete")?;
                if r {
                    return Err(ParseError::Invalid(
                        ":delete range is already a ripple — drop --ripple".to_string(),
                    ));
                }
                f.finish(":delete [--from-seg A --to-seg B | --at T | --clip N | --seg N] [--track N] [--ripple]")?;
                return Ok(Action::DeleteRange {
                    track: t,
                    start,
                    end,
                });
            }
            let target = parse_target(&mut f, d, "what to delete")?;
            f.finish(":delete [--from-seg A --to-seg B | --at T | --clip N | --seg N] [--track N] [--ripple]")?;
            Ok(Action::Delete {
                track: t,
                target,
                ripple: r,
            })
        }
        "yank" => {
            let t = parse_track(&mut f, d)?;
            if let Some((start, end)) = opt_seg_range(&mut f, ":yank")? {
                reject_target_flags(&mut f, ":yank")?;
                f.finish(
                    ":yank [--from-seg A --to-seg B | --at T | --clip N | --seg N] [--track N]",
                )?;
                return Ok(Action::YankRange {
                    track: t,
                    start,
                    end,
                });
            }
            let target = parse_target(&mut f, d, "what to yank")?;
            f.finish(":yank [--from-seg A --to-seg B | --at T | --clip N | --seg N] [--track N]")?;
            Ok(Action::Yank { track: t, target })
        }
        "paste" => {
            let range = f.take_bool("range");
            let ripple = f.take_bool("ripple");
            let (a, t) = (at(&mut f, d)?, parse_track(&mut f, d)?);
            if range && ripple {
                return Err(ParseError::Invalid(
                    ":paste --range is already ripple — drop --ripple".to_string(),
                ));
            }
            f.finish(":paste [--at T] [--track N] [--range | --ripple]")?;
            if range {
                Ok(Action::PasteRange { track: t, at: a })
            } else {
                Ok(Action::Paste {
                    track: t,
                    at: a,
                    ripple,
                    segment: None,
                })
            }
        }
        "speed" => {
            // `:speed 50` (the `R` prompt's spelling) or `:speed --rate 50 --clip 3`.
            // The value is a percentage: 100 = normal, 50 = half, 200 = double.
            let rate = f.positional().or_else(|| f.take("rate")).ok_or_else(|| {
                ParseError::Invalid("usage: :speed PERCENT [--clip N]".to_string())
            })?;
            let rate = parse_rate(&rate)?;
            let clip = opt_u32(&mut f, "clip")?.or(d.clip).ok_or_else(|| {
                ParseError::Invalid(
                    ":speed addresses a clip — pass --clip N (or run it with the playhead on one)"
                        .to_string(),
                )
            })?;
            let track = parse_track(&mut f, d)?;
            f.finish(":speed PERCENT [--clip N] [--track N]")?;
            Ok(Action::SetSpeed { track, clip, rate })
        }
        "extend" => {
            let target = parse_target(&mut f, d, "which edge to move")?;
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
            let (t, r) = (parse_track(&mut f, d)?, f.take_bool("ripple"));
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
            let track = match opt_usize(&mut f, "track")? {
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
        "media" => match f.positional().as_deref() {
            Some("rm") | Some("remove") => {
                let raw = f
                    .positional()
                    .ok_or_else(|| ParseError::Invalid("usage: :media rm ID".to_string()))?;
                let id = raw.parse::<u32>().map_err(|_| {
                    ParseError::Invalid(format!(":media rm expects an asset id, got {raw:?}"))
                })?;
                f.finish(":media rm ID")?;
                Ok(Action::AssetRm { id })
            }
            Some("ls") => Err(ParseError::Unknown("media ls".to_string())),
            _ => Err(ParseError::Invalid(
                "usage: :media ls · :media rm ID".to_string(),
            )),
        },
        "track" => {
            let sub = f
                .positional()
                .ok_or_else(|| ParseError::Invalid(TRACK_USAGE.to_string()))?;
            match sub.as_str() {
                "add" => {
                    let kind = match f.positional().as_deref() {
                        Some("video") => TrackKind::Video,
                        Some("audio") => TrackKind::Audio,
                        _ => {
                            return Err(ParseError::Invalid(
                                "usage: :track add video|audio".to_string(),
                            ));
                        }
                    };
                    f.finish(":track add video|audio")?;
                    Ok(Action::TrackAdd { kind })
                }
                "mute" => {
                    let track = match f.positional() {
                        Some(n) => {
                            let n = n.parse::<usize>().map_err(|_| {
                                ParseError::Invalid(format!(
                                    ":track mute expects a number, got {n:?}"
                                ))
                            })?;
                            zero_based(n, ":track mute [N]")?
                        }
                        None => d.track,
                    };
                    f.finish(":track mute [N]")?;
                    Ok(Action::TrackMute { track })
                }
                "rm" | "remove" => {
                    let raw = f
                        .positional()
                        .ok_or_else(|| ParseError::Invalid(TRACK_USAGE.to_string()))?;
                    let n: usize = raw.parse().map_err(|_| {
                        ParseError::Invalid(format!(":track rm expects a number, got {raw:?}"))
                    })?;
                    f.finish(":track rm N")?;
                    Ok(Action::TrackRm {
                        track: zero_based(n, ":track rm N")?,
                    })
                }
                "ls" => Err(ParseError::Unknown("track ls".to_string())),
                other => Err(ParseError::Invalid(format!(
                    "unknown :track subcommand {other:?} — add · mute · rm · ls"
                ))),
            }
        }
        other => Err(ParseError::Unknown(other.to_string())),
    }
}

/// Flags for `--track` subcommands (`add`/`mute`/`rm`/`ls`).
pub const TRACK_USAGE: &str =
    "usage: :track add video|audio · :track mute [N] · :track rm N · :track ls";

/// The `--expect` flags, one spelling for the CLI and `:cmd`. A check only
/// owns some of them; `expect_from_args` refuses the rest.
const ANNOTATION_EXPECT_USAGE: &str = "usage: :annotation add --expect cam|crop-stable|work-in-frame|subject-in-frame|words-complete|absent|no-sliver \
     --timeline [--at T] [--to T] [--track N] [--asset N | --group N] \
     [--tolerance-frames N] [--max-move P] [--no-hold-size] [--margin P] \
     [--min-coverage F] [--transcript NAME] [--product HASH] [--label NAME] \
     [--subject-id ID] [--min-confidence F] [--black] [--min-frames N]";

