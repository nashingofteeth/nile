//! `course` — the course expert's command-line entrypoint.
//!
//! The argument grammar is intentionally small and hand-rolled: the expert
//! adds no new dependency edge for three subcommands.

mod audio_commands;
mod commands;
mod cv_commands;
mod model_commands;
mod report_command;
mod verify_commands;

use std::path::{Path, PathBuf};

use audio_commands::{
    AudioArgs, AudioCoverageArgs, AudioScanArgs, audio_args, audio_coverage_args, audio_scan_args,
    run_audio, run_audio_coverage, run_audio_scan,
};
use commands::{
    ClassifyMapArgs, MaterialsArgs, MergeHitsArgs, NoteArgs, PickupsArgs, VerifyPlanArgs,
    VerifyScoreArgs, classify_map_args, materials_args, merge_hits_args, note_args,
    pickup_list_args, pickups_args, run_classify_map, run_materials, run_merge_hits, run_note,
    run_pickup_list, run_pickups, run_verify_plan, run_verify_score, verify_plan_args,
    verify_score_args,
};
use course_expert::{
    BuildOptions, CourseError, CourseNile, ProtocolNile, add_transcript, build_inventory,
    resolve_project_root, run_plan,
};
use cv_commands::{VerifyCvArgs, run_verify_cv, verify_cv_args};
use model_commands::{
    MapRunArgs, StepsRunArgs, map_args, run_map_command, run_steps_run, steps_run_args,
};
use report_command::{report_args, run_report};
use verify_commands::{VerifyArgs, run_verify, verify_args};

const USAGE: &str = "\
course — read-only course shoot planner

usage:
  course [--project DIR] inventory [--switcher-log FILE] [--frames DIR]...
  course [--project DIR] plan      [--switcher-log FILE] [--frames DIR]...
  course outline [--note FILE]
  course steps   [--note FILE]
  course excerpts --transcript FILE [--note FILE] [--hits FILE] [--item ID] [--max-chars N]
  course verdicts --item ID --transcript FILE --verdicts FILE [--note FILE]
  course classify --item ID --evidence FILE [--note FILE] [--transcript FILE --verdicts FILE] [--visual FILE]
  course map-prompts --shoot NAME --transcript FILE [--note FILE] [--max-chars N] [--overlap N]
  course merge-hits --shoot NAME --answers FILE [--note FILE] [--duration N] [--cap N] [--signal-cap N]
  course classify-map --shoot NAME --answers FILE [--note FILE] [--duration N] [--cap N] [--signal-cap N] [--visuals FILE] [--transcript FILE --verdicts FILE]
  course verify-plan --coverage FILE [--durations FILE] [--pad N] [--max N]
  course verify-score --frames FILE [--face-cam N] [--work-cams 2,3] [--min-luma N] [--motion-min N]
  course [--project DIR] audio-scan --shoot NAME [--coverage FILE] [--window N]
  course audio-verify --seconds FILE [--takes FILE | --coverage FILE --shoot NAME] [--mean-db N] [--max-db N] [--silent-seconds N] [--duration N]
  course audio-coverage --coverage FILE --verify FILE
  course audio-coverage --shoot NAME --seconds FILE [--takes FILE | --coverage FILE]
  course verify --nile-project FILE --inventory FILE --coverage FILE --out DIR [--verify FILE] [--force] [--pad N] [--max N] [--nile BIN] [--fps RATE] [--width N] [--height N] [--face-cam N] [--work-cams 2,3] [--min-luma N] [--motion-min N] [--python BIN] [--script FILE] [--face-model FILE] [--timeout N]
  course verify-cv --frames-dir DIR [--cam N] [--face-cam N] [--work-cams 2,3] [--min-luma N] [--motion-min N] [--python BIN] [--script FILE] [--face-model FILE] [--sheet FILE] [--timeout N]
  course note --existing FILE --generated FILE [--begin TEXT] [--end TEXT]
  course pickups --coverage FILE [--evidence-prefix TEXT]
  course pickup-list --coverage FILE [--evidence-prefix TEXT]
  course materials --coverage FILE [--verify FILE] [--inventory FILE [--audio FILE]] [--evidence-prefix TEXT] [--generated-at TEXT]
  course report --coverage FILE --out DIR [--verify FILE] [--inventory FILE [--audio FILE]] [--evidence-prefix TEXT] [--generated-at TEXT] [--note FILE]
  course steps-run --coverage FILE --transcript FILE [--note FILE] [--cache DIR] [--miner opencode|fixture] [--fixture FILE] [--model ID] [--timeout N] [--max-chars N] [--concurrency N] [--dry-run] [--no-cache]
  course map --shoot NAME --transcript FILE [--note FILE] [--duration N] [--max-chars N] [--overlap N] [--cap N] [--signal-cap N] [--cache DIR] [--miner opencode|fixture] [--fixture FILE] [--model ID] [--timeout N] [--concurrency N] [--dry-run] [--no-cache]
  course [--project DIR] transcript add --mic 'S1/MIC 1' [--part N] --words FILE
  course [--project DIR] transcript list
  course [--project DIR] transcript get --hash t1-...
";

#[derive(Debug)]
enum Command {
    Inventory(PlanArgs),
    Plan(PlanArgs),
    Outline(OutlineArgs),
    Steps(OutlineArgs),
    Excerpts(ExcerptArgs),
    Verdicts(VerdictArgs),
    Classify(ClassifyArgs),
    MapPrompts(MapPromptArgs),
    MergeHits(MergeHitsArgs),
    ClassifyMap(ClassifyMapArgs),
    VerifyPlan(VerifyPlanArgs),
    VerifyScore(VerifyScoreArgs),
    VerifyCv(VerifyCvArgs),
    Verify(VerifyArgs),
    AudioVerify(AudioArgs),
    AudioCoverage(AudioCoverageArgs),
    AudioScan(AudioScanArgs),
    Note(NoteArgs),
    Pickups(PickupsArgs),
    PickupList(PickupsArgs),
    Materials(MaterialsArgs),
    Report(crate::report_command::ReportArgs),
    Map(MapRunArgs),
    StepsRun(StepsRunArgs),
    Transcript(TranscriptCommand),
    Help,
}

#[derive(Debug, Default)]
struct OutlineArgs {
    note: Option<PathBuf>,
}

#[derive(Debug)]
struct VerdictArgs {
    note: Option<PathBuf>,
    item: String,
    transcript: PathBuf,
    verdicts: PathBuf,
}

#[derive(Debug)]
struct ClassifyArgs {
    note: Option<PathBuf>,
    item: String,
    evidence: PathBuf,
    transcript: Option<PathBuf>,
    verdicts: Option<PathBuf>,
    visual: Option<PathBuf>,
}

#[derive(Debug)]
struct MapPromptArgs {
    note: Option<PathBuf>,
    shoot: String,
    transcript: PathBuf,
    max_chars: usize,
    overlap: usize,
}

#[derive(Debug)]
struct ExcerptArgs {
    note: Option<PathBuf>,
    transcript: PathBuf,
    hits: Option<PathBuf>,
    item: Option<String>,
    max_chars: usize,
}

#[derive(Debug, Default)]
struct PlanArgs {
    switcher_log: Option<PathBuf>,
    frames: Vec<PathBuf>,
}

#[derive(Debug)]
enum TranscriptCommand {
    Add {
        mic: String,
        part: usize,
        words: PathBuf,
    },
    List,
    Get {
        hash: String,
    },
}

struct Parsed {
    project: Option<PathBuf>,
    command: Command,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("course: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), CourseError> {
    let parsed = parse(std::env::args().skip(1))?;
    if matches!(parsed.command, Command::Help) {
        print!("{USAGE}");
        return Ok(());
    }
    if let Command::Outline(args) = &parsed.command {
        let outline = read_outline(args)?;
        print_json(&outline)?;
        return Ok(());
    }
    if let Command::Steps(args) = &parsed.command {
        let outline = read_outline(args)?;
        print_json(&course_expert::step_report(&outline))?;
        return Ok(());
    }
    if let Command::Excerpts(args) = &parsed.command {
        run_excerpts(args)?;
        return Ok(());
    }
    if let Command::Verdicts(args) = &parsed.command {
        run_verdicts(args)?;
        return Ok(());
    }
    if let Command::Classify(args) = &parsed.command {
        run_classify(args)?;
        return Ok(());
    }
    if let Command::MapPrompts(args) = &parsed.command {
        run_map_prompts(args)?;
        return Ok(());
    }
    if let Command::MergeHits(args) = &parsed.command {
        run_merge_hits(args)?;
        return Ok(());
    }
    if let Command::ClassifyMap(args) = &parsed.command {
        run_classify_map(args)?;
        return Ok(());
    }
    if let Command::VerifyPlan(args) = &parsed.command {
        run_verify_plan(args)?;
        return Ok(());
    }
    if let Command::VerifyScore(args) = &parsed.command {
        run_verify_score(args)?;
        return Ok(());
    }
    if let Command::VerifyCv(args) = &parsed.command {
        run_verify_cv(args)?;
        return Ok(());
    }
    if let Command::Verify(args) = &parsed.command {
        run_verify(args)?;
        return Ok(());
    }
    if let Command::AudioVerify(args) = &parsed.command {
        run_audio(args)?;
        return Ok(());
    }
    if let Command::AudioCoverage(args) = &parsed.command {
        run_audio_coverage(args)?;
        return Ok(());
    }
    if let Command::Note(args) = &parsed.command {
        run_note(args)?;
        return Ok(());
    }
    if let Command::Pickups(args) = &parsed.command {
        run_pickups(args)?;
        return Ok(());
    }
    if let Command::PickupList(args) = &parsed.command {
        run_pickup_list(args)?;
        return Ok(());
    }
    if let Command::Materials(args) = &parsed.command {
        run_materials(args)?;
        return Ok(());
    }
    if let Command::Report(args) = &parsed.command {
        run_report(args)?;
        return Ok(());
    }
    if let Command::Map(args) = &parsed.command {
        run_map_command(args)?;
        return Ok(());
    }
    if let Command::StepsRun(args) = &parsed.command {
        run_steps_run(args)?;
        return Ok(());
    }
    let root = resolve_project_root(parsed.project.as_deref().unwrap_or(Path::new(".")))?;
    let manifest = course_expert::manifest()?;
    let mut nile = ProtocolNile::spawn(&root, &manifest)?;
    match parsed.command {
        Command::Inventory(args) => {
            let inventory = build_inventory(&mut nile, &options(args))?;
            print_json(&inventory)?;
        }
        Command::Outline(_)
        | Command::Steps(_)
        | Command::Excerpts(_)
        | Command::Verdicts(_)
        | Command::Classify(_)
        | Command::MapPrompts(_)
        | Command::MergeHits(_)
        | Command::ClassifyMap(_)
        | Command::VerifyPlan(_)
        | Command::Note(_)
        | Command::Pickups(_)
        | Command::PickupList(_)
        | Command::Materials(_)
        | Command::Report(_)
        | Command::Map(_)
        | Command::StepsRun(_)
        | Command::VerifyScore(_)
        | Command::VerifyCv(_)
        | Command::Verify(_)
        | Command::AudioVerify(_)
        | Command::AudioCoverage(_) => {
            unreachable!("project-free commands return before connecting")
        }
        Command::AudioScan(args) => {
            let inventory = build_inventory(&mut nile, &BuildOptions::default())?;
            run_audio_scan(&mut nile, &inventory, &args)?;
        }
        Command::Plan(args) => {
            let plan = run_plan(&mut nile, &manifest, &root, &options(args))?;
            println!(
                "wrote {} artifact(s) under {} ({} pickup(s))",
                plan.refs.len(),
                manifest.state_dir(&root).display(),
                plan.pickups.len()
            );
        }
        Command::Transcript(command) => match command {
            TranscriptCommand::Add { mic, part, words } => {
                let project = nile.project()?;
                let words = course_expert::transcript::read_words(&words)?;
                let hash = add_transcript(&mut nile, &project, &mic, part, words)?;
                println!("{hash}");
            }
            TranscriptCommand::List => print_json(&nile.transcripts()?)?,
            TranscriptCommand::Get { hash } => print_json(&nile.transcript(&hash)?)?,
        },
        Command::Help => unreachable!("help returns before connecting"),
    }
    Ok(())
}

fn options(args: PlanArgs) -> BuildOptions {
    BuildOptions {
        switcher_log: args.switcher_log,
        frames: args.frames,
    }
}

fn parse(args: impl Iterator<Item = String>) -> Result<Parsed, CourseError> {
    let (project, words) = split_project(args.collect())?;
    if words.is_empty() || words[0] == "-h" || words[0] == "--help" || words[0] == "help" {
        return Ok(Parsed {
            project,
            command: Command::Help,
        });
    }
    let command = match words[0].as_str() {
        "inventory" => Command::Inventory(plan_args(&words[1..])?),
        "plan" => Command::Plan(plan_args(&words[1..])?),
        "outline" => Command::Outline(outline_args(&words[1..])?),
        "steps" => Command::Steps(outline_args(&words[1..])?),
        "excerpts" => Command::Excerpts(excerpt_args(&words[1..])?),
        "verdicts" => Command::Verdicts(verdict_args(&words[1..])?),
        "classify" => Command::Classify(classify_args(&words[1..])?),
        "map-prompts" => Command::MapPrompts(map_prompt_args(&words[1..])?),
        "merge-hits" => Command::MergeHits(merge_hits_args(&words[1..])?),
        "classify-map" => Command::ClassifyMap(classify_map_args(&words[1..])?),
        "verify-plan" => Command::VerifyPlan(verify_plan_args(&words[1..])?),
        "verify-score" => Command::VerifyScore(verify_score_args(&words[1..])?),
        "verify-cv" => Command::VerifyCv(verify_cv_args(&words[1..])?),
        "verify" => Command::Verify(verify_args(&words[1..])?),
        "audio-verify" => Command::AudioVerify(audio_args(&words[1..])?),
        "audio-coverage" => Command::AudioCoverage(audio_coverage_args(&words[1..])?),
        "audio-scan" => Command::AudioScan(audio_scan_args(&words[1..])?),
        "note" => Command::Note(note_args(&words[1..])?),
        "pickups" => Command::Pickups(pickups_args(&words[1..])?),
        "pickup-list" => Command::PickupList(pickup_list_args(&words[1..])?),
        "materials" => Command::Materials(materials_args(&words[1..])?),
        "report" => Command::Report(report_args(&words[1..])?),
        "map" => Command::Map(map_args(&words[1..])?),
        "steps-run" => Command::StepsRun(steps_run_args(&words[1..])?),
        "transcript" => Command::Transcript(transcript_args(&words[1..])?),
        other => return Err(usage(format!("unknown command {other:?}"))),
    };
    Ok(Parsed { project, command })
}

/// Pull `--project` out wherever it appears; the rest is the command grammar.
fn split_project(args: Vec<String>) -> Result<(Option<PathBuf>, Vec<String>), CourseError> {
    let mut project = None;
    let mut rest = Vec::new();
    let mut index = 0;
    while index < args.len() {
        if args[index] == "--project" {
            let value = args
                .get(index + 1)
                .ok_or_else(|| usage("--project needs a directory".into()))?;
            project = Some(PathBuf::from(value));
            index += 2;
        } else if let Some(value) = args[index].strip_prefix("--project=") {
            project = Some(PathBuf::from(value));
            index += 1;
        } else {
            rest.push(args[index].clone());
            index += 1;
        }
    }
    Ok((project, rest))
}

fn plan_args(args: &[String]) -> Result<PlanArgs, CourseError> {
    let mut out = PlanArgs::default();
    let mut index = 0;
    while index < args.len() {
        if let Some(value) = take(args, &mut index, "--switcher-log")? {
            out.switcher_log = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--frames")? {
            out.frames.push(PathBuf::from(value));
        } else {
            return Err(usage(format!("unexpected argument {:?}", args[index])));
        }
    }
    Ok(out)
}

fn read_outline(args: &OutlineArgs) -> Result<course_expert::Outline, CourseError> {
    load_outline(args.note.as_deref())
}

pub(crate) fn load_outline(note: Option<&Path>) -> Result<course_expert::Outline, CourseError> {
    match note {
        Some(path) => {
            let text = std::fs::read_to_string(path).map_err(|error| CourseError::Io {
                path: path.to_path_buf(),
                detail: error.to_string(),
            })?;
            Ok(course_expert::parse_outline(
                &text,
                Some(&path.display().to_string()),
            ))
        }
        None => Ok(course_expert::catalog_outline()),
    }
}

pub(crate) fn read_json(path: &Path) -> Result<serde_json::Value, CourseError> {
    let text = std::fs::read_to_string(path).map_err(|error| CourseError::io(path, error))?;
    serde_json::from_str(&text).map_err(|error| CourseError::json(path, error))
}

fn excerpt_args(args: &[String]) -> Result<ExcerptArgs, CourseError> {
    let mut out = ExcerptArgs {
        note: None,
        transcript: PathBuf::new(),
        hits: None,
        item: None,
        max_chars: 24_000,
    };
    let mut transcript = None;
    let mut index = 0;
    while index < args.len() {
        if let Some(value) = take(args, &mut index, "--note")? {
            out.note = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--transcript")? {
            transcript = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--hits")? {
            out.hits = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--item")? {
            out.item = Some(value);
        } else if let Some(value) = take(args, &mut index, "--max-chars")? {
            out.max_chars = value
                .parse()
                .map_err(|_| usage(format!("--max-chars expects a number, got {value:?}")))?;
        } else {
            return Err(usage(format!("unexpected argument {:?}", args[index])));
        }
    }
    out.transcript = transcript.ok_or_else(|| usage("excerpts needs --transcript FILE".into()))?;
    Ok(out)
}

fn verdict_args(args: &[String]) -> Result<VerdictArgs, CourseError> {
    let mut note = None;
    let mut item = None;
    let mut transcript = None;
    let mut verdicts = None;
    let mut index = 0;
    while index < args.len() {
        if let Some(value) = take(args, &mut index, "--note")? {
            note = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--item")? {
            item = Some(value);
        } else if let Some(value) = take(args, &mut index, "--transcript")? {
            transcript = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--verdicts")? {
            verdicts = Some(PathBuf::from(value));
        } else {
            return Err(usage(format!("unexpected argument {:?}", args[index])));
        }
    }
    Ok(VerdictArgs {
        note,
        item: item.ok_or_else(|| usage("verdicts needs --item ID".into()))?,
        transcript: transcript.ok_or_else(|| usage("verdicts needs --transcript FILE".into()))?,
        verdicts: verdicts.ok_or_else(|| usage("verdicts needs --verdicts FILE".into()))?,
    })
}

fn map_prompt_args(args: &[String]) -> Result<MapPromptArgs, CourseError> {
    let mut note = None;
    let mut shoot = None;
    let mut transcript = None;
    let mut max_chars = 9_000;
    let mut overlap = 2;
    let mut index = 0;
    while index < args.len() {
        if let Some(value) = take(args, &mut index, "--note")? {
            note = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--shoot")? {
            shoot = Some(value);
        } else if let Some(value) = take(args, &mut index, "--transcript")? {
            transcript = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--max-chars")? {
            max_chars = value
                .parse()
                .map_err(|_| usage(format!("--max-chars expects a number, got {value:?}")))?;
        } else if let Some(value) = take(args, &mut index, "--overlap")? {
            overlap = value
                .parse()
                .map_err(|_| usage(format!("--overlap expects a number, got {value:?}")))?;
        } else {
            return Err(usage(format!("unexpected argument {:?}", args[index])));
        }
    }
    Ok(MapPromptArgs {
        note,
        shoot: shoot.ok_or_else(|| usage("map-prompts needs --shoot NAME".into()))?,
        transcript: transcript
            .ok_or_else(|| usage("map-prompts needs --transcript FILE".into()))?,
        max_chars,
        overlap,
    })
}

fn run_map_prompts(args: &MapPromptArgs) -> Result<(), CourseError> {
    let note = load_outline(args.note.as_deref())?;
    let transcript = read_transcript(&args.transcript)?;
    let lines = transcript.get(&args.shoot).ok_or_else(|| {
        CourseError::Invalid(format!("shoot {:?} is not in the transcript", args.shoot))
    })?;
    let split = course_expert::chunk_transcript(lines, args.max_chars, args.overlap);
    let count = split.len();
    let chunks: Vec<serde_json::Value> = split
        .iter()
        .map(|chunk| {
            serde_json::json!({
                "index": chunk.index,
                "startIdx": chunk.start_idx,
                "endIdx": chunk.end_idx,
                "start": chunk.start,
                "end": chunk.end,
                "chars": chunk.chars,
                "prompt": course_expert::build_map_prompt(
                    &note.items,
                    chunk,
                    count,
                    &args.shoot,
                ),
            })
        })
        .collect();
    print_json(&serde_json::json!({ "shoot": args.shoot, "chunks": chunks }))
}

fn classify_args(args: &[String]) -> Result<ClassifyArgs, CourseError> {
    let mut note = None;
    let mut item = None;
    let mut evidence = None;
    let mut transcript = None;
    let mut verdicts = None;
    let mut visual = None;
    let mut index = 0;
    while index < args.len() {
        if let Some(value) = take(args, &mut index, "--note")? {
            note = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--item")? {
            item = Some(value);
        } else if let Some(value) = take(args, &mut index, "--evidence")? {
            evidence = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--transcript")? {
            transcript = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--verdicts")? {
            verdicts = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--visual")? {
            visual = Some(PathBuf::from(value));
        } else {
            return Err(usage(format!("unexpected argument {:?}", args[index])));
        }
    }
    if verdicts.is_some() != transcript.is_some() {
        return Err(usage(
            "classify needs --transcript FILE together with --verdicts FILE".into(),
        ));
    }
    Ok(ClassifyArgs {
        note,
        item: item.ok_or_else(|| usage("classify needs --item ID".into()))?,
        evidence: evidence.ok_or_else(|| usage("classify needs --evidence FILE".into()))?,
        transcript,
        verdicts,
        visual,
    })
}

fn run_classify(args: &ClassifyArgs) -> Result<(), CourseError> {
    let note = load_outline(args.note.as_deref())?;
    let item = note
        .items
        .iter()
        .find(|item| item.id == args.item)
        .ok_or_else(|| CourseError::Invalid(format!("outline item {:?} not found", args.item)))?;
    let value = read_json(&args.evidence)?;
    let candidate = if value.get(&item.id).is_some() {
        value.get(&item.id).cloned().unwrap_or_default()
    } else if let Some(candidate) = value.get("items").and_then(|items| items.get(&item.id)) {
        candidate.clone()
    } else {
        value
    };
    let evidence: course_expert::Evidence = serde_json::from_value(candidate)
        .map_err(|error| CourseError::json(&args.evidence, error))?;
    let mut classification = course_expert::classify_transcript(item, &evidence);
    if let (Some(transcript), Some(verdicts)) = (&args.transcript, &args.verdicts) {
        let transcript = read_transcript(transcript)?;
        let raw = read_verdicts(verdicts)?;
        let steps = course_expert::steps_for(item);
        let sanitized = course_expert::sanitize_steps(&raw, &steps, &transcript);
        classification = course_expert::apply_steps(classification, &sanitized);
    }
    if let Some(path) = &args.visual {
        let visual: course_expert::Visual = serde_json::from_value(read_json(path)?)
            .map_err(|error| CourseError::json(path, error))?;
        classification = course_expert::apply_visual(classification, Some(visual));
    }
    print_json(&serde_json::json!({
        "item": item.id,
        "classification": classification,
    }))
}

pub(crate) fn read_transcript(
    path: &Path,
) -> Result<std::collections::BTreeMap<String, Vec<course_expert::TranscriptLine>>, CourseError> {
    serde_json::from_value(read_json(path)?).map_err(|error| CourseError::json(path, error))
}

fn read_verdicts(path: &Path) -> Result<Vec<course_expert::RawVerdict>, CourseError> {
    let value = read_json(path)?;
    let list = if value.is_array() {
        value
    } else {
        match value.get("steps") {
            Some(serde_json::Value::Array(_)) => value.get("steps").cloned().unwrap_or_default(),
            _ => serde_json::Value::Array(Vec::new()),
        }
    };
    // clipgen coerces each element through `v?.step`, so a null or scalar
    // element is ignored rather than aborting the whole answer.
    let items = match list {
        serde_json::Value::Array(items) => items
            .into_iter()
            .filter(serde_json::Value::is_object)
            .collect(),
        _ => Vec::new(),
    };
    serde_json::from_value(serde_json::Value::Array(items))
        .map_err(|error| CourseError::json(path, error))
}

fn run_verdicts(args: &VerdictArgs) -> Result<(), CourseError> {
    let note = load_outline(args.note.as_deref())?;
    let item = note
        .items
        .iter()
        .find(|item| item.id == args.item)
        .ok_or_else(|| CourseError::Invalid(format!("outline item {:?} not found", args.item)))?;
    let transcript = read_transcript(&args.transcript)?;
    let raw = read_verdicts(&args.verdicts)?;
    let steps = course_expert::steps_for(item);
    let verdicts = course_expert::sanitize_steps(&raw, &steps, &transcript);
    let result = course_expert::classify_steps(&verdicts);
    print_json(&serde_json::json!({
        "item": item.id,
        "verdicts": verdicts,
        "result": result,
    }))
}

fn run_excerpts(args: &ExcerptArgs) -> Result<(), CourseError> {
    let note = load_outline(args.note.as_deref())?;
    let transcript = read_transcript(&args.transcript)?;
    let hits: Vec<course_expert::Hit> = match &args.hits {
        Some(path) => {
            let text =
                std::fs::read_to_string(path).map_err(|error| CourseError::io(path, error))?;
            serde_json::from_str(&text).map_err(|error| CourseError::json(path, error))?
        }
        None => Vec::new(),
    };
    let items: Vec<_> = note
        .items
        .iter()
        .filter(|item| args.item.as_ref().is_none_or(|id| item.id == *id))
        .collect();
    if items.is_empty() {
        return Err(CourseError::Invalid(match &args.item {
            Some(id) => format!("outline item {id:?} not found"),
            None => "the outline has no items".into(),
        }));
    }
    let options = course_expert::ExcerptOptions {
        max_chars: args.max_chars,
        ..course_expert::ExcerptOptions::default()
    };
    let mut out = Vec::new();
    for item in items {
        let steps = course_expert::steps_for(item);
        let item_hits: Vec<course_expert::Hit> = hits
            .iter()
            .filter(|hit| hit.item.as_ref().is_none_or(|id| id == &item.id))
            .cloned()
            .collect();
        let excerpts = course_expert::build_excerpts(&item_hits, &steps, &transcript, options);
        let scope = course_expert::scope_for(item);
        let prompt =
            course_expert::build_step_prompt(item, &steps, &excerpts.text, scope.as_deref());
        out.push(serde_json::json!({
            "id": item.id,
            "scope": scope,
            "excerpts": excerpts,
            "prompt": prompt,
        }));
    }
    print_json(&out)
}

fn outline_args(args: &[String]) -> Result<OutlineArgs, CourseError> {
    let mut out = OutlineArgs::default();
    let mut index = 0;
    while index < args.len() {
        if let Some(value) = take(args, &mut index, "--note")? {
            out.note = Some(PathBuf::from(value));
        } else {
            return Err(usage(format!("unexpected argument {:?}", args[index])));
        }
    }
    Ok(out)
}

fn transcript_args(args: &[String]) -> Result<TranscriptCommand, CourseError> {
    let Some(command) = args.first() else {
        return Err(usage("transcript needs add, list or get".into()));
    };
    match command.as_str() {
        "list" if args.len() == 1 => Ok(TranscriptCommand::List),
        "add" => {
            let mut mic = None;
            let mut part = 1usize;
            let mut words = None;
            let mut index = 1;
            while index < args.len() {
                if let Some(value) = take(args, &mut index, "--mic")? {
                    mic = Some(value);
                } else if let Some(value) = take(args, &mut index, "--part")? {
                    part = value
                        .parse()
                        .map_err(|_| usage(format!("--part expects a number, got {value:?}")))?;
                } else if let Some(value) = take(args, &mut index, "--words")? {
                    words = Some(PathBuf::from(value));
                } else {
                    return Err(usage(format!("unexpected argument {:?}", args[index])));
                }
            }
            Ok(TranscriptCommand::Add {
                mic: mic.ok_or_else(|| usage("transcript add needs --mic".into()))?,
                part,
                words: words.ok_or_else(|| usage("transcript add needs --words".into()))?,
            })
        }
        "get" => {
            let mut hash = None;
            let mut index = 1;
            while index < args.len() {
                if let Some(value) = take(args, &mut index, "--hash")? {
                    hash = Some(value);
                } else {
                    return Err(usage(format!("unexpected argument {:?}", args[index])));
                }
            }
            Ok(TranscriptCommand::Get {
                hash: hash.ok_or_else(|| usage("transcript get needs --hash".into()))?,
            })
        }
        other => Err(usage(format!("unknown transcript command {other:?}"))),
    }
}

/// Read `--name value` or `--name=value`, advancing `index` past the value.
pub(crate) fn take(
    args: &[String],
    index: &mut usize,
    name: &str,
) -> Result<Option<String>, CourseError> {
    let arg = &args[*index];
    if arg == name {
        let value = args
            .get(*index + 1)
            .ok_or_else(|| usage(format!("{name} needs a value")))?;
        *index += 2;
        Ok(Some(value.clone()))
    } else if let Some(value) = arg.strip_prefix(&format!("{name}=")) {
        *index += 1;
        Ok(Some(value.to_string()))
    } else {
        Ok(None)
    }
}

pub(crate) fn usage(message: String) -> CourseError {
    CourseError::Invalid(format!("{message}\n\n{USAGE}"))
}

pub(crate) fn print_json<T: serde::Serialize>(value: &T) -> Result<(), CourseError> {
    let text = serde_json::to_string_pretty(value).map_err(|error| CourseError::Json {
        path: "stdout".into(),
        detail: error.to_string(),
    })?;
    println!("{text}");
    Ok(())
}
