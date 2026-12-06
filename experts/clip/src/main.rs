//! `clipgen`: plan, propose, seed and deliver the clip expert's slice.

use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::{Parser, Subcommand};

mod audit_command;
mod cli_args;
use cli_args::{
    Common, DeliverablesCommand, SelectCommand, Session, SpeakersCommand, SubjectsCommand,
};
use clip_expert::{
    Constraints, Corrections, DEFAULT_PROMPT, DirectivesFile, FixtureMiner, FixtureReviewer,
    JudgeOptions, Miner, OpencodeMiner, OpencodeReviewer, Reviewer, SelectOptions, SelectRequest,
    Selection, SelectionSource, TranscriptFixture, collect_notes, corrections_from_cases,
    distill_directives, drop_case_sources, drop_rule_sources, live_annotation_keys,
    load_directives, merge_corrections, merge_rules, merge_selected_corrections, parse_hands,
    parse_pins, pick_transcript, read_corrections, read_frames, read_turns, retire_removed_cases,
    score_samples, select_words, set_case_states, speaker_side_map, status, subjects_from_frames,
    sync_cases, unresolved_categories,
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
    /// Build a show-level seats/work map from per-frame CV samples
    Subjects(SubjectsCommand),
    /// Build a show-level speaker-to-side map from diarization and face activity
    Speakers(SpeakersCommand),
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
    /// Print a read-only summary of intents, deliverables, corrections and cases
    Status {
        #[command(flatten)]
        session: Session,
    },
    /// Audit a plan's entry/exit words, crop windows and seat framing
    Audit(cli_args::AuditCommand),
    /// List delivered renders, optionally collect them into a clean folder
    Deliverables(DeliverablesCommand),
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
            let hands = parse_hands(&hands)?;
            let frames = read_frames(&frames)?;
            let report = score_samples(&frames, hands);
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Command::Speakers(SpeakersCommand {
            frames,
            turns,
            speaker_pin,
        }) => {
            let pins = parse_pins(&speaker_pin)?;
            let frames = read_frames(&frames)?;
            let turns = read_turns(&turns)?;
            let map = speaker_side_map(&turns, &frames, &pins);
            println!("{}", serde_json::to_string_pretty(&map)?);
        }
        Command::Subjects(SubjectsCommand {
            frames,
            face_cam,
            hands,
        }) => {
            if face_cam == 0 {
                return Err(clip_expert::Error::Invalid(
                    "--face-cam expects a non-zero camera".into(),
                )
                .into());
            }
            let hands = parse_hands(&hands)?;
            let frames = read_frames(&frames)?;
            let subjects = subjects_from_frames(&frames, face_cam, hands);
            println!("{}", serde_json::to_string_pretty(&subjects)?);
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
        Command::Feedback {
            session,
            sequence,
            dismiss,
            reopen,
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
            let notes = collect_notes(&project, sequence);
            let live = live_annotation_keys(&project, sequence);
            let mut summary = sync_cases(context.cases(), &notes)?;
            summary.retired = retire_removed_cases(context.cases(), sequence, &live)?;
            (summary.dismissed, summary.reopened) =
                set_case_states(context.cases(), &dismiss, &reopen)?;
            println!("{}", serde_json::to_string_pretty(&summary)?);
        }
        Command::Directives {
            session,
            sequence,
            output,
            write,
            replace,
            case,
            drop_case,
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
            let cases = choose_cases(context.cases().list()?, &case)?;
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
            let dropped = drop_rule_sources(&mut file, &case_set(&drop_case));
            let mut report = serde_json::json!({
                "unresolved": unresolved,
                "dropped": dropped,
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
            case,
            drop_case,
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
            let cases = choose_cases(context.cases().list()?, &case)?;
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
            if case.is_empty() {
                merge_corrections(&mut corrections, fresh);
            } else {
                merge_selected_corrections(&mut corrections, fresh, &case_set(&case));
            }
            let dropped = drop_case_sources(&mut corrections, &case_set(&drop_case));
            let mut report = serde_json::json!({
                "corrections": corrections,
                "dropped": dropped,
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
        Command::Status { session } => {
            let mut context = open(&session)?;
            println!("{}", serde_json::to_string_pretty(&status(&mut context)?)?);
        }
        Command::Audit(command) => audit_command::run(&command)?,
        Command::Deliverables(DeliverablesCommand {
            session,
            out,
            prune,
        }) => {
            let mut context = open(&session)?;
            let report = clip_expert::deliverables(&mut context, out.as_deref(), prune)?;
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

/// Keep only the selected case ids; an empty selection keeps every case.
fn choose_cases(
    cases: Vec<nle_expert_kit::Case>,
    selected: &[String],
) -> Result<Vec<nle_expert_kit::Case>, clip_expert::Error> {
    if selected.is_empty() {
        return Ok(cases);
    }
    let wanted: std::collections::BTreeSet<&str> = selected.iter().map(String::as_str).collect();
    let known: std::collections::BTreeSet<&str> =
        cases.iter().map(|case| case.id.as_str()).collect();
    if let Some(missing) = selected.iter().find(|id| !known.contains(id.as_str())) {
        return Err(clip_expert::Error::Invalid(format!(
            "case {missing:?} is not in the registry"
        )));
    }
    Ok(cases
        .into_iter()
        .filter(|case| wanted.contains(case.id.as_str()))
        .collect())
}

fn case_set(ids: &[String]) -> std::collections::BTreeSet<String> {
    ids.iter().cloned().collect()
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
    if (common.per_cam.is_some() || (common.frames.is_some() && common.turns.is_none()))
        && common.angle_fixture.is_none()
        && common.judge_sheet.is_none()
    {
        return Err(clip_expert::Error::Invalid(
            "--per-cam/--frames need --angle-fixture or --judge-sheet (or --frames with --turns)"
                .into(),
        )
        .into());
    }
    if common.turns.is_some() && common.frames.is_none() {
        return Err(clip_expert::Error::Invalid(
            "--turns needs --frames for mouth-activity samples".into(),
        )
        .into());
    }
    if (!common.speaker_pin.is_empty() || common.subjects.is_some()) && common.turns.is_none() {
        return Err(
            clip_expert::Error::Invalid("--speaker-pin/--subjects need --turns".into()).into(),
        );
    }
    options.per_cam = common.per_cam.clone();
    options.frames = common.frames.clone();
    options.face_cam = common.face_cam;
    options.turns = common.turns.clone();
    options.speaker_pins = parse_pins(&common.speaker_pin)?;
    options.subjects = common.subjects.clone();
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
