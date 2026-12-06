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
}

#[derive(clap::Args)]
pub(crate) struct DeliverablesCommand {
    #[command(flatten)]
    pub(crate) session: Session,
    /// Workspace-relative collection directory
    #[arg(long, value_name = "PATH")]
    pub(crate) out: Option<PathBuf>,
    /// Remove stale `.mp4` files from the collection directory
    #[arg(long)]
    pub(crate) prune: bool,
}

#[derive(clap::Args)]
pub(crate) struct Session {
    /// Project directory (it must contain nile.json or .nile/config.json)
    #[arg(long, value_name = "DIR")]
    pub(crate) project: PathBuf,
    /// Expert manifest
    #[arg(long, value_name = "FILE", default_value = "experts/clip/expert.json")]
    pub(crate) manifest: PathBuf,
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
    #[arg(
        long,
        default_value = "2,3",
        value_name = "C1,C2",
        requires = "per_cam"
    )]
    pub(crate) work_cams: String,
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
    /// Show-level seats map from `clipgen subjects` (otherwise derived from `--frames`)
    #[arg(long, value_name = "FILE")]
    pub(crate) subjects: Option<PathBuf>,
    /// `directives.json` distilled from feedback, for the live judge
    #[arg(long, value_name = "FILE")]
    pub(crate) directives: Option<PathBuf>,
    /// Camera pins, avoid notes, window trims, cut-offs, crop nudges and anchors (`corrections.json`)
    #[arg(long, value_name = "FILE")]
    pub(crate) corrections: Option<PathBuf>,
    /// Prepared contact-sheet image for a live `opencode` judge
    #[arg(
        long,
        value_name = "FILE",
        requires = "angles",
        conflicts_with = "angle_fixture"
    )]
    pub(crate) judge_sheet: Option<PathBuf>,
    /// Binary for the live judge (`opencode` by default)
    #[arg(long, value_name = "PATH", default_value = "opencode")]
    pub(crate) judge_bin: PathBuf,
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
