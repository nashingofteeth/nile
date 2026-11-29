//! The `annotation` verb and the `--expect` flags it carries.
//!
//! `:annotation` addresses either a source time or a timeline span; the
//! `--expect` form builds a typed Expectation through the same flag table the
//! CLI uses, so the two spellings cannot drift.

use crate::annotation::{Anchor, AnnotationKind, SourceRef};
use crate::expect::Expectation;

use super::super::Action;
use super::values::{opt_f64, opt_i64, opt_time, opt_u32, parse_exact, parse_track};
use super::{Flags, ParseDefaults, ParseError};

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

/// The `--expect` flags, one spelling for the CLI and `:cmd`. A check only
/// owns some of them; `expect_from_args` refuses the rest.
const ANNOTATION_EXPECT_USAGE: &str = "usage: :annotation add --expect cam|crop-stable|work-in-frame|subject-in-frame|words-complete|absent|no-sliver \
     --timeline [--at T] [--to T] [--track N] [--asset N | --group N] \
     [--tolerance-frames N] [--max-move P] [--no-hold-size] [--margin P] \
     [--min-coverage F] [--transcript NAME] [--product HASH] [--label NAME] \
     [--subject-id ID] [--min-confidence F] [--black] [--min-frames N]";

/// Parse `:annotation …` into an [`Action`].
pub(super) fn parse(f: &mut Flags, d: &ParseDefaults) -> Result<Action, ParseError> {
    let sub = f.positional().ok_or_else(|| {
        ParseError::Invalid(
            "usage: :annotation add TEXT (--asset N | --group N) --time T | \
                 :annotation add TEXT --timeline [--at T] | \
                 :annotation add --marker [TEXT] --timeline [--at T] | \
                 :annotation add --expect CHECK --timeline [--at T] | \
                 :annotation ls | :annotation check --report FILE | \
                 :annotation rm N | :annotation resolve N"
                .to_string(),
        )
    })?;
    match sub.as_str() {
        "add" => {
            let expect_check = f.take("expect");
            let marker = f.take_opt("marker");
            let text = f.positional();
            if marker.is_some() && (expect_check.is_some() || text.is_some()) {
                return Err(ParseError::Invalid(
                    ":annotation add --marker takes an optional TITLE; do not also pass \
                     TEXT or --expect"
                        .to_string(),
                ));
            }
            if let Some(title) = marker {
                let timeline = f.take_bool("timeline");
                if !timeline {
                    return Err(ParseError::Invalid(
                        ":annotation add --marker needs --timeline (a chapter is a timeline point)"
                            .to_string(),
                    ));
                }
                // Take every source flag before deciding: a short-circuit
                // would leave the second offender in the bag and `finish`
                // would report "unknown option" instead of the real rule.
                let asset = f.take("asset");
                let group = f.take("group");
                let time = f.take("time");
                if asset.is_some() || group.is_some() || time.is_some() {
                    return Err(ParseError::Invalid(
                        ":annotation add --marker is a timeline point — drop --asset/--group/--time"
                            .to_string(),
                    ));
                }
                let at = opt_time(f, "at")?.or(d.at).ok_or_else(|| {
                    ParseError::Invalid(":annotation add --marker needs --at T".to_string())
                })?;
                let to = opt_time(f, "to")?;
                let track = parse_track(f, d)?;
                f.finish(
                    ":annotation add --marker [TEXT] --timeline [--at T] [--to T] [--track N]",
                )?;
                return Ok(Action::AnnotationAddAt {
                    track,
                    at,
                    to,
                    kind: AnnotationKind::marker(title.as_deref().unwrap_or_default()),
                });
            }
            let timeline = f.take_bool("timeline");
            if expect_check.is_some() && text.is_some() {
                return Err(ParseError::Invalid(
                    ":annotation add takes TEXT or --expect CHECK, not both".to_string(),
                ));
            }
            if let Some(check) = expect_check {
                if !timeline {
                    return Err(ParseError::Invalid(
                        ":annotation add --expect needs --timeline (a render span)".to_string(),
                    ));
                }
                let args = ExpectArgs {
                    check,
                    asset: opt_u32(f, "asset")?,
                    group: opt_u32(f, "group")?,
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
                };
                let expect = expect_from_args(args)?;
                let at = opt_time(f, "at")?.or(d.at).ok_or_else(|| {
                    ParseError::Invalid(":annotation add --timeline needs --at T".to_string())
                })?;
                let to = opt_time(f, "to")?;
                let track = parse_track(f, d)?;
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
                    ":annotation add needs TEXT (or --expect CHECK/--marker)".to_string(),
                )
            })?;
            if timeline {
                // `--asset`/`--group` select a check's subject; a note
                // is anchored to the timeline, so carrying them would
                // silently ignore the flag.
                let asset = opt_u32(f, "asset")?;
                let group = opt_u32(f, "group")?;
                if asset.is_some() || group.is_some() {
                    return Err(ParseError::Invalid(
                        ":annotation add --timeline cannot carry --asset/--group — \
                             drop them, or use --expect for a check"
                            .to_string(),
                    ));
                }
                let at = opt_time(f, "at")?.or(d.at).ok_or_else(|| {
                    ParseError::Invalid(":annotation add --timeline needs --at T".to_string())
                })?;
                let to = opt_time(f, "to")?;
                let track = parse_track(f, d)?;
                f.finish(":annotation add TEXT --timeline [--at T] [--to T] [--track N]")?;
                return Ok(Action::AnnotationAddAt {
                    track,
                    at,
                    to,
                    kind: AnnotationKind::Note { text },
                });
            }
            let asset = opt_u32(f, "asset")?;
            let group = opt_u32(f, "group")?;
            let source = match (asset, group) {
                (Some(id), None) => SourceRef::Asset { id },
                (None, Some(id)) => SourceRef::Group { id },
                _ => {
                    return Err(ParseError::Invalid(
                        ":annotation add needs exactly one of --asset N or --group N".to_string(),
                    ));
                }
            };
            let time = f
                .take("time")
                .ok_or_else(|| {
                    ParseError::Invalid(":annotation add needs --time T (source time)".to_string())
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
        // Reads, handled by the front-end: `ls` lists annotations,
        // `check` evaluates them against a render report. Neither
        // changes the project, so neither is an action.
        "ls" | "check" => Err(ParseError::Unknown("annotation".to_string())),
        other => Err(ParseError::Invalid(format!(
            "unknown annotation command {other:?} — use add, ls, check, rm or resolve"
        ))),
    }
}
