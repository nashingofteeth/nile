use std::path::PathBuf;

#[derive(clap::Args)]
pub(crate) struct SelectCommand {
    #[command(flatten)]
    pub(crate) session: Session,
    /// Editorial goal for the miner
    #[arg(long, value_name = "TEXT")]
    pub(crate) prompt: Option<String>,
    /// Keep at most this many candidates
    #[arg(long, default_value_t = 5)]
    pub(crate) max_clips: usize,
    /// Shortest complete clip to aim for
    #[arg(long, value_name = "TIME")]
    pub(crate) min_dur: Option<String>,
    /// Longest single clip before padding
    #[arg(long, value_name = "TIME")]
    pub(crate) max_dur: Option<String>,
    /// Silent head/tail added to each clip
    #[arg(long, value_name = "TIME")]
    pub(crate) pad: Option<String>,
    /// Characters per transcript chunk
    #[arg(long, default_value_t = 10_000)]
    pub(crate) chunk_size: usize,
    /// Characters shared by adjacent chunks
    #[arg(long, default_value_t = 600)]
    pub(crate) chunk_overlap: usize,
    /// `directives.json` distilled from feedback
    #[arg(long, value_name = "FILE")]
    pub(crate) directives: Option<PathBuf>,
    /// `opencode` or `fixture`
    #[arg(long, default_value = "opencode")]
    pub(crate) miner: String,
    /// Recorded replies for `--miner fixture`
    #[arg(long, value_name = "FILE")]
    pub(crate) miner_fixture: Option<PathBuf>,
    /// Provider/model passed to `opencode run`
    #[arg(long, value_name = "MODEL")]
    pub(crate) model: Option<String>,
    /// Deadline for one chunk
    #[arg(long, default_value_t = 240)]
    pub(crate) miner_timeout: u64,
    /// `auto`, `opencode`, `fixture` or `off` (auto = off for a fixture miner)
    #[arg(long, default_value = "auto")]
    pub(crate) reviewer: String,
    /// Recorded ranking for `--reviewer fixture`
    #[arg(long, value_name = "FILE")]
    pub(crate) reviewer_fixture: Option<PathBuf>,
    /// Provider/model for the reviewer (defaults to `--model`)
    #[arg(long, value_name = "MODEL")]
    pub(crate) reviewer_model: Option<String>,
    /// Deadline for the review
    #[arg(long, default_value_t = 240)]
    pub(crate) reviewer_timeout: u64,
    /// Do not join non-contiguous moments
    #[arg(long)]
    pub(crate) no_composite: bool,
    /// Split internal pauses of 1.5 s or more out of selected windows
    #[arg(long, conflicts_with = "no_composite")]
    pub(crate) drop_pauses: bool,
    /// Ignore cached chunk replies
    #[arg(long)]
    pub(crate) no_cache: bool,
    /// Pooled asset whose transcript to mine (file name)
    #[arg(long, value_name = "NAME")]
    pub(crate) asset: Option<String>,
    /// Selection path relative to the expert workspace
    #[arg(long, value_name = "PATH")]
    pub(crate) output: Option<PathBuf>,
}

#[derive(clap::Args)]
pub(crate) struct SubjectsCommand {
    /// Per-frame CV rows (`cam`, `t`, `part`, `faces`, `vivid`)
    #[arg(long, value_name = "FILE")]
    pub(crate) frames: PathBuf,
    /// Face camera sampled for seats
    #[arg(long, default_value_t = 1)]
    pub(crate) face_cam: u32,
    /// Hands cameras, as C1,C2
    #[arg(long, default_value = "2,3", value_name = "C1,C2")]
    pub(crate) hands: String,
}

#[derive(clap::Args)]
pub(crate) struct SpeakersCommand {
    /// Per-frame CV rows (`cam`, `t`, `faces[].x/mar`)
    #[arg(long, value_name = "FILE")]
    pub(crate) frames: PathBuf,
    /// Diarized turns (JSON array or JSONL)
    #[arg(long, value_name = "FILE")]
    pub(crate) turns: PathBuf,
    /// Pin a speaker's side (`SPEAKER=left|right|off`), repeatable
    #[arg(long, value_name = "SPEAKER=SIDE")]
    pub(crate) speaker_pin: Vec<String>,
}

#[derive(clap::Args)]
pub(crate) struct CvCommand {
    #[command(flatten)]
    pub(crate) session: Session,
    /// Pooled video asset (matched by file name)
    #[arg(long, value_name = "NAME")]
    pub(crate) asset: String,
    /// Source start (seconds or timecode; default 0)
    #[arg(long, value_name = "TIME", default_value = "0")]
    pub(crate) start: String,
    /// Source window length (default: from --start to the asset's end)
    #[arg(long, value_name = "TIME")]
    pub(crate) duration: Option<String>,
    /// Sampling rate (default 2)
    #[arg(long, value_name = "RATE", default_value = "2")]
    pub(crate) fps: String,
    /// Per-frame JSON, relative to the expert workspace
    #[arg(long, value_name = "PATH")]
    pub(crate) out: PathBuf,
    /// Optional contact sheet, relative to the expert workspace
    #[arg(long, value_name = "PATH")]
    pub(crate) sheet: Option<PathBuf>,
    /// Camera number stamped on each row (`--work-cam` is an alias)
    #[arg(
        long,
        visible_alias = "work-cam",
        default_value_t = 1,
        value_name = "N"
    )]
    pub(crate) cam: u32,
    /// Sample width in pixels
    #[arg(long, default_value_t = 320)]
    pub(crate) width: u32,
    /// Sample height in pixels
    #[arg(long, default_value_t = 180)]
    pub(crate) height: u32,
    /// ONNX face model for `visual_cv.py`
    #[arg(long, value_name = "FILE")]
    pub(crate) face_model: Option<PathBuf>,
    /// ONNX landmark model for mouth activity
    #[arg(long, value_name = "FILE")]
    pub(crate) landmark_model: Option<PathBuf>,
    /// Python interpreter (default: $CLIPGEN_PYTHON, else python3)
    #[arg(long, value_name = "BIN")]
    pub(crate) python: Option<PathBuf>,
    /// `visual_cv.py` (default: $CLIPGEN_CV_SCRIPT, else the repo sidecar)
    #[arg(long, value_name = "FILE")]
    pub(crate) cv_script: Option<PathBuf>,
    /// `nile` binary for frames/sheet (default: $NILE_BIN, else nile)
    #[arg(long, value_name = "BIN")]
    pub(crate) nile: Option<PathBuf>,
    /// Deadline for each child process, in seconds
    #[arg(long, default_value_t = 900)]
    pub(crate) timeout: u64,
    /// Keep the PPM frames at this workspace-relative path
    #[arg(long, value_name = "PATH")]
    pub(crate) frames_dir: Option<PathBuf>,
    /// Keep the PPM frames under `cv/frames`
    #[arg(long)]
    pub(crate) keep_frames: bool,
    /// Accept luma/motion rows when the sidecar reports no face detector
    #[arg(long)]
    pub(crate) allow_no_faces: bool,
    /// Subject-box product hash; adds `subject` rows at the sampled times
    #[arg(long, value_name = "HASH")]
    pub(crate) crop_analysis: Option<String>,
}

#[derive(clap::Args)]
pub(crate) struct AuditCommand {
    /// Plan JSON printed by `clipgen plan`
    #[arg(long, value_name = "FILE")]
    pub(crate) plan: PathBuf,
    /// Words JSON (`w`/`text`, `start`, `end`)
    #[arg(long, value_name = "FILE")]
    pub(crate) words: Option<PathBuf>,
    /// Show seats map from `clipgen subjects`
    #[arg(long, value_name = "FILE")]
    pub(crate) subjects: Option<PathBuf>,
    /// Face camera for the seat check
    #[arg(long, default_value_t = 1)]
    pub(crate) face_cam: u32,
    /// Rendered clip to probe (duplicate frames, pumping, source diff)
    #[arg(long, value_name = "FILE")]
    pub(crate) rendered: Option<PathBuf>,
    /// Source file compared against the rendered clip
    #[arg(long, value_name = "FILE")]
    pub(crate) source: Option<PathBuf>,
    /// Source time matching the rendered clip's first frame
    #[arg(long, value_name = "TIME")]
    pub(crate) source_start: Option<String>,
    /// Project passed to `nile frames --file`
    #[arg(long, value_name = "FILE", default_value = "nile.json")]
    pub(crate) project: PathBuf,
    /// `nile` binary used for sampling
    #[arg(long, value_name = "PATH", default_value = "nile")]
    pub(crate) nile: PathBuf,
    /// Sampling rate for the media probes
    #[arg(long, default_value_t = 4.0)]
    pub(crate) probe_fps: f64,
}

#[derive(clap::Args, Clone)]
pub(crate) struct Session {
    /// Project directory (it must contain nile.json or .nile/config.json)
    #[arg(long, value_name = "DIR")]
    pub(crate) project: PathBuf,
    /// Expert manifest (default: beside the binary, NILE_EXPERT_MANIFEST, or repo fallback)
    #[arg(long, value_name = "FILE")]
    pub(crate) manifest: Option<PathBuf>,
}

#[derive(clap::Args)]
pub(crate) struct CertifyCommand {
    #[command(flatten)]
    pub(crate) common: Common,
    /// Acceptance prompt/label recorded in the run and report
    #[arg(long, value_name = "TEXT")]
    pub(crate) prompt: Option<String>,
}

#[derive(clap::Args)]
pub(crate) struct Common {
    #[command(flatten)]
    pub(crate) session: Session,
    /// Longest gap inside one transcript run (fallback only)
    #[arg(long, value_name = "TIME")]
    pub(crate) max_gap: Option<String>,
    /// Longest candidate window before padding (fallback only)
    #[arg(long, value_name = "TIME")]
    pub(crate) max_span: Option<String>,
    /// Silent head/tail around the chosen words (fallback only)
    #[arg(long, value_name = "TIME")]
    pub(crate) padding: Option<String>,
    /// Ignore a mined selection and use the deterministic picker
    #[arg(long, conflicts_with = "selection")]
    pub(crate) no_selection: bool,
    /// Selection path relative to the expert workspace
    #[arg(long, value_name = "PATH")]
    pub(crate) selection: Option<PathBuf>,
    /// Subject-box product (`a1-...`) for a keyed crop
    #[arg(long, value_name = "HASH")]
    pub(crate) crop_analysis: Option<String>,
    /// Follow the work with the 9:16 crop: the face camera cuts on turns, the work cameras slide (`--frames`)
    #[arg(long, requires = "frames")]
    pub(crate) crop_motion: bool,
    /// Split a long overhead hold into close-up / overhead / close-up
    #[arg(long)]
    pub(crate) overhead_split: bool,
    /// Pick the work camera with the largest material area per span
    #[arg(long)]
    pub(crate) material_view: bool,
    /// JSON camera decisions to apply after the judge, before crop planning
    #[arg(long, value_name = "FILE")]
    pub(crate) camera_decisions: Option<PathBuf>,
    /// Crop signal: material (worker lock) or motion (centroid)
    #[arg(
        long,
        value_name = "SIGNAL",
        default_value = "material",
        requires = "crop_motion"
    )]
    pub(crate) crop_target: String,
    /// Cut between cameras in the media group
    #[arg(long)]
    pub(crate) angles: bool,
    /// Longest hold on one camera before a cut
    #[arg(long, value_name = "TIME", default_value = "8")]
    pub(crate) angle_hold: String,
    /// Judge reply fixture for --angles (`best_cam`/`spans`)
    #[arg(long, value_name = "FILE", requires = "angles")]
    pub(crate) angle_fixture: Option<PathBuf>,
    /// CV per-camera scores for the judge/variety pass
    #[arg(long, value_name = "FILE")]
    pub(crate) per_cam: Option<PathBuf>,
    /// Work cameras for the variety backstop, as C1,C2
    #[arg(long, default_value = "2,3", value_name = "C1,C2")]
    pub(crate) work_cams: String,
    /// Cameras the angle judge may name, as C1,C2,... (default: every CAM group)
    #[arg(long, value_name = "C1,C2,...", requires = "angles")]
    pub(crate) judge_cams: Option<String>,
    /// Per-frame CV rows for the brightness/work/gaze/cut-in backstops
    #[arg(long, value_name = "FILE")]
    pub(crate) frames: Option<PathBuf>,
    /// Face camera for the gaze backstop (default 1)
    #[arg(long, default_value_t = 1)]
    pub(crate) face_cam: u32,
    /// Diarized turns for the speaker-to-side map and speaker-aware crop
    #[arg(long, value_name = "FILE")]
    pub(crate) turns: Option<PathBuf>,
    /// Pin a speaker's side for the crop (`SPEAKER=left|right|off`), repeatable
    #[arg(long, value_name = "SPEAKER=SIDE")]
    pub(crate) speaker_pin: Vec<String>,
    /// Show-level speaker-to-side map from `clipgen speakers` (otherwise derived from `--frames`)
    #[arg(long, value_name = "FILE")]
    pub(crate) speakers: Option<PathBuf>,
    /// Show-level seats map from `clipgen subjects` (otherwise derived from `--frames`)
    #[arg(long, value_name = "FILE")]
    pub(crate) subjects: Option<PathBuf>,
    /// `directives.json` distilled from feedback, for the live judge
    #[arg(long, value_name = "FILE")]
    pub(crate) directives: Option<PathBuf>,
    /// Camera pins, avoid notes, window trims, cut-offs, crop nudges and anchors (`corrections.json`)
    #[arg(long, value_name = "FILE")]
    pub(crate) corrections: Option<PathBuf>,
    /// Prepared contact sheet for a live `opencode` judge; repeat once per
    /// composite moment (or once for a single-span pick)
    #[arg(
        long,
        value_name = "FILE",
        requires = "angles",
        conflicts_with = "angle_fixture"
    )]
    pub(crate) judge_sheet: Vec<PathBuf>,
    /// Binary for the live judge (`opencode` by default)
    #[arg(long, value_name = "PATH", default_value = "opencode")]
    pub(crate) judge_bin: PathBuf,
    /// Live judge samples per plan; the medoid camera plan wins
    #[arg(long, default_value_t = 1, value_name = "N")]
    pub(crate) judge_samples: u32,
    /// Contact-sheet columns prepared for the live judge (default 3)
    #[arg(long, default_value_t = 3, value_name = "N")]
    pub(crate) judge_columns: u32,
    /// Provider/model for the live judge
    #[arg(
        long,
        value_name = "MODEL",
        default_value = "opencode-go/deepseek-v4.1-flash"
    )]
    pub(crate) judge_model: String,
    /// Agent passed to `opencode run`
    #[arg(long, value_name = "AGENT", default_value = "general")]
    pub(crate) judge_agent: String,
    /// Deadline for the live judge, in seconds
    #[arg(long, default_value_t = 480, value_name = "SECS")]
    pub(crate) judge_timeout: u64,
}

#[derive(clap::Args)]
pub(crate) struct RunCommand {
    #[command(flatten)]
    pub(crate) common: Common,
    /// Editorial instruction for mining candidates; omit to use existing selection/picker
    #[arg(long, value_name = "TEXT")]
    pub(crate) prompt: Option<String>,
    /// Propose the intents and stop without applying them
    #[arg(long)]
    pub(crate) propose_only: bool,
    /// Keep at most this many mined candidates when --prompt runs the miner
    #[arg(long, default_value_t = 5)]
    pub(crate) max_clips: usize,
    /// Miner when --prompt runs: opencode or fixture
    #[arg(long, default_value = "opencode")]
    pub(crate) miner: String,
    /// Recorded replies for `--miner fixture`
    #[arg(long, value_name = "FILE")]
    pub(crate) miner_fixture: Option<PathBuf>,
}

impl SelectCommand {
    /// Defaults for `clipgen run --prompt`: mine up to `max_clips` with the
    /// chosen miner, review automatically, and write the default selection.
    pub(crate) fn for_run(
        session: &Session,
        prompt: String,
        max_clips: usize,
        miner: String,
        miner_fixture: Option<PathBuf>,
    ) -> Self {
        Self {
            session: session.clone(),
            prompt: Some(prompt),
            max_clips,
            min_dur: None,
            max_dur: None,
            pad: None,
            chunk_size: 10_000,
            chunk_overlap: 600,
            directives: None,
            miner,
            miner_fixture,
            model: None,
            miner_timeout: 240,
            reviewer: "auto".into(),
            reviewer_fixture: None,
            reviewer_model: None,
            reviewer_timeout: 240,
            no_composite: false,
            drop_pauses: false,
            no_cache: false,
            asset: None,
            output: None,
        }
    }
}

#[derive(clap::Subcommand)]
#[allow(clippy::large_enum_variant)] // parsed once at startup; one fat subcommand is fine
pub(crate) enum Command {
    /// Score framing from per-frame CV samples of a rendered clip
    Verify {
        /// Per-frame CV rows (`cam`, `t`, `faces`, `vivid`/`subject`)
        #[arg(long, value_name = "FILE")]
        frames: PathBuf,
        /// Hands cameras, as C1,C2
        #[arg(long, default_value = "2,3", value_name = "C1,C2")]
        hands: String,
    },
    /// Build a show-level seats/work map from per-frame CV samples
    Subjects(SubjectsCommand),
    /// Build a show-level speaker-to-side map from diarization and face activity
    Speakers(SpeakersCommand),
    /// Sample one pooled video window into the per-frame CV rows plan reads
    Cv(CvCommand),
    /// Select a candidate and print the plan without proposing it
    Plan(Common),
    /// Select a candidate and propose the kit intent
    Propose(Common),
    /// Store a checked-in transcript fixture through analysis.add
    Seed {
        #[command(flatten)]
        session: Session,
        /// Transcript fixture JSON (asset file name + timed words)
        #[arg(long, value_name = "FILE", conflicts_with = "jsonl")]
        transcript: Option<PathBuf>,
        /// clipgen `transcript.jsonl` (show-level lines with words)
        #[arg(long, value_name = "FILE")]
        jsonl: Option<PathBuf>,
        /// Pooled asset the JSONL times belong to (required with --jsonl)
        #[arg(long, value_name = "NAME", requires = "jsonl")]
        asset: Option<String>,
    },
    /// Mine candidates from a stored transcript with a model or a fixture
    Select(SelectCommand),
    /// Turn note/marker annotations into feedback cases
    Feedback {
        #[command(flatten)]
        session: Session,
        /// Sequence id (default: the active sequence)
        #[arg(long)]
        sequence: Option<u32>,
        /// Dismiss a case id, keeping it out of directives/corrections
        #[arg(long, value_name = "CASE")]
        dismiss: Vec<String>,
        /// Reopen a dismissed case id
        #[arg(long, value_name = "CASE")]
        reopen: Vec<String>,
    },
    /// Distil feedback cases into directives for the next select/plan
    Directives {
        #[command(flatten)]
        session: Session,
        /// Sequence id (default: the active sequence)
        #[arg(long)]
        sequence: Option<u32>,
        /// Output path relative to the expert workspace
        #[arg(long, value_name = "PATH", default_value = "directives.json")]
        output: PathBuf,
        /// Write the file; without it, print a dry run
        #[arg(long)]
        write: bool,
        /// Replace the file instead of merging its rules
        #[arg(long)]
        replace: bool,
        /// Distil only these case ids (repeatable; default all)
        #[arg(long, value_name = "CASE")]
        case: Vec<String>,
        /// Drop these case ids' provenance from the file's rules
        #[arg(long, value_name = "CASE")]
        drop_case: Vec<String>,
    },
    /// Turn notes into camera pins, avoid rules, window trims, cut-offs, crop nudges and anchors
    Corrections {
        #[command(flatten)]
        session: Session,
        /// Sequence id (default: the active sequence)
        #[arg(long)]
        sequence: Option<u32>,
        /// Output path relative to the expert workspace
        #[arg(long, value_name = "PATH", default_value = "corrections.json")]
        output: PathBuf,
        /// Face camera used for speaker-hold notes
        #[arg(long, default_value_t = 1)]
        face_cam: u32,
        /// Write the file; without it, print a dry run
        #[arg(long)]
        write: bool,
        /// Replace the file instead of merging its entries
        #[arg(long)]
        replace: bool,
        /// Distil only these case ids (repeatable; default all)
        #[arg(long, value_name = "CASE")]
        case: Vec<String>,
        /// Drop these case ids' provenance from the file's entries
        #[arg(long, value_name = "CASE")]
        drop_case: Vec<String>,
    },
    /// Print a read-only summary of runs, intents, corrections and cases
    Status {
        #[command(flatten)]
        session: Session,
    },
    /// Print a read-only project, media, transcript and selection summary
    Inspect {
        #[command(flatten)]
        session: Session,
    },
    /// Run inspect -> propose -> review evidence -> apply -> record and print the certification report
    Certify(CertifyCommand),
    /// Audit a plan's entry/exit words, crop windows and seat framing
    Audit(AuditCommand),
    /// Plan and apply every selected clip as derived sequences in one run
    Run(RunCommand),
    /// Validate and print a sidecar per-camera score document
    VisualScore {
        /// JSON file with `{"per_cam":…}` or a bare camera map
        #[arg(long, value_name = "FILE")]
        per_cam: PathBuf,
    },
}
