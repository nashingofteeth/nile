//! `clipgen`: plan, propose, seed and deliver the clip expert's slice.

use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::{Parser, Subcommand};
use clip_expert::{
    Constraints, Corrections, DEFAULT_PROMPT, DirectivesFile, FixtureMiner, FixtureReviewer,
    JudgeOptions, Miner, OpencodeMiner, OpencodeReviewer, Reviewer, SelectOptions, SelectRequest,
    Selection, SelectionSource, TranscriptFixture, collect_notes, corrections_from_cases,
    distill_directives, live_annotation_keys, load_directives, merge_corrections, merge_rules,
    pick_transcript, read_corrections, read_frames, retire_removed_cases, score_samples,
    select_words, sync_cases, unresolved_categories,
};
use nle_core::analysis::Transcript;
use nle_core::{Seconds, parse_time};
use nle_expert_kit::{ArtifactStore, ExpertContext, Manifest};

#[derive(Parser)]
#[command(
    name = "clipgen",
    version,
    about = "social-clip selection and delivery expert"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)] // parsed once at startup; one fat subcommand is fine
enum Command {
    /// Score framing from per-frame CV samples of a rendered clip
    Verify {
        /// Per-frame CV rows (`cam`, `t`, `faces`, `vivid`/`subject`)
        #[arg(long, value_name = "FILE")]
        frames: PathBuf,
        /// Hands cameras, as C1,C2
        #[arg(long, default_value = "2,3", value_name = "C1,C2")]
        hands: String,
    },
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
    },
    /// Apply an approved intent, export it, check it, and write the report
    Deliver {
        #[command(flatten)]
        session: Session,
        /// The intent id from `clipgen propose`
        #[arg(long)]
        intent: u64,
        /// Output path relative to the expert workspace
        #[arg(long, value_name = "PATH")]
        output: Option<PathBuf>,
        /// Seconds to wait for the render job
        #[arg(long, default_value_t = 300)]
        timeout: u64,
    },
    /// Validate and print a sidecar per-camera score document
    VisualScore {
        /// JSON file with `{"per_cam":…}` or a bare camera map
        #[arg(long, value_name = "FILE")]
        per_cam: PathBuf,
    },
}

#[derive(clap::Args)]
struct SelectCommand {
    #[command(flatten)]
    session: Session,
    /// Editorial goal for the miner
    #[arg(long, value_name = "TEXT")]
    prompt: Option<String>,
    /// Keep at most this many candidates
    #[arg(long, default_value_t = 5)]
    max_clips: usize,
    /// Shortest complete clip to aim for
    #[arg(long, value_name = "TIME")]
    min_dur: Option<String>,
    /// Longest single clip before padding
    #[arg(long, value_name = "TIME")]
    max_dur: Option<String>,
    /// Silent head/tail added to each clip
    #[arg(long, value_name = "TIME")]
    pad: Option<String>,
    /// Characters per transcript chunk
    #[arg(long, default_value_t = 10_000)]
    chunk_size: usize,
    /// Characters shared by adjacent chunks
    #[arg(long, default_value_t = 600)]
    chunk_overlap: usize,
    /// `directives.json` distilled from feedback
    #[arg(long, value_name = "FILE")]
    directives: Option<PathBuf>,
    /// `opencode` or `fixture`
    #[arg(long, default_value = "opencode")]
    miner: String,
    /// Recorded replies for `--miner fixture`
    #[arg(long, value_name = "FILE")]
    miner_fixture: Option<PathBuf>,
    /// Provider/model passed to `opencode run`
    #[arg(long, value_name = "MODEL")]
    model: Option<String>,
    /// Deadline for one chunk
    #[arg(long, default_value_t = 240)]
    miner_timeout: u64,
    /// `auto`, `opencode`, `fixture` or `off` (auto = off for a fixture miner)
    #[arg(long, default_value = "auto")]
    reviewer: String,
    /// Recorded ranking for `--reviewer fixture`
    #[arg(long, value_name = "FILE")]
    reviewer_fixture: Option<PathBuf>,
    /// Provider/model for the reviewer (defaults to `--model`)
    #[arg(long, value_name = "MODEL")]
    reviewer_model: Option<String>,
    /// Deadline for the review
    #[arg(long, default_value_t = 240)]
    reviewer_timeout: u64,
    /// Do not join non-contiguous moments
    #[arg(long)]
    no_composite: bool,
    /// Ignore cached chunk replies
    #[arg(long)]
    no_cache: bool,
    /// Pooled asset whose transcript to mine (file name)
    #[arg(long, value_name = "NAME")]
    asset: Option<String>,
    /// Selection path relative to the expert workspace
    #[arg(long, value_name = "PATH")]
    output: Option<PathBuf>,
}

#[derive(clap::Args)]
struct Session {
    /// Project directory (it must contain nile.json or .nile/config.json)
    #[arg(long, value_name = "DIR")]
    project: PathBuf,
    /// Expert manifest
    #[arg(long, value_name = "FILE", default_value = "experts/clip/expert.json")]
    manifest: PathBuf,
}

#[derive(clap::Args)]
struct Common {
    #[command(flatten)]
    session: Session,
    /// Longest gap inside one transcript run (fallback only)
    #[arg(long, value_name = "TIME")]
    max_gap: Option<String>,
    /// Longest candidate window before padding (fallback only)
    #[arg(long, value_name = "TIME")]
    max_span: Option<String>,
    /// Silent head/tail around the chosen words (fallback only)
    #[arg(long, value_name = "TIME")]
    padding: Option<String>,
    /// Ignore a mined selection and use the deterministic picker
    #[arg(long, conflicts_with = "selection")]
    no_selection: bool,
    /// Selection path relative to the expert workspace
    #[arg(long, value_name = "PATH")]
    selection: Option<PathBuf>,
    /// Subject-box product (`a1-...`) for a keyed crop
    #[arg(long, value_name = "HASH")]
    crop_analysis: Option<String>,
    /// Cut between cameras in the media group
    #[arg(long)]
    angles: bool,
    /// Longest hold on one camera before a cut
    #[arg(long, value_name = "TIME", default_value = "8")]
    angle_hold: String,
    /// Judge reply fixture for --angles (`best_cam`/`spans`)
    #[arg(long, value_name = "FILE", requires = "angles")]
    angle_fixture: Option<PathBuf>,
    /// CV per-camera scores for the judge/variety pass
    #[arg(long, value_name = "FILE")]
    per_cam: Option<PathBuf>,
    /// Work cameras for the variety backstop, as C1,C2
    #[arg(
        long,
        default_value = "2,3",
        value_name = "C1,C2",
        requires = "per_cam"
    )]
    work_cams: String,
    /// Per-frame CV rows for the brightness/work/gaze/cut-in backstops
    #[arg(long, value_name = "FILE")]
    frames: Option<PathBuf>,
    /// Face camera for the gaze backstop (default 1)
    #[arg(long, default_value_t = 1)]
    face_cam: u32,
    /// `directives.json` distilled from feedback, for the live judge
    #[arg(long, value_name = "FILE")]
    directives: Option<PathBuf>,
    /// Camera pins, avoid notes, window trims, cut-offs, crop nudges and anchors (`corrections.json`)
    #[arg(long, value_name = "FILE")]
    corrections: Option<PathBuf>,
    /// Prepared contact-sheet image for a live `opencode` judge
    #[arg(
        long,
        value_name = "FILE",
        requires = "angles",
        conflicts_with = "angle_fixture"
    )]
    judge_sheet: Option<PathBuf>,
    /// Binary for the live judge (`opencode` by default)
    #[arg(long, value_name = "PATH", default_value = "opencode")]
    judge_bin: PathBuf,
    /// Provider/model for the live judge
    #[arg(
        long,
        value_name = "MODEL",
        default_value = "opencode-go/deepseek-v4.1-flash"
    )]
    judge_model: String,
    /// Agent passed to `opencode run`
    #[arg(long, value_name = "AGENT", default_value = "general")]
    judge_agent: String,
    /// Deadline for the live judge, in seconds
    #[arg(long, default_value_t = 480, value_name = "SECS")]
    judge_timeout: u64,
}

fn main() {
    // `Termination` for `Result` prints the error with `Debug` (`NoBaseRate`).
    // A CLI failure must show the human-facing `Display` message instead.
    if let Err(error) = run() {
        eprintln!("Error: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    match cli.command {
        Command::Verify { frames, hands } => {
            let hands: Vec<u32> = hands
                .split(',')
                .map(|value| value.trim().parse::<u32>())
                .collect::<Result<_, _>>()
                .map_err(|_| {
                    clip_expert::Error::Invalid("--hands expects two whole camera numbers".into())
                })?;
            if hands.len() != 2 || hands[0] == 0 || hands[1] == 0 || hands[0] == hands[1] {
                return Err(clip_expert::Error::Invalid(
                    "--hands expects two distinct non-zero cameras".into(),
                )
                .into());
            }
            let frames = read_frames(&frames)?;
            let report = score_samples(&frames, [hands[0], hands[1]]);
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Command::Plan(common) => {
            let options = options(&common)?;
            let mut context = open(&common.session)?;
            let plan = clip_expert::plan(&mut context, &options)?;
            println!("{}", serde_json::to_string_pretty(&plan)?);
        }
        Command::Propose(common) => {
            let options = options(&common)?;
            let mut context = open(&common.session)?;
            let proposal = clip_expert::propose(&mut context, &options)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "intent": proposal.intent,
                    "plan": proposal.plan,
                }))?
            );
        }
        Command::Seed {
            session,
            transcript,
            jsonl,
            asset,
        } => {
            let fixture = match (transcript, jsonl) {
                (Some(path), None) => TranscriptFixture::load(&path)?,
                (None, Some(path)) => {
                    let asset = asset.ok_or_else(|| {
                        clip_expert::Error::Invalid("--jsonl needs --asset NAME".into())
                    })?;
                    TranscriptFixture::from_jsonl(asset, &path)?
                }
                _ => {
                    return Err(clip_expert::Error::Invalid(
                        "pass exactly one of --transcript or --jsonl".into(),
                    )
                    .into());
                }
            };
            let mut context = open(&session)?;
            let result = clip_expert::seed_transcript(&mut context, &fixture)?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::Select(command) => run_select(command)?,
        Command::Feedback { session, sequence } => {
            let mut context = open(&session)?;
            let project = context.show()?;
            let sequence =
                sequence.or_else(|| (!project.sequences.is_empty()).then(|| project.active_id()));
            if let Some(sequence) = sequence
                && project.sequence(sequence).is_none()
            {
                return Err(
                    clip_expert::Error::Invalid(format!("sequence #{sequence} not found")).into(),
                );
            }
            let notes = collect_notes(&project, sequence);
            let live = live_annotation_keys(&project, sequence);
            let mut summary = sync_cases(context.cases(), &notes)?;
            summary.retired = retire_removed_cases(context.cases(), sequence, &live)?;
            println!("{}", serde_json::to_string_pretty(&summary)?);
        }
        Command::Directives {
            session,
            sequence,
            output,
            write,
            replace,
        } => {
            let mut context = open(&session)?;
            let project = context.show()?;
            let sequence =
                sequence.or_else(|| (!project.sequences.is_empty()).then(|| project.active_id()));
            if let Some(sequence) = sequence
                && project.sequence(sequence).is_none()
            {
                return Err(
                    clip_expert::Error::Invalid(format!("sequence #{sequence} not found")).into(),
                );
            }
            relative_output(&output)
                .map_err(|error| -> Box<dyn std::error::Error> { Box::new(error) })?;
            let cases = context.cases().list()?;
            let rules = distill_directives(&cases, sequence);
            let unresolved = unresolved_categories(&cases, sequence);
            // One workspace file serves every sequence, so a write merges by
            // kind or text instead of wiping the other sequences' rules.
            let path = context.artifacts().root().join(&output);
            let exists = std::fs::symlink_metadata(&path).is_ok();
            let mut file = if replace || !exists {
                DirectivesFile::default()
            } else {
                // Read through the store: a symlinked target must not feed the
                // dry run and then fail the write.
                let bytes = context.artifacts().read(&output)?;
                serde_json::from_slice(&bytes).map_err(|error| clip_expert::Error::Json {
                    path: output.clone(),
                    detail: error.to_string(),
                })?
            };
            merge_rules(&mut file, rules);
            let mut report = serde_json::json!({
                "unresolved": unresolved,
                "written": write,
                "replaced": replace,
                "output": output,
            });
            if write {
                let bytes = serde_json::to_vec_pretty(&file)?;
                let artifact = context.artifacts().put("directives", &output, &bytes)?;
                report["artifact"] = serde_json::json!(artifact.path);
                report["hash"] = serde_json::json!(artifact.hash);
            }
            report["rules"] = serde_json::json!(file.rules);
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Command::Corrections {
            session,
            sequence,
            output,
            face_cam,
            write,
            replace,
        } => {
            let mut context = open(&session)?;
            let project = context.show()?;
            let sequence =
                sequence.or_else(|| (!project.sequences.is_empty()).then(|| project.active_id()));
            if let Some(sequence) = sequence
                && project.sequence(sequence).is_none()
            {
                return Err(
                    clip_expert::Error::Invalid(format!("sequence #{sequence} not found")).into(),
                );
            }
            relative_output(&output)
                .map_err(|error| -> Box<dyn std::error::Error> { Box::new(error) })?;
            let cases = context.cases().list()?;
            let fresh = corrections_from_cases(&project, sequence, &cases, face_cam);
            // One workspace file serves every sequence; a write regenerates
            // the written sequence's pins unless the caller drops everything.
            let path = context.artifacts().root().join(&output);
            let exists = std::fs::symlink_metadata(&path).is_ok();
            let mut corrections = if replace || !exists {
                Corrections::default()
            } else {
                let bytes = context.artifacts().read(&output)?;
                serde_json::from_slice(&bytes).map_err(|error| clip_expert::Error::Json {
                    path: output.clone(),
                    detail: error.to_string(),
                })?
            };
            merge_corrections(&mut corrections, fresh);
            let mut report = serde_json::json!({
                "corrections": corrections,
                "written": write,
                "replaced": replace,
                "output": output,
            });
            if write {
                let bytes = serde_json::to_vec_pretty(&corrections)?;
                let artifact = context.artifacts().put("corrections", &output, &bytes)?;
                report["artifact"] = serde_json::json!(artifact.path);
                report["hash"] = serde_json::json!(artifact.hash);
            }
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Command::Deliver {
            session,
            intent,
            output,
            timeout,
        } => {
            let mut context = open(&session)?;
            let delivery =
                clip_expert::deliver(&mut context, intent, output, Duration::from_secs(timeout))?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "artifact": delivery.artifact,
                    "report": delivery.report,
                }))?
            );
        }
        Command::VisualScore { per_cam } => {
            let per_cam = clip_expert::read_per_cam(&per_cam)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({"per_cam": per_cam}))?
            );
        }
    }
    Ok(())
}

fn open(session: &Session) -> Result<ExpertContext, Box<dyn std::error::Error>> {
    let manifest = Manifest::load(&session.manifest)?;
    Ok(ExpertContext::spawn_stdio(manifest, &session.project)?)
}

fn absolute_sheet(path: &Path) -> Result<PathBuf, std::io::Error> {
    // The child runs in the project dir; the caller's relative sheet must not
    // start pointing at the project by accident.
    std::path::absolute(path)
}

fn judge_program(path: &Path) -> Result<PathBuf, std::io::Error> {
    // A bare name (`opencode`) is a PATH lookup; a path-like argument resolves
    // against the caller's cwd, not the project dir the child runs in.
    if path.components().count() > 1 {
        std::path::absolute(path)
    } else {
        Ok(path.to_path_buf())
    }
}

/// Resolve `--directives`: an explicit path as given when it exists, else the
/// workspace copy; with no flag, auto-load the workspace `directives.json`.
fn workspace_file(
    session: &Session,
    path: Option<&Path>,
    default_name: &str,
) -> Result<Option<PathBuf>, Box<dyn std::error::Error>> {
    let manifest = Manifest::load(&session.manifest)?;
    let workspace = manifest.state_dir(&session.project);
    Ok(match path {
        None => {
            let default = workspace.join(default_name);
            default.exists().then_some(default)
        }
        Some(path) if path.is_absolute() => Some(path.to_path_buf()),
        Some(path) => {
            let in_workspace = workspace.join(path);
            if path.exists() {
                Some(path.to_path_buf())
            } else if in_workspace.exists() {
                Some(in_workspace)
            } else {
                Some(path.to_path_buf())
            }
        }
    })
}

fn directives_path(
    session: &Session,
    path: Option<&Path>,
) -> Result<Option<PathBuf>, Box<dyn std::error::Error>> {
    workspace_file(session, path, "directives.json")
}

fn corrections_path(
    session: &Session,
    path: Option<&Path>,
) -> Result<Option<PathBuf>, Box<dyn std::error::Error>> {
    workspace_file(session, path, "corrections.json")
}

/// Refuse an output that would leave the expert workspace before a dry run
/// claims it is usable.
fn relative_output(path: &Path) -> Result<(), clip_expert::Error> {
    if path.as_os_str().is_empty()
        || path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err(clip_expert::Error::OutsideWorkspace(path.to_path_buf()));
    }
    Ok(())
}

fn options(common: &Common) -> Result<SelectOptions, Box<dyn std::error::Error>> {
    let mut options = SelectOptions::default();
    if let Some(value) = &common.max_gap {
        options.max_gap = time(value)?;
    }
    if let Some(value) = &common.max_span {
        options.max_span = time(value)?;
    }
    if let Some(value) = &common.padding {
        options.padding = time(value)?;
    }
    options.use_selection = !common.no_selection;
    options.selection_path = common.selection.clone();
    options.crop_analysis = common.crop_analysis.clone();
    options.angles = common.angles;
    options.angle_hold = time(&common.angle_hold)?;
    options.angle_fixture = common.angle_fixture.clone();
    if let Some(sheet) = &common.judge_sheet {
        options.judge = Some(JudgeOptions {
            // The child runs in the project directory, so resolve these against
            // the caller's cwd before the cwd changes under them.
            sheet: absolute_sheet(sheet)?,
            model: common.judge_model.clone(),
            bin: judge_program(&common.judge_bin)?,
            agent: common.judge_agent.clone(),
            dir: common.session.project.clone(),
            timeout: Duration::from_secs(common.judge_timeout),
        });
    }
    options.directives = load_directives(
        directives_path(&common.session, common.directives.as_deref())?.as_deref(),
    )?;
    options.corrections = match corrections_path(&common.session, common.corrections.as_deref())? {
        Some(path) => Some(read_corrections(&path)?),
        None => None,
    };
    if (common.per_cam.is_some() || common.frames.is_some())
        && common.angle_fixture.is_none()
        && common.judge_sheet.is_none()
    {
        return Err(clip_expert::Error::Invalid(
            "--per-cam/--frames need --angle-fixture or --judge-sheet".into(),
        )
        .into());
    }
    options.per_cam = common.per_cam.clone();
    options.frames = common.frames.clone();
    options.face_cam = common.face_cam;
    let cams: Vec<u32> = common
        .work_cams
        .split(',')
        .map(|value| value.trim().parse::<u32>())
        .collect::<Result<_, _>>()
        .map_err(|_| {
            clip_expert::Error::Invalid(format!(
                "--work-cams expects two whole numbers, got {:?}",
                common.work_cams
            ))
        })?;
    if cams.len() != 2 || cams[0] == 0 || cams[1] == 0 || cams[0] == cams[1] {
        return Err(clip_expert::Error::Invalid(format!(
            "--work-cams expects two distinct non-zero cameras, got {:?}",
            common.work_cams
        ))
        .into());
    }
    options.work_cams = [cams[0], cams[1]];
    Ok(options)
}

fn time(value: &str) -> Result<Seconds, clip_expert::Error> {
    parse_time(value).map_err(|error| clip_expert::Error::Invalid(error.to_string()))
}

fn run_select(command: SelectCommand) -> Result<(), Box<dyn std::error::Error>> {
    if command.chunk_size == 0 || command.chunk_overlap >= command.chunk_size {
        return Err(clip_expert::Error::Invalid(
            "--chunk-overlap must be smaller than the non-zero --chunk-size".into(),
        )
        .into());
    }
    let mut context = open(&command.session)?;
    let project = context.show()?;
    let transcripts = context.transcripts()?;
    let transcript = resolve_transcript(&project, &transcripts, command.asset.as_deref())?;
    let mut constraints = Constraints {
        max_clips: command.max_clips,
        composite: !command.no_composite,
        ..Constraints::default()
    };
    if let Some(value) = &command.min_dur {
        constraints.min_dur = time(value)?;
    }
    if let Some(value) = &command.max_dur {
        constraints.max_dur = time(value)?;
    }
    if let Some(value) = &command.pad {
        constraints.pad = time(value)?;
    }
    let request = SelectRequest {
        prompt: command
            .prompt
            .clone()
            .unwrap_or_else(|| DEFAULT_PROMPT.into()),
        constraints,
        directives: load_directives(
            directives_path(&command.session, command.directives.as_deref())?.as_deref(),
        )?,
        chunk_size: command.chunk_size,
        chunk_overlap: command.chunk_overlap,
        miner_label: miner_label(&command),
        reviewer_label: reviewer_label(&command),
        use_cache: !command.no_cache,
    };

    let asset = project
        .media
        .iter()
        .find(|asset| asset.id == transcript.asset)
        .ok_or_else(|| clip_expert::Error::MissingAsset(format!("#{}", transcript.asset)))?;
    let asset_name = asset
        .path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or_else(|| clip_expert::Error::MissingAsset(asset.path.display().to_string()))?;
    let asset_path = if asset.path.is_absolute() {
        asset.path.clone()
    } else {
        context.project_root().join(&asset.path)
    };
    let metadata = std::fs::metadata(&asset_path).ok();
    let source = SelectionSource {
        asset: asset.id,
        asset_name,
        asset_duration: asset.duration(),
        asset_bytes: metadata.as_ref().map(|metadata| metadata.len()),
        asset_modified_ms: metadata
            .and_then(|metadata| metadata.modified().ok())
            .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|elapsed| elapsed.as_millis() as u64),
        transcript_hash: transcript.hash(),
    };
    let artifacts = context.artifacts().clone();
    let mut miner = build_miner(&command)?;
    let mut reviewer = build_reviewer(&command)?;
    let selection = {
        let reviewer = reviewer
            .as_mut()
            .map(|reviewer| reviewer as &mut dyn Reviewer);
        select_words(
            &source,
            &transcript.words,
            &request,
            &mut *miner,
            reviewer,
            Some(&artifacts),
        )?
    };
    let path = command
        .output
        .clone()
        .unwrap_or_else(|| PathBuf::from("selections/selection.json"));
    write_selection(&artifacts, &path, &selection)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "path": artifacts.root().join(&path).display().to_string(),
            "selection": selection,
        }))?
    );
    Ok(())
}

fn build_miner(command: &SelectCommand) -> Result<Box<dyn Miner>, Box<dyn std::error::Error>> {
    match command.miner.as_str() {
        "opencode" => Ok(Box::new(OpencodeMiner::new(
            command.model.clone(),
            Duration::from_secs(command.miner_timeout),
        ))),
        "fixture" => {
            let path = command.miner_fixture.as_ref().ok_or_else(|| {
                clip_expert::Error::Invalid("--miner fixture needs --miner-fixture FILE".into())
            })?;
            Ok(Box::new(FixtureMiner::load(path)?))
        }
        other => Err(clip_expert::Error::Invalid(format!(
            "--miner must be opencode or fixture (got {other:?})"
        ))
        .into()),
    }
}

enum ReviewerChoice {
    Opencode(OpencodeReviewer),
    Fixture(FixtureReviewer),
}

impl Reviewer for ReviewerChoice {
    fn review(
        &mut self,
        request: &clip_expert::ReviewRequest,
    ) -> Result<clip_expert::ReviewReply, clip_expert::Error> {
        match self {
            Self::Opencode(reviewer) => reviewer.review(request),
            Self::Fixture(reviewer) => reviewer.review(request),
        }
    }
}

fn build_reviewer(
    command: &SelectCommand,
) -> Result<Option<ReviewerChoice>, Box<dyn std::error::Error>> {
    match command.reviewer.as_str() {
        "off" => Ok(None),
        "auto" if command.miner == "fixture" => Ok(None),
        "auto" | "opencode" => Ok(Some(ReviewerChoice::Opencode(OpencodeReviewer::new(
            command
                .reviewer_model
                .clone()
                .or_else(|| command.model.clone()),
            Duration::from_secs(command.reviewer_timeout),
        )))),
        "fixture" => {
            let path = command.reviewer_fixture.as_ref().ok_or_else(|| {
                clip_expert::Error::Invalid(
                    "--reviewer fixture needs --reviewer-fixture FILE".into(),
                )
            })?;
            Ok(Some(ReviewerChoice::Fixture(FixtureReviewer::load(path)?)))
        }
        other => Err(clip_expert::Error::Invalid(format!(
            "--reviewer must be opencode, fixture or off (got {other:?})"
        ))
        .into()),
    }
}

fn reviewer_label(command: &SelectCommand) -> String {
    match command.reviewer.as_str() {
        "off" => "off".into(),
        "auto" if command.miner == "fixture" => "off".into(),
        "fixture" => format!(
            "fixture:{}",
            command
                .reviewer_fixture
                .as_deref()
                .map(|path| path.display().to_string())
                .unwrap_or_default()
        ),
        _ => format!(
            "opencode:{}",
            command
                .reviewer_model
                .as_deref()
                .or(command.model.as_deref())
                .unwrap_or("configured")
        ),
    }
}

fn miner_label(command: &SelectCommand) -> String {
    match command.miner.as_str() {
        "fixture" => format!(
            "fixture:{}",
            command
                .miner_fixture
                .as_deref()
                .map(|path| path.display().to_string())
                .unwrap_or_default()
        ),
        _ => format!(
            "opencode:{}",
            command.model.as_deref().unwrap_or("configured")
        ),
    }
}

fn resolve_transcript<'a>(
    project: &nle_core::Project,
    transcripts: &'a [Transcript],
    wanted: Option<&str>,
) -> Result<&'a Transcript, clip_expert::Error> {
    if let Some(name) = wanted {
        let wanted = Path::new(name).file_name();
        let asset = project
            .media
            .iter()
            .find(|asset| asset.path.file_name() == wanted)
            .ok_or_else(|| clip_expert::Error::MissingAsset(name.to_string()))?;
        return transcripts
            .iter()
            .find(|transcript| transcript.asset == asset.id)
            .ok_or(clip_expert::Error::NoTranscript);
    }
    pick_transcript(transcripts).ok_or(clip_expert::Error::NoTranscript)
}

fn write_selection(
    artifacts: &ArtifactStore,
    path: &Path,
    selection: &Selection,
) -> Result<(), clip_expert::Error> {
    // Preserve the previous file, like the reference: a fresh mining run must
    // not silently erase human review state from the last selection.
    match artifacts.read(path) {
        Ok(previous) => {
            let backup = path.with_file_name("selection.previous.json");
            artifacts.put("previous selection", &backup, &previous)?;
        }
        Err(error) => {
            // Only "absent" means there is nothing to back up; a permission or
            // symlink failure must surface, not be retried by the later put.
            let full = artifacts.root().join(path);
            match std::fs::metadata(&full) {
                Ok(_) => return Err(error.into()),
                Err(meta) if meta.kind() == std::io::ErrorKind::NotFound => {}
                Err(meta) => {
                    return Err(clip_expert::Error::Io {
                        path: full,
                        detail: meta.to_string(),
                    });
                }
            }
        }
    }
    let bytes = serde_json::to_vec_pretty(selection).map_err(|error| {
        clip_expert::Error::Invalid(format!("serializing the selection: {error}"))
    })?;
    artifacts.put("selection", path, &bytes)?;
    Ok(())
}

#[cfg(test)]
#[path = "main_tests.rs"]
mod tests;
