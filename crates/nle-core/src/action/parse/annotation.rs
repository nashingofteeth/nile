//! The `annotation` verb and the `--expect` flags it carries.
//!
//! `:annotation` addresses either a source time or a timeline span; the
//! `--expect` form builds a typed Expectation through this shared parser, which
//! both the TUI `:` line and the CLI (after clap parses only its argv surface)
//! route into, so the two spellings cannot drift.

use crate::annotation::{Anchor, AnnotationKind, SourceRef};
use crate::expect::Expectation;
use crate::time::Seconds;

use super::super::Action;
use super::values::{opt_f64, opt_i64, opt_time, opt_u32, parse_exact, parse_json, parse_track};
use super::{Flags, ParseDefaults, ParseError};

/// The typed inputs of `annotation add`, built by this shared `:cmd` parser.
///
/// The parser decides which note/marker/expectation form was asked for and
/// builds this struct; [`annotation_add`] applies the shared rules and
/// messages. Clap only parses the CLI's argv surface, then routes catalog
/// verbs into this same parser, so the front-ends cannot drift.
#[derive(Debug, Clone, Default)]
pub struct AnnotationAddArgs {
    /// Note text, or `None` with `--expect`/`--marker`.
    pub text: Option<String>,
    /// Source asset id for a source note or a check subject.
    pub asset: Option<u32>,
    /// Media group id for a source note or a check subject.
    pub group: Option<u32>,
    /// Parsed source time for a source-anchored note.
    pub source_time: Option<Seconds>,
    /// Whether the annotation is timeline-anchored.
    pub timeline: bool,
    /// Timeline position, already defaulted by the front-end.
    pub at: Option<f64>,
    /// Timeline range end.
    pub to: Option<f64>,
    /// Zero-based track index, already defaulted by the front-end.
    pub track: usize,
    /// `Some` when `--marker` was given; an empty string is a bare marker.
    pub marker: Option<String>,
    /// Parsed expectation, when `--expect` was given.
    pub expect: Option<Expectation>,
}

/// Decide one `annotation add` from typed inputs.
///
/// The branches are exclusive in this order: marker, expectation, timeline
/// note, source note. Each refusal names the flag that caused it.
pub fn annotation_add(a: AnnotationAddArgs) -> Result<Action, ParseError> {
    let AnnotationAddArgs {
        text,
        asset,
        group,
        source_time,
        timeline,
        at,
        to,
        track,
        marker,
        expect,
    } = a;
    if let Some(marker) = marker {
        if !timeline {
            return Err(invalid(
                "--marker needs --timeline (a chapter is a timeline point)",
            ));
        }
        if text.is_some() || expect.is_some() {
            return Err(invalid("use --marker TITLE or TEXT/--expect, not both"));
        }
        if asset.is_some() || group.is_some() || source_time.is_some() {
            return Err(invalid(
                "--marker is a timeline point — drop --asset/--group/--time",
            ));
        }
        let at = at.ok_or_else(|| invalid("annotation add --marker needs --at TIME"))?;
        // A point marker is sequence-level: it can sit on a gap and survives
        // the clip being deleted. A range marker keeps its clip-relative
        // endpoints so trimming follows the footage.
        return Ok(match to {
            Some(to) => Action::AnnotationAddAt {
                track,
                at,
                to: Some(to),
                kind: AnnotationKind::marker(&marker),
            },
            None => Action::AnnotationAddSequence {
                at,
                kind: AnnotationKind::marker(&marker),
            },
        });
    }
    if let Some(expect) = expect {
        if text.is_some() {
            return Err(invalid("use TEXT or --expect, not both"));
        }
        if !timeline {
            return Err(invalid("--expect needs --timeline (a render span)"));
        }
        let at = at.ok_or_else(|| invalid("annotation add --timeline needs --at TIME"))?;
        return Ok(Action::AnnotationAddAt {
            track,
            at,
            to,
            kind: AnnotationKind::Expectation { expect },
        });
    }
    let text =
        text.ok_or_else(|| invalid("annotation add needs TEXT (or --expect CHECK/--marker)"))?;
    if timeline {
        if asset.is_some() || group.is_some() {
            return Err(invalid(
                "annotation add --timeline cannot carry --asset/--group — \
                 drop them, or use --expect for a check",
            ));
        }
        let at = at.ok_or_else(|| invalid("annotation add --timeline needs --at TIME"))?;
        return Ok(Action::AnnotationAddAt {
            track,
            at,
            to,
            kind: AnnotationKind::Note { text },
        });
    }
    let source = match (asset, group) {
        (Some(id), None) => SourceRef::Asset { id },
        (None, Some(id)) => SourceRef::Group { id },
        _ => {
            return Err(invalid(
                "annotation add needs exactly one of --asset N or --group N",
            ));
        }
    };
    let time = source_time.ok_or_else(|| invalid("annotation add needs --time T (source time)"))?;
    Ok(Action::AnnotationAdd {
        anchor: Anchor::Source { source, time },
        kind: AnnotationKind::Note { text },
    })
}

fn invalid(message: impl Into<String>) -> ParseError {
    ParseError::Invalid(message.into())
}

/// The parameters of an `--expect` call, before the check kind picks which of
/// them apply. Filled by the shared `:cmd` parser (the CLI routes catalog
/// verbs here after clap parses only its surface) and validated by
/// [`expect_from_args`], so a new flag cannot drift between the front-ends.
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
    /// Minimum coverage for `words_complete`: with a transcript, the fraction
    /// of relevant words that must be whole; without one, the fraction of
    /// checked frames that must carry audio. Owned by `words_complete` only.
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

/// The `--expect` flags in the shared `:cmd` grammar (which the CLI routes
/// catalog verbs into after clap parses the surface). A check only owns some
/// of them; `expect_from_args` refuses the rest.
const ANNOTATION_EXPECT_USAGE: &str = "usage: :annotation add --expect cam|crop-stable|work-in-frame|subject-in-frame|words-complete|absent|no-sliver \
     --timeline [--at T] [--to T] [--track N] [--asset N | --group N] \
     [--tolerance-frames N] [--max-move P] [--no-hold-size] [--margin P] \
     [--min-coverage F] [--transcript NAME] [--product HASH] [--label NAME] \
     [--subject-id ID] [--min-confidence F] [--black] [--min-frames N]";

/// The usage line for the form the caller asked for, so a leftover flag is
/// named against the right grammar.
fn add_usage(has_marker: bool, has_expect: bool, timeline: bool) -> &'static str {
    if has_marker {
        ":annotation add --marker [TEXT] --timeline [--at T] [--to T] [--track N]"
    } else if has_expect {
        ANNOTATION_EXPECT_USAGE
    } else if timeline {
        ":annotation add TEXT --timeline [--at T] [--to T] [--track N]"
    } else {
        ":annotation add TEXT (--asset N | --group N) --time T"
    }
}

/// Parse `:annotation …` into an [`Action`].
pub(super) fn parse(f: &mut Flags, d: &ParseDefaults) -> Result<Action, ParseError> {
    let sub = f.positional().ok_or_else(|| {
        ParseError::Invalid(
            "usage: :annotation add TEXT (--asset N | --group N) --time T | \
                 :annotation add TEXT --timeline [--at T] | \
                 :annotation add --marker [TEXT] --timeline [--at T] | \
                 :annotation add --expect CHECK --timeline [--at T] | \
                 :annotation ls | :annotation check --report FILE | \
                 :annotation retarget N --anchor JSON | :annotation rm N | :annotation resolve N | :annotation retitle N TEXT"
                .to_string(),
        )
    })?;
    match sub.as_str() {
        "add" => {
            let expect_check = f.take("expect");
            let has_expect = expect_check.is_some();
            // A check flag is meaningless without the check: name it here,
            // before it is silently ignored. This is the CLI's old refusal
            // (and the only place it lives now).
            if !has_expect {
                let stray = [
                    "tolerance-frames",
                    "max-move",
                    "no-hold-size",
                    "margin",
                    "min-coverage",
                    "transcript",
                    "product",
                    "label",
                    "subject-id",
                    "min-confidence",
                    "black",
                    "min-frames",
                ]
                .into_iter()
                .find(|name| f.has(name));
                if let Some(name) = stray {
                    return Err(ParseError::Invalid(format!("--{name} needs --expect")));
                }
            }
            let marker = f.take_opt("marker").map(|title| title.unwrap_or_default());
            let text = f.positional();
            // Keep the pre-refactor refusal order: the marker/expect/text
            // conflict is named before a missing `--timeline`, and
            // `--expect` is not parsed (which can fail) until the form is
            // known. The shared decision runs after extraction; these guards
            // only preserve which error a combined invalid input reports.
            if marker.is_some() && (has_expect || text.is_some()) {
                return Err(ParseError::Invalid(
                    ":annotation add --marker takes an optional TITLE; do not also pass \
                     TEXT or --expect"
                        .to_string(),
                ));
            }
            if has_expect && text.is_some() {
                return Err(ParseError::Invalid(
                    ":annotation add takes TEXT or --expect CHECK, not both".to_string(),
                ));
            }
            let timeline = f.take_bool("timeline");
            if has_expect && !timeline {
                return Err(ParseError::Invalid(
                    ":annotation add --expect needs --timeline (a render span)".to_string(),
                ));
            }
            let asset = opt_u32(f, "asset")?;
            let group = opt_u32(f, "group")?;
            let expect = match expect_check {
                Some(check) => Some(expect_from_args(ExpectArgs {
                    check,
                    asset,
                    group,
                    tolerance_frames: opt_i64(f, "tolerance-frames")?,
                    max_move_pct_per_sec: opt_f64(f, "max-move")?,
                    no_hold_size: f.take_bool("no-hold-size"),
                    margin_pct: opt_f64(f, "margin")?,
                    min_coverage: opt_f64(f, "min-coverage")?,
                    transcript: f.take("transcript"),
                    product: f.take("product"),
                    label: f.take("label"),
                    subject_id: f.take("subject-id"),
                    min_confidence: opt_f64(f, "min-confidence")?,
                    black: f.take_bool("black"),
                    min_frames: opt_i64(f, "min-frames")?,
                })?),
                None => None,
            };
            // Name the combination conflicts before any value is parsed, as
            // the old branches did: `--asset 1 --at bad` is a source-flag
            // misuse, not a bad time.
            if marker.is_some() && (asset.is_some() || group.is_some() || f.has("time")) {
                return Err(ParseError::Invalid(
                    ":annotation add --marker is a timeline point — drop --asset/--group/--time"
                        .to_string(),
                ));
            }
            if timeline && marker.is_none() && !has_expect && (asset.is_some() || group.is_some()) {
                return Err(ParseError::Invalid(
                    ":annotation add --timeline cannot carry --asset/--group — \
                     drop them, or use --expect for a check"
                        .to_string(),
                ));
            }
            // Only a timeline form uses at/to/track. A source note keeps the
            // CLI's old contract: `--track` is inert but still validated as a
            // number, while `--at`/`--to` are not part of the form and reach
            // `finish` as unknown options.
            let (at, to, track) = if timeline {
                (
                    opt_time(f, "at")?.or(d.at),
                    opt_time(f, "to")?,
                    parse_track(f, d)?,
                )
            } else {
                let _ = super::values::opt_usize(f, "track")?;
                (None, None, d.track)
            };
            // The source note's flag pair is named before `--time` is parsed,
            // matching the old branch order and its message.
            if !timeline
                && marker.is_none()
                && !has_expect
                && matches!((asset, group), (Some(_), Some(_)) | (None, None))
            {
                return Err(ParseError::Invalid(
                    ":annotation add needs exactly one of --asset N or --group N".to_string(),
                ));
            }
            // A marker consumes `--time` so the shared decision can say "drop
            // --asset/--group/--time"; a timeline note leaves it for `finish`.
            let source_time = if !timeline || marker.is_some() {
                f.take("time").map(|time| parse_exact(&time)).transpose()?
            } else {
                None
            };
            let has_marker = marker.is_some();
            let action = annotation_add(AnnotationAddArgs {
                text,
                asset,
                group,
                source_time,
                timeline,
                at,
                to,
                track,
                marker,
                expect,
            })?;
            f.finish(add_usage(has_marker, has_expect, timeline))?;
            Ok(action)
        }
        "retarget" => parse_retarget(f),
        "rm" => {
            let id = f
                .positional()
                .ok_or_else(|| ParseError::Invalid(":annotation rm needs ID".to_string()))?
                .parse::<u32>()
                .map_err(|_| ParseError::Invalid(":annotation rm expects a number".to_string()))?;
            f.finish(":annotation rm ID")?;
            Ok(Action::AnnotationRemove { id })
        }
        "resolve" => {
            let id = f
                .positional()
                .ok_or_else(|| ParseError::Invalid(":annotation resolve needs ID".to_string()))?
                .parse::<u32>()
                .map_err(|_| {
                    ParseError::Invalid(":annotation resolve expects a number".to_string())
                })?;
            f.finish(":annotation resolve ID")?;
            Ok(Action::AnnotationResolve { id })
        }
        "retitle" => {
            let words = f.positionals();
            let Some((id, text)) = words.split_first() else {
                return Err(ParseError::Invalid(
                    ":annotation retitle needs ID and TEXT".to_string(),
                ));
            };
            if text.is_empty() {
                return Err(ParseError::Invalid(
                    ":annotation retitle needs TEXT (use \"\" to clear a marker title)".to_string(),
                ));
            }
            let id = id.parse::<u32>().map_err(|_| {
                ParseError::Invalid(":annotation retitle expects a numeric ID".to_string())
            })?;
            f.finish(":annotation retitle ID TEXT")?;
            Ok(Action::AnnotationRetitle {
                id,
                text: text.join(" "),
            })
        }
        // Reads, handled by the front-end: `ls` lists annotations,
        // `check` evaluates them against a render report. Neither
        // changes the project, so neither is an action.
        "ls" | "check" => Err(ParseError::Unknown("annotation".to_string())),
        other => Err(ParseError::Invalid(format!(
            "unknown annotation command {other:?} — use add, ls, check, rm, resolve, retitle or retarget"
        ))),
    }
}

fn parse_retarget(f: &mut Flags) -> Result<Action, ParseError> {
    let id = f
        .positional()
        .ok_or_else(|| ParseError::Invalid(":annotation retarget needs ID".to_string()))?
        .parse::<u32>()
        .map_err(|_| {
            ParseError::Invalid(":annotation retarget expects a numeric ID".to_string())
        })?;
    let raw = f.take("anchor").ok_or_else(|| {
        ParseError::Invalid(":annotation retarget needs --anchor JSON".to_string())
    })?;
    let anchor: Anchor = parse_json(&raw, "--anchor")?;
    f.finish(":annotation retarget ID --anchor JSON")?;
    Ok(Action::AnnotationRetarget { id, anchor })
}
