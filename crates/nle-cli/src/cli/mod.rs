use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};
use nle_ffmpeg::Encoder;

use crate::cmd::export::QualityPreset;
use crate::cmd::import::GroupSpec;

mod job;
pub(crate) use job::JobCmd;

mod media;
pub(crate) use media::MediaCmd;

mod action;
pub(crate) use action::ActionCmd;

mod skill;
pub(crate) use skill::SkillCmd;

mod annotation;
pub(crate) use annotation::AnnotationCmd;

mod text;
pub(crate) use text::TextCmd;

mod adjustment;
pub(crate) use adjustment::AdjustmentCmd;

mod analysis;
pub(crate) use analysis::AnalysisCmd;

mod intent;
pub(crate) use intent::IntentCmd;

mod group;
pub(crate) use group::GroupCmd;

mod cache;
pub(crate) use cache::CacheCmd;

mod track;
pub(crate) use track::TrackCmd;

mod sequence;
pub(crate) use sequence::SequenceCmd;

mod project;
pub(crate) use project::ProjectCmd;

mod transcript;
pub(crate) use transcript::{TranscriptCmd, TranscriptEditArgs};

/// The product version plus every schema version a binary can care about.
/// Built from the constants (not a second literal list) so a bump cannot
/// leave `--version` naming an old format.
pub(crate) fn long_version() -> String {
    format!(
        "{} (project v{}, history v{}, protocol v{}, render {}, evidence {})",
        env!("CARGO_PKG_VERSION"),
        nle_core::project::PROJECT_VERSION,
        nle_core::edit::HISTORY_VERSION,
        nle_protocol::PROTOCOL_VERSION,
        crate::proxy::RENDER_VERSION,
        crate::cmd::frames::EVIDENCE_VERSION,
    )
}

#[derive(Parser)]
#[command(
    name = "nile",
    version,
    about = "a terminal-native NLE",
    // `--to -1.5` is a real thing (an edge reaching back past time 0), and
    // for the rest a negative is our own clear error, not clap's
    // "unexpected argument '-1'".
    allow_negative_numbers = true
)]
pub(crate) struct Cli {
    /// Project file (default: .nile/config.json, else nile.json)
    #[arg(short, long, global = true, value_name = "FILE")]
    pub(crate) project: Option<PathBuf>,

    #[command(subcommand)]
    pub(crate) command: Cmd,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Cmd {
    /// Show or set the directory's default project
    Default {
        /// Project path to make default; omit to show the current default
        file: Option<PathBuf>,
        /// Remove the configured default and fall back to nile.json
        #[arg(long)]
        unset: bool,
    },
    /// Project-file maintenance (migrate old anchors/history)
    Project {
        #[command(subcommand)]
        action: ProjectCmd,
    },
    /// Create an empty project
    Init {
        /// Overwrite an existing project file
        #[arg(long)]
        force: bool,
    },
    /// Probe files and add them to the media pool
    Import {
        /// Media files to import
        files: Vec<PathBuf>,
        /// Group the imported files as one logical recording (argument order)
        #[arg(long, value_name = "NAME")]
        group: Option<String>,
    },
    /// Place a clip on the video track
    Add {
        /// Media file (auto-imported if new)
        file: PathBuf,
        /// Track number to place on (1-based; default 1)
        #[arg(long, default_value_t = 1)]
        track: usize,
        /// Timeline position (default: end of track)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        at: Option<String>,
        /// Source in-point (default: 0)
        #[arg(long = "in", value_name = "TIME", allow_negative_numbers = true)]
        in_point: Option<String>,
        /// Source out-point (default: end of file)
        #[arg(long = "out", value_name = "TIME", allow_negative_numbers = true)]
        out_point: Option<String>,
        /// Also place the file's audio on the first audio track in the same link group
        #[arg(long)]
        linked: bool,
    },
    /// Group clips on distinct tracks into one link group (A/V sync or multi-cam)
    Link {
        /// Clip ids to link (two or more; commas accepted)
        #[arg(value_name = "CLIP", num_args = 0.., value_delimiter = ',')]
        clips: Vec<u32>,
        /// Clip id to link (repeatable; commas accepted)
        #[arg(long = "clip", value_name = "N", value_delimiter = ',')]
        clip: Vec<u32>,
        /// Comma-separated clip ids to link
        #[arg(long = "clips", value_name = "IDS")]
        clips_list: Option<String>,
    },
    /// Detach a clip from its link group
    Unlink {
        /// Clip id to unlink
        #[arg(long, value_name = "N", required = true)]
        clip: u32,
    },
    /// Internal: pure-model AddLinked spelling (parity tests / wire probes)
    #[command(hide = true)]
    AddLinked {
        /// Video track number (1-based)
        #[arg(long)]
        track: usize,
        /// Audio track number (1-based)
        #[arg(long)]
        audio_track: usize,
        /// Timeline position
        #[arg(long, allow_negative_numbers = true)]
        at: String,
        /// Video clip JSON
        #[arg(long)]
        video: String,
        /// Audio clip JSON
        #[arg(long)]
        audio: String,
    },
    /// Remove a clip by id (see `nile show`); `--ripple` closes the gap
    Remove {
        /// Clip id
        id: u32,
        /// Ripple: followers slide left instead of leaving a gap
        #[arg(long)]
        ripple: bool,
    },
    /// Change a clip's playback speed (the track ripples to fit)
    Speed {
        /// Clip id (from `nile show`)
        id: u32,
        /// New speed in percent: 100 = normal, 50 = half, 200 = double
        #[arg(allow_negative_numbers = true)]
        rate: String,
        /// Track number (1-based; default 1)
        #[arg(long, default_value_t = 1)]
        track: usize,
    },
    /// Move a segment's in-edge to a position (TUI `i`; `--ripple` = `I`)
    TrimIn {
        /// Where the new edge lands (seconds or timecode)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        at: String,
        /// Track number (1-based; default 1)
        #[arg(long, default_value_t = 1)]
        track: usize,
        /// Ripple: followers slide left to close the trimmed span
        #[arg(long)]
        ripple: bool,
        /// Trim this clip only (its id; finds its own track)
        #[arg(long, value_name = "N", conflicts_with = "seg")]
        clip: Option<u32>,
        /// Trim this segment only (0-based, on --track)
        #[arg(long, value_name = "N")]
        seg: Option<usize>,
    },
    /// Move a segment's out-edge to a position (TUI `o` / `O`)
    TrimOut {
        /// Where the new edge lands (seconds or timecode)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        at: String,
        /// Track number (1-based; default 1)
        #[arg(long, default_value_t = 1)]
        track: usize,
        /// Ripple: followers slide left to close the trimmed span
        #[arg(long)]
        ripple: bool,
        /// Trim this clip only (its id; finds its own track)
        #[arg(long, value_name = "N", conflicts_with = "seg")]
        clip: Option<u32>,
        /// Trim this segment only (0-based, on --track)
        #[arg(long, value_name = "N")]
        seg: Option<usize>,
    },
    /// Split the segment under a position (TUI `c`)
    Split {
        /// Where to cut (seconds or timecode)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        at: String,
        /// Track number (1-based; default 1)
        #[arg(long, default_value_t = 1)]
        track: usize,
    },
    /// Cut every track's clip under a position (TUI `C`)
    SplitAll {
        /// Where to cut (seconds or timecode)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        at: String,
    },
    /// Insert a gap at a position (TUI `_`)
    Gap {
        /// Where to insert (seconds or timecode)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        at: String,
        /// Gap length in frames (default 1)
        #[arg(long, allow_negative_numbers = true)]
        frames: Option<i64>,
        /// Gap length as a time (alternative to --frames)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        dur: Option<String>,
        /// Track number (1-based; default 1)
        #[arg(long, default_value_t = 1)]
        track: usize,
    },
    /// Replace a timeline interval with explicit segments (world-writable form
    /// for tracked segment kinds; prefer `nile action apply` for keyed plans)
    ReplaceRange {
        /// Start of the interval (seconds or timecode)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        at: String,
        /// End of the interval (seconds or timecode)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        to: String,
        /// Segments to insert as a JSON array of wire Segment objects
        #[arg(long, value_name = "JSON")]
        segments: String,
        /// Track number (1-based; default 1)
        #[arg(long, default_value_t = 1)]
        track: usize,
    },
    /// Delete a segment or a whole-segment range (TUI `dd`; `--ripple` = `D`)
    Delete {
        /// Delete the segment under this position
        #[arg(
            long,
            value_name = "TIME",
            required_unless_present_any = ["clip", "seg", "from_seg", "to_seg"]
        , allow_negative_numbers = true)]
        at: Option<String>,
        /// Delete this clip by id (finds its track)
        #[arg(long)]
        clip: Option<u32>,
        /// Delete this segment by index (from `nile show`)
        #[arg(long)]
        seg: Option<usize>,
        /// Delete a range: first segment index (0-based)
        #[arg(long, requires = "to_seg")]
        from_seg: Option<usize>,
        /// Delete a range: last segment index, inclusive
        #[arg(long, requires = "from_seg")]
        to_seg: Option<usize>,
        /// Track number (1-based; default 1)
        #[arg(long, default_value_t = 1)]
        track: usize,
        /// Ripple: followers slide left instead of leaving a gap
        #[arg(long)]
        ripple: bool,
        /// Lift a range: leave a same-length gap instead of rippling followers
        #[arg(long)]
        lift: bool,
    },
    /// Yank a segment or a whole-segment range into the shared register (TUI `yy`/`y`)
    Yank {
        /// Yank the segment under this position
        #[arg(
            long,
            value_name = "TIME",
            required_unless_present_any = ["clip", "seg", "from_seg", "to_seg"]
        , allow_negative_numbers = true)]
        at: Option<String>,
        /// Yank this clip by id (finds its track)
        #[arg(long)]
        clip: Option<u32>,
        /// Yank this segment by index (from `nile show`)
        #[arg(long)]
        seg: Option<usize>,
        /// Yank a range: first segment index (0-based)
        #[arg(long, requires = "to_seg")]
        from_seg: Option<usize>,
        /// Yank a range: last segment index, inclusive
        #[arg(long, requires = "from_seg")]
        to_seg: Option<usize>,
        /// Track number (1-based; default 1)
        #[arg(long, default_value_t = 1)]
        track: usize,
    },
    /// Paste the register at a position (TUI `p`; `--ripple` = `P`)
    Paste {
        /// Where to insert (seconds or timecode)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        at: String,
        /// Track number (1-based; default 1)
        #[arg(long, default_value_t = 1)]
        track: usize,
        /// Ripple: insert and push followers right
        #[arg(long)]
        ripple: bool,
        /// Paste the whole range register (visual `p`); implies ripple
        #[arg(long)]
        range: bool,
    },
    /// Move one edge of a clip or gap to a position (the extend commit)
    Extend {
        /// The clip whose edge to move (finds its track)
        #[arg(long, required_unless_present_any = ["seg", "at"])]
        clip: Option<u32>,
        /// The segment whose edge to move (index from `nile show`)
        #[arg(long)]
        seg: Option<usize>,
        /// The segment under this position (alternative to --clip/--seg)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        at: Option<String>,
        /// Which edge: in (head/left) or out (tail/right)
        #[arg(long, value_name = "EDGE")]
        edge: String,
        /// Where the edge lands (seconds or timecode; may be negative)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        to: String,
        /// Track number (1-based; default 1)
        #[arg(long, default_value_t = 1)]
        track: usize,
        /// Ripple: push followers aside instead of overwriting
        #[arg(long)]
        ripple: bool,
    },
    /// Add or edit a transition at a boundary (TUI `x`/`X`; omitting kind/length keeps an existing blend, while a new blend defaults to dissolve/12 frames)
    Transition {
        /// Which shape: dissolve, fade (through black), or dip (through a color); omit to keep an existing blend's kind or default a new one
        #[arg(value_name = "KIND")]
        kind: Option<String>,
        /// Dip color: white (default), black, or #rrggbb (dip only)
        #[arg(long, value_name = "COLOR")]
        color: Option<String>,
        /// Where the cut is (seconds or timecode)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        at: String,
        /// Length in frames (default 12 for a new blend; omit to keep an existing blend)
        #[arg(long, allow_negative_numbers = true)]
        frames: Option<i64>,
        /// Length as a time (alternative to --frames; omit to keep an existing blend)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        dur: Option<String>,
        /// Retime an existing transition: rate percent (50 = twice as long)
        #[arg(long, value_name = "P", allow_negative_numbers = true)]
        percent: Option<f64>,
        /// Track number (1-based; default 1)
        #[arg(long, default_value_t = 1)]
        track: usize,
    },
    /// Add, remove, or clear a visual effect on a clip (TUI `x`)
    Effect {
        /// Which effect: crop | scale | offset | matte | image-matte | eq | lut | rm | clear
        #[arg(value_name = "KIND")]
        kind: String,
        /// The clip to attach it to
        #[arg(long)]
        clip: u32,
        /// Track number (1-based; default 1)
        #[arg(long, default_value_t = 1)]
        track: usize,
        /// `rm`: which effect to drop; add: which row to replace (0-based;
        /// default: rm's last row, add appends)
        #[arg(long, value_name = "N")]
        index: Option<usize>,
        /// add/replace a keyframe at this timeline position for the effect kind
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        at: Option<String>,
        /// keyframe ease: linear (default) or smoothstep
        #[arg(long, value_name = "EASE")]
        ease: Option<String>,
        /// crop/scale: width as a percentage (crop window; scale 100 = unchanged)
        #[arg(long, value_name = "P", allow_negative_numbers = true)]
        w: Option<f64>,
        /// crop/scale: height as a percentage (crop window; scale 100 = unchanged)
        #[arg(long, value_name = "P", allow_negative_numbers = true)]
        h: Option<f64>,
        /// crop/offset: x percentage (crop top-left; offset shift)
        #[arg(long, value_name = "P", allow_negative_numbers = true)]
        x: Option<f64>,
        /// crop/offset: y percentage (crop top-left; offset shift)
        #[arg(long, value_name = "P", allow_negative_numbers = true)]
        y: Option<f64>,
        /// eq brightness (0 is neutral)
        #[arg(long, value_name = "F", allow_negative_numbers = true)]
        brightness: Option<f64>,
        /// eq contrast (1 is neutral)
        #[arg(long, value_name = "F", allow_negative_numbers = true)]
        contrast: Option<f64>,
        /// eq saturation (1 is neutral)
        #[arg(long, value_name = "F", allow_negative_numbers = true)]
        saturation: Option<f64>,
        /// eq colour temperature in Kelvin (1000..=40000; 6500 is neutral)
        #[arg(long, value_name = "K", allow_negative_numbers = true)]
        temperature: Option<f64>,
        /// eq green↔magenta tint (-1..=1; positive is magenta, 0 is neutral)
        #[arg(long, value_name = "F", allow_negative_numbers = true)]
        tint: Option<f64>,
        /// eq highlights recovery/boost (-1..=1; 0 is neutral)
        #[arg(long, value_name = "F", allow_negative_numbers = true)]
        highlights: Option<f64>,
        /// eq shadows lift/crush (-1..=1; 0 is neutral)
        #[arg(long, value_name = "F", allow_negative_numbers = true)]
        shadows: Option<f64>,
        /// lut3d file or image-matte mask image
        #[arg(long, value_name = "PATH", allow_hyphen_values = true)]
        path: Option<String>,
        /// matte: soft edge width as a percentage of the ellipse radius (0 = hard; default 10)
        #[arg(long, value_name = "P", allow_negative_numbers = true)]
        feather: Option<f64>,
        /// image-matte: mask source channel (luma default, or alpha)
        #[arg(long, value_name = "CHANNEL")]
        channel: Option<String>,
        /// image-matte: invert mask polarity (white hides, black keeps)
        #[arg(long)]
        invert: bool,
    },
    /// Undo the last edit (TUI `u`; works on TUI-made edits too)
    Undo {},
    /// Redo the last undone edit (TUI `Ctrl-r`)
    Redo {},
    /// Drop sub-frame stumps and snap a drifted timeline to the frame grid
    PurgeStumps {
        /// Only this track (1-based); default: every track
        #[arg(long, value_name = "N")]
        track: Option<usize>,
    },
    /// Show the timeline
    Show {
        /// Print the raw project JSON
        #[arg(long)]
        json: bool,
        /// Add the derived per-track/asset time maps (requires --json)
        #[arg(long, requires = "json")]
        maps: bool,
        /// Report this sequence instead of the active one
        #[arg(long, value_name = "ID")]
        sequence: Option<u32>,
    },
    /// Show a sequence's undo/redo log (read-only)
    History {
        /// Print the `history.list` JSON shape
        #[arg(long)]
        json: bool,
        /// Sequence id (default: the active one)
        #[arg(long, value_name = "ID")]
        sequence: Option<u32>,
        /// Show at most N entries, newest first
        #[arg(long, value_name = "N")]
        limit: Option<usize>,
    },
    /// Show or move the stored playhead (shared with the TUI)
    Seek {
        /// Where to move it (seconds or timecode); omit to print it
        #[arg(value_name = "TIME", allow_negative_numbers = true)]
        at: Option<String>,
    },
    /// Media pool: list assets and their usage
    Media {
        #[command(subcommand)]
        action: MediaCmd,
    },
    /// Logical media groups: list, remove
    Group {
        #[command(subcommand)]
        action: GroupCmd,
    },
    /// Action batches: preview/apply protocol JSON or print the action catalog
    Action {
        #[command(subcommand)]
        action: ActionCmd,
    },
    /// Print or install the bundled agent operator skill
    Skill {
        #[command(subcommand)]
        action: SkillCmd,
    },
    /// Notes, markers and render expectations
    Annotation {
        #[command(subcommand)]
        action: AnnotationCmd,
    },
    /// Rendered text titles: add or edit a text segment on a video track
    Text {
        #[command(subcommand)]
        action: TextCmd,
    },
    /// Adjustment layers: transparent effect layers over the lower composite
    Adjustment {
        #[command(subcommand)]
        action: AdjustmentCmd,
    },
    /// Analysis products stored beside the project: transcripts
    Analysis {
        #[command(subcommand)]
        action: AnalysisCmd,
    },
    /// Stored-transcript text editing: show numbered words, cut or keep a selection
    Transcript {
        #[command(subcommand)]
        action: TranscriptCmd,
    },
    /// Expert proposals: list, show, approve, skip, reject, apply
    Intent {
        #[command(subcommand)]
        action: IntentCmd,
    },
    /// Transcribe audio through the Python ML sidecars (ASR + diarization)
    Transcribe {
        /// Asset id (from `nile media ls`): the pooled video asset whose clock
        /// and duration the words use
        #[arg(long)]
        asset: u32,
        /// Audio source whose clock matches the asset (mic/show recording)
        #[arg(
            long,
            value_name = "FILE",
            required_unless_present = "audio_group",
            conflicts_with = "audio_group"
        )]
        audio: Option<PathBuf>,
        /// A media group whose parts are concatenated on the group clock
        #[arg(long, value_name = "ID", conflicts_with = "audio")]
        audio_group: Option<u32>,
        /// Source windows to decode, `START:END[,START:END…]`
        #[arg(
            long,
            value_name = "RANGES",
            allow_negative_numbers = true,
            allow_hyphen_values = true
        )]
        ranges: Option<String>,
        /// mlx-whisper model repo
        #[arg(
            long,
            value_name = "REPO",
            default_value = "mlx-community/whisper-large-v3-turbo"
        )]
        model: String,
        /// Domain terms for the decoder's initial prompt
        #[arg(long, value_name = "TEXT")]
        glossary: Option<String>,
        /// Spoken language code (e.g. en); default: let the model detect
        #[arg(long, value_name = "CODE")]
        language: Option<String>,
        /// Also run the Nemotron diarizer on the same audio
        #[arg(long)]
        diarize: bool,
        /// Turns JSONL path (default: `.nile/<project-id>/analysis/turns-<hash>.jsonl`)
        #[arg(long, value_name = "FILE", requires = "diarize")]
        diarization_out: Option<PathBuf>,
        /// Re-run the sidecars even when a cached transcript/turns exist
        #[arg(long)]
        force: bool,
    },
    /// Write numbered PPM stills plus a JSON manifest for one source window
    Frames {
        /// Asset id (from `nile media ls`)
        #[arg(
            long,
            required_unless_present_any = ["file", "clip"],
            conflicts_with_all = ["file", "clip"]
        )]
        asset: Option<u32>,
        /// Sample a file directly (a rendered clip, not a pooled asset)
        #[arg(long, value_name = "FILE", required_unless_present_any = ["asset", "clip"])]
        file: Option<PathBuf>,
        /// Sample one clip's source span and key each still by clip/source frame
        #[arg(long, value_name = "ID", conflicts_with_all = ["asset", "file"])]
        clip: Option<u32>,
        /// Source start (seconds or timecode; default 0)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        start: Option<String>,
        /// Source window length (default: from --start to the asset's end)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        duration: Option<String>,
        /// Sampling rate (default: the asset's frame rate)
        #[arg(long, value_name = "RATE")]
        fps: Option<String>,
        /// Sample width in pixels (default 64; pass with --height)
        #[arg(long)]
        width: Option<u32>,
        /// Sample height in pixels (default 36; pass with --width)
        #[arg(long)]
        height: Option<u32>,
        /// Existing-or-new output directory for the frames and manifest
        #[arg(long, value_name = "DIR", required_unless_present = "cache")]
        out: Option<PathBuf>,
        /// Sequence holding --clip (default: the active sequence)
        #[arg(long, value_name = "N", requires = "clip")]
        sequence: Option<u32>,
        /// Write into the project's visual cache instead of --out
        #[arg(long, requires = "clip", conflicts_with = "out")]
        cache: bool,
        /// Discard the cached entry and rewrite every still
        #[arg(long, requires = "cache")]
        refresh: bool,
        /// Write the manifest here instead of DIR/manifest.json
        #[arg(long, value_name = "FILE")]
        manifest: Option<PathBuf>,
    },
    /// Write a contact-sheet image (one row per camera, one column per sample)
    Sheet {
        /// Anchor asset id (fixes the session origin for `CAM n` groups)
        #[arg(long)]
        asset: Option<u32>,
        /// Source start (seconds or timecode; default 0)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        start: Option<String>,
        /// Source end (default: the anchor asset's end)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        end: Option<String>,
        /// Samples per camera row (default 3)
        #[arg(long, default_value_t = 3)]
        columns: u32,
        /// Cell width in pixels (default 480)
        #[arg(long, default_value_t = 480)]
        width: u32,
        /// Cell height in pixels (default 16:9 of --width)
        #[arg(long)]
        height: Option<u32>,
        /// Explicit row as CAM=FILE (repeatable); otherwise use CAM n groups
        #[arg(long, value_name = "CAM=FILE")]
        cam: Vec<String>,
        /// Restrict CAM n groups to these camera numbers, as 1,2
        #[arg(long, value_name = "1,2", conflicts_with = "cam")]
        cams: Option<String>,
        /// Stamp each cell with its clip-relative column time (`0.0s`, …)
        #[arg(long)]
        timestamps: bool,
        /// Output image (.ppm, .png, .jpg, …)
        #[arg(long, value_name = "FILE")]
        out: PathBuf,
    },
    /// Export one composite frame of the timeline as an image
    Still {
        /// Timeline position (seconds or timecode; quantized to its frame)
        #[arg(long, value_name = "TIME", allow_negative_numbers = true)]
        at: String,
        /// Output image (.png, .jpg, .ppm, …)
        #[arg(long, value_name = "FILE")]
        out: PathBuf,
        /// Export this sequence instead of the active one
        #[arg(long, value_name = "N")]
        sequence: Option<u32>,
        /// Print a JSON object with frame, time, sequence, output and size
        #[arg(long)]
        json: bool,
    },
    /// Print the report written beside an exported file (output-relative)
    Report {
        /// The exported video (or its .report.json)
        file: PathBuf,
        /// Print the full report JSON
        #[arg(long)]
        json: bool,
    },
    /// Timeline tracks: list, add, mute, sync, remove
    Track {
        #[command(subcommand)]
        action: TrackCmd,
    },
    /// Sequences: list, add, derive, switch the active one, audio post
    Sequence {
        #[command(subcommand)]
        action: SequenceCmd,
    },
    /// On-disk caches: prune old proxy renders (explicit, never automatic)
    Cache {
        #[command(subcommand)]
        action: CacheCmd,
    },
    /// Export a sequence timeline as OpenTimelineIO (.otio) for DaVinci Resolve
    ExportOtio {
        /// Output .otio file (`-` for stdout)
        #[arg(value_name = "FILE")]
        file: PathBuf,
        /// Export this sequence instead of the active one
        #[arg(long, value_name = "ID")]
        sequence: Option<u32>,
        /// Refuse if any feature cannot be exported faithfully (no file written)
        #[arg(long)]
        strict: bool,
        /// Render effect-bearing video spans beside the .otio and place them on
        /// a top track; Resolve cannot import nile effects from OTIO
        #[arg(long)]
        bake_effects: bool,
    },
    /// Import a CMX3600 EDL, building a project from the listed media
    ImportEdl {
        /// The .edl file
        file: PathBuf,
        /// Directory of media to match reels/clip names against
        #[arg(long, value_name = "DIR")]
        media: PathBuf,
        /// Force the frame rate (e.g. 30000/1001, 29.97, 24)
        #[arg(long, value_name = "RATE")]
        fps: Option<String>,
        /// Source timecode that maps to file time zero
        #[arg(long, value_name = "TC", default_value = "00:00:00:00")]
        src_offset: String,
        /// Override a reel: REEL=PATH (repeatable)
        #[arg(long = "map", value_name = "REEL=PATH")]
        map: Vec<String>,
        /// Group files as one recording: NAME=FILE,FILE,… (repeatable)
        #[arg(long = "group", value_name = "NAME=FILE,…")]
        group: Vec<GroupSpec>,
        /// Append to the existing project instead of replacing it
        #[arg(long, conflicts_with = "force")]
        append: bool,
        /// Video track to append to (1-based; default: first video track)
        #[arg(long, value_name = "N", requires = "append")]
        track: Option<usize>,
        /// Output size for a project with no video asset: WxH (e.g. 1280x720)
        #[arg(long, value_name = "WxH")]
        size: Option<String>,
        /// Overwrite an existing project file
        #[arg(long)]
        force: bool,
    },
    /// Import an ATEM switcher-state log (JSON lines)
    ImportAtem {
        /// The switcher log (.jsonl or .drp)
        file: PathBuf,
        /// Directory of media to match source file names against
        #[arg(long, value_name = "DIR")]
        media: Option<PathBuf>,
        /// clipgen manifest.json (ISOs and part lengths)
        #[arg(long, value_name = "FILE")]
        manifest: Option<PathBuf>,
        /// Override a source: NAME=PATH (repeatable)
        #[arg(long = "map", value_name = "NAME=PATH")]
        map: Vec<String>,
        /// Frame rate (default: manifest timelineFps or header videoMode)
        #[arg(long, value_name = "RATE")]
        fps: Option<String>,
        /// Programme audio for a new audio track (default: the log's
        /// Audio Source Files MIC 1 parts, concatenated in part order)
        #[arg(long, value_name = "FILE")]
        audio: Option<PathBuf>,
        /// Video only: skip the default MIC 1 stems
        #[arg(long, conflicts_with = "audio")]
        no_audio: bool,
        /// Append to the existing project instead of replacing it
        #[arg(long, conflicts_with = "force")]
        append: bool,
        /// Video track to append to (1-based; default: first video track)
        #[arg(long, value_name = "N", requires = "append")]
        track: Option<usize>,
        /// Output size override: WxH (e.g. 1280x720)
        #[arg(long, value_name = "WxH")]
        size: Option<String>,
        /// Overwrite an existing project file
        #[arg(long)]
        force: bool,
    },
    /// Import an OpenTimelineIO (.otio) timeline — e.g. a Kdenlive export
    ImportOtio {
        /// The .otio file
        file: PathBuf,
        /// Extra directory of media to pool (for moved files)
        #[arg(long, value_name = "DIR")]
        media: Option<PathBuf>,
        /// Force the frame rate (e.g. 30000/1001, 29.97, 24)
        #[arg(long, value_name = "RATE")]
        fps: Option<String>,
        /// Remap a clip path: OLD=NEW (repeatable)
        #[arg(long = "remap", value_name = "OLD=NEW")]
        remap: Vec<String>,
        /// Group files as one recording: NAME=FILE,FILE,… (repeatable)
        #[arg(long = "group", value_name = "NAME=FILE,…")]
        group: Vec<GroupSpec>,
        /// Append to the existing project instead of replacing it
        #[arg(long, conflicts_with = "force")]
        append: bool,
        /// Video track to append to (1-based; default: first video track)
        #[arg(long, value_name = "N", requires = "append")]
        track: Option<usize>,
        /// Output size for a project with no video asset: WxH (e.g. 1280x720)
        #[arg(long, value_name = "WxH")]
        size: Option<String>,
        /// Overwrite an existing project file
        #[arg(long)]
        force: bool,
    },
    /// Internal: print the project's state directory (used by scripts)
    #[command(hide = true)]
    StatePath,
    /// Internal: the analyzer child `nile analysis analyze`/`detect` spawns
    #[command(hide = true)]
    AnalysisAnalyzer {
        /// Advertise an analyzer-defined task (process-boundary test double)
        #[arg(long = "external-task", value_name = "NAME")]
        external_task: Vec<String>,
    },
    /// Internal: relay mpv's kitty images through temp files (Rex pane monitor)
    #[command(hide = true)]
    KittyRelay {
        /// Pane width in terminal cells (0 = do not scale)
        #[arg(long, default_value_t = 0)]
        columns: u32,
        /// Pane height in terminal cells (0 = do not scale)
        #[arg(long, default_value_t = 0)]
        rows: u32,
        /// Command to run behind the relay
        #[arg(last = true, required = true, num_args = 1.., allow_hyphen_values = true)]
        command: Vec<String>,
    },
    /// Detect the cuts in a rendered file and rebuild an editable timeline
    DetectEdits {
        /// The rendered/edited video to analyze
        file: PathBuf,
        /// Scene-change score in 0..1 (lower = more cuts)
        #[arg(long, default_value_t = 0.4)]
        threshold: f32,
        /// Ignore shots shorter than this (suppresses flashes)
        #[arg(
            long,
            value_name = "TIME",
            default_value = "0.5",
            allow_negative_numbers = true
        )]
        min_shot: String,
        /// Shortest black interval to treat as a gap
        #[arg(
            long,
            value_name = "TIME",
            default_value = "0.1",
            allow_negative_numbers = true
        )]
        black_min: String,
        /// Do not recover black intervals as gaps
        #[arg(long)]
        no_gaps: bool,
        /// Force the frame rate (e.g. 30000/1001, 29.97, 24)
        #[arg(long, value_name = "RATE")]
        fps: Option<String>,
        /// Rebuild video only, dropping the file's audio
        #[arg(long)]
        video_only: bool,
        /// Print the detected cut points; write no project
        #[arg(long)]
        list: bool,
        /// Append the detected clips to an existing project (at the end)
        #[arg(long, conflicts_with = "force")]
        append: bool,
        /// Video track to append to (1-based; default: first video track)
        #[arg(long, value_name = "N", requires = "append")]
        track: Option<usize>,
        /// Overwrite an existing project file
        #[arg(long)]
        force: bool,
    },
    /// Benchmark export presets and report time/fps
    Bench {
        /// Number of runs per preset
        #[arg(long, default_value_t = 1)]
        runs: usize,
        /// Benchmark only this tier
        #[arg(long, value_enum)]
        preset: Option<QualityPreset>,
        /// Number of chunked-export workers (benchmark; default: single)
        #[arg(long)]
        parallel: Option<usize>,
    },
    /// Render the timeline to a file
    Export {
        /// Output file
        #[arg(short, long, value_name = "FILE")]
        output: PathBuf,
        /// Quality tier: preview, balanced, max (default: the sequence's)
        #[arg(long, value_enum)]
        preset: Option<QualityPreset>,
        /// Override the tier's encode engine
        /// (cpu|vaapi|qsv|videotoolbox|x265|svt-av1)
        #[arg(long, value_enum)]
        encoder: Option<EncoderArg>,
        /// Override the tier's quality (0-51, lower = better)
        #[arg(long, value_parser = clap::value_parser!(u8).range(0..=51))]
        crf: Option<u8>,
        /// Override the encoder's own preset (x264 names or SVT-AV1 number)
        #[arg(long)]
        encoder_preset: Option<String>,
        /// Override the hardware bitrate (vaapi/qsv/videotoolbox)
        #[arg(long)]
        bitrate: Option<String>,
        /// Force N chunked-export workers; omit to stay single-worker
        #[arg(long)]
        parallel: Option<usize>,
        /// Explicit static pre-gain in dB (volume + true-peak limiter)
        #[arg(long, value_name = "DB", allow_negative_numbers = true)]
        gain_db: Option<f64>,
        /// Export this sequence instead of the active one
        #[arg(long, value_name = "ID")]
        sequence: Option<u32>,
    },
    /// Durable render jobs on `nile serve` (submit, list, inspect, cancel)
    Job {
        #[command(subcommand)]
        action: JobCmd,
    },
    /// Interactive editor: TUI dashboard + mpv monitor, vim keys
    #[cfg(feature = "tui")]
    Edit {
        /// Open the mpv monitor in a Rex pane above the TUI (macOS + Rex)
        #[arg(long)]
        monitor_pane: bool,
        /// Disable the loopback MPEG-TS playback stream
        #[arg(long)]
        no_stream: bool,
        /// Render the TUI once, print the state and grid, and exit (diagnostics)
        #[arg(long)]
        dump: bool,
        /// Grid size for --dump
        #[arg(long, value_name = "WxH", default_value = "100x30")]
        dump_size: String,
        /// Keys to feed before dumping (`\n` = Enter, `\e` = Esc)
        #[arg(long, value_name = "KEYS", default_value = "")]
        dump_keys: String,
    },

    /// Print the mpv preview URL the monitor plays (the composite), or one track's
    /// with `--track N` (debugging)
    Edl {
        /// Print one track instead of the composite the monitor plays
        /// (1-based)
        #[arg(long)]
        track: Option<usize>,
        /// Print this sequence instead of the active one
        #[arg(long, value_name = "ID")]
        sequence: Option<u32>,
    },

    /// Serve the project over JSON-RPC 2.0 on its Unix socket
    Serve {
        /// Use stdin/stdout instead of the project socket (pipes, tests)
        #[arg(long)]
        stdio: bool,
        /// Skip the per-project session lock (stdio only; for pipes and tests
        /// that own the project directory)
        #[arg(long, requires = "stdio")]
        no_lock: bool,
    },

    /// Expose the project to an agent over Model Context Protocol on stdio
    Mcp,

    /// Show what's inside a media file (streams, codecs, rates)
    Probe {
        /// Media file to inspect
        file: PathBuf,
        /// Print raw ffprobe JSON instead of a summary
        #[arg(long)]
        json: bool,
    },
    /// Cut [in, out) out of a file into a new file
    Trim {
        /// Source file
        input: PathBuf,
        /// Start: seconds ("12.5") or timecode ("0:01:23.500")
        #[arg(long = "in", value_name = "TIME", allow_negative_numbers = true)]
        in_point: String,
        /// End (same formats, exclusive)
        #[arg(long = "out", value_name = "TIME", allow_negative_numbers = true)]
        out_point: String,
        /// Where to write the result
        #[arg(short, long, value_name = "FILE")]
        output: PathBuf,
        /// Encode engine: cpu (libx264), vaapi (Intel GPU), qsv (Quick Sync),
        /// videotoolbox (macOS), x265 (HEVC), svt-av1 (AV1)
        #[arg(long, value_enum, default_value = "cpu")]
        encoder: EncoderArg,
        /// Stream copy: instant + lossless; starts exactly at --in, end lands
        /// within a frame or two of --out (packet boundaries)
        #[arg(long)]
        copy: bool,
        /// x264 quality, 0-51, lower = better [cpu only]
        #[arg(long, default_value_t = 18)]
        crf: u8,
        /// x264 preset: ultrafast..veryslow [cpu only]
        #[arg(long, default_value = "fast")]
        preset: String,
        /// Target bitrate for hardware encoders [vaapi/qsv/videotoolbox]
        #[arg(long, default_value = "8M")]
        bitrate: String,
    },
}

/// CLI spelling of the encoder choices (clap needs ValueEnum to build
/// an argument parser from it).
#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum EncoderArg {
    Cpu,
    Vaapi,
    Qsv,
    #[value(name = "videotoolbox", alias = "vt")]
    VideoToolbox,
    X265,
    #[value(alias = "svtav1")]
    SvtAv1,
}

impl From<EncoderArg> for Encoder {
    fn from(v: EncoderArg) -> Self {
        match v {
            EncoderArg::Cpu => Encoder::Cpu,
            EncoderArg::Vaapi => Encoder::Vaapi,
            EncoderArg::Qsv => Encoder::Qsv,
            EncoderArg::VideoToolbox => Encoder::VideoToolbox,
            EncoderArg::X265 => Encoder::X265,
            EncoderArg::SvtAv1 => Encoder::SvtAv1,
        }
    }
}
