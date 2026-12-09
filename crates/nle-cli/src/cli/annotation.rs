use clap::{Subcommand, ValueEnum};
use std::path::PathBuf;

/// Annotation subcommands.
///
/// `Add` carries every check's flags as `Option`s (clap's shape); boxing them
/// would only make the command line harder to build, and this enum lives for
/// one argv parse.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Subcommand)]
pub(crate) enum AnnotationCmd {
    /// Add a note anchored to a source time or timeline position, a chapter
    /// marker, or an expectation a finished render must satisfy
    Add {
        /// Note text (omit with --expect/--marker)
        #[arg(required_unless_present_any = ["expect", "marker"])]
        text: Option<String>,
        /// Source asset id (from `nile media ls`), or the cam/absent/no-sliver
        /// subject
        #[arg(long, group = "source")]
        asset: Option<u32>,
        /// Media group id; --time is then on the group clock, or the
        /// cam/absent subject
        #[arg(long, group = "source")]
        group: Option<u32>,
        /// Source time (seconds or timecode)
        #[arg(
            long,
            value_name = "TIME",
            allow_hyphen_values = true,
            required_unless_present = "timeline"
        )]
        time: Option<String>,
        /// Anchor to the timeline clip under --at instead of a source time;
        /// required for --expect/--marker
        #[arg(long, conflicts_with = "time")]
        timeline: bool,
        /// Timeline position to pin (with --timeline)
        #[arg(
            long,
            value_name = "TIME",
            allow_hyphen_values = true,
            conflicts_with = "time",
            requires = "timeline"
        )]
        at: Option<String>,
        /// End of a timeline range (with --timeline; default: a point at --at)
        #[arg(
            long,
            value_name = "TIME",
            allow_hyphen_values = true,
            conflicts_with = "time",
            requires = "timeline"
        )]
        to: Option<String>,
        /// Track for --timeline (1-based; default 1)
        #[arg(long, value_name = "N", default_value_t = 1)]
        track: usize,
        /// Write a chapter marker at a timeline point; TEXT is an optional
        /// title (needs --timeline)
        #[arg(
            long,
            value_name = "TEXT",
            num_args = 0..=1,
            default_missing_value = "",
            requires = "timeline",
            conflicts_with_all = ["text", "expect", "time", "asset", "group"]
        )]
        marker: Option<String>,
        /// Write a check a finished render must satisfy (needs --timeline)
        #[arg(
            long,
            value_enum,
            value_name = "CHECK",
            conflicts_with = "text",
            requires = "timeline"
        )]
        expect: Option<ExpectCheck>,
        /// cam/absent: frames trimmed from each end before checking (default 0)
        #[arg(long, value_name = "N")]
        tolerance_frames: Option<i64>,
        /// crop-stable: maximum crop movement, percent per second (default 25)
        #[arg(long, value_name = "P")]
        max_move: Option<f64>,
        /// crop-stable: a panning crop must not change size (default: hold)
        #[arg(long)]
        no_hold_size: bool,
        /// work-in-frame: percent of the picture kept on every side (default 5)
        #[arg(long, value_name = "P")]
        margin: Option<f64>,
        /// words-complete: with a transcript, the fraction of relevant words
        /// that must be whole; without one, the fraction of checked frames
        /// that must carry audio (default 1.0)
        #[arg(long, value_name = "F")]
        min_coverage: Option<f64>,
        /// words-complete: transcript hash (`t1-…`) from the project's
        /// transcript store
        #[arg(long, value_name = "HASH")]
        transcript: Option<String>,
        /// subject-in-frame: detector product hash (`a1-…`)
        #[arg(long, value_name = "HASH")]
        product: Option<String>,
        /// subject-in-frame: detector class to check
        #[arg(long, value_name = "LABEL")]
        label: Option<String>,
        /// subject-in-frame: detector instance id (default: every box of the
        /// label)
        #[arg(long, value_name = "ID")]
        subject_id: Option<String>,
        /// subject-in-frame: lowest box confidence to count (0..=1, default 0)
        #[arg(long, value_name = "F")]
        min_confidence: Option<f64>,
        /// absent: also refuse black frames (and a blend's black side)
        #[arg(long)]
        black: bool,
        /// no-sliver: shortest visible run, in frames (default 2)
        #[arg(long, value_name = "N")]
        min_frames: Option<i64>,
    },
    /// List annotations (id, status, anchor, text)
    Ls {
        /// Sequence id (default: the active one)
        #[arg(long)]
        sequence: Option<u32>,
    },
    /// Check a render's report against the sequence's expectations
    Check {
        /// The exported video (or its .report.json)
        #[arg(long, value_name = "FILE")]
        report: PathBuf,
        /// Sequence id (default: the report's own)
        #[arg(long)]
        sequence: Option<u32>,
        /// Only these annotation ids (repeatable)
        #[arg(long = "id", value_name = "N")]
        id: Vec<u32>,
        /// Print the check report as JSON (also when a check fails)
        #[arg(long)]
        json: bool,
    },
    /// Remove an annotation
    Rm {
        /// Annotation id (from `nile annotation ls`)
        id: u32,
    },
    /// Mark an annotation resolved
    Resolve {
        /// Annotation id
        id: u32,
    },
    /// Replace a note or marker's text (a blank marker text clears its title)
    Retitle {
        /// Annotation id
        id: u32,
        /// New text
        text: String,
    },
}

/// The `--expect` checks, spelled like the check's wire name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum ExpectCheck {
    /// Every checked frame shows this asset (or a member of this group)
    Cam,
    /// The crop window never moves faster than --max-move and keeps its size
    CropStable,
    /// Every crop keeps --margin percent of the picture on every side
    WorkInFrame,
    /// Every detected subject box stays inside the crop --margin
    SubjectInFrame,
    /// The checked span carries audio for --min-coverage of its frames
    WordsComplete,
    /// Nothing named appears (and, with --black, no black frame either)
    Absent,
    /// No visible run is shorter than --min-frames
    NoSliver,
}

impl ExpectCheck {
    /// The model spelling (`crop_stable`), not the clap spelling.
    pub(crate) fn name(self) -> &'static str {
        match self {
            ExpectCheck::Cam => "cam",
            ExpectCheck::CropStable => "crop_stable",
            ExpectCheck::WorkInFrame => "work_in_frame",
            ExpectCheck::SubjectInFrame => "subject_in_frame",
            ExpectCheck::WordsComplete => "words_complete",
            ExpectCheck::Absent => "absent",
            ExpectCheck::NoSliver => "no_sliver",
        }
    }
}
