//! `course` — the course expert's command-line entrypoint.
//!
//! The argument grammar is intentionally small and hand-rolled: the expert
//! adds no new dependency edge for three subcommands.

use std::path::{Path, PathBuf};

use course_expert::{
    BuildOptions, CourseError, CourseNile, ProtocolNile, add_transcript, build_inventory,
    resolve_project_root, run_plan,
};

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
struct MergeHitsArgs {
    note: Option<PathBuf>,
    shoot: String,
    answers: PathBuf,
    duration: Option<f64>,
    cap: usize,
    signal_cap: usize,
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
        | Command::MergeHits(_) => {
            unreachable!(
                "outline/steps/excerpts/verdicts/classify/map-prompts/merge-hits return before connecting"
            )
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

fn load_outline(note: Option<&Path>) -> Result<course_expert::Outline, CourseError> {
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

fn read_json(path: &Path) -> Result<serde_json::Value, CourseError> {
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

fn merge_hits_args(args: &[String]) -> Result<MergeHitsArgs, CourseError> {
    let mut note = None;
    let mut shoot = None;
    let mut answers = None;
    let mut duration = None;
    let mut cap = 8;
    let mut signal_cap = 300;
    let mut index = 0;
    while index < args.len() {
        if let Some(value) = take(args, &mut index, "--note")? {
            note = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--shoot")? {
            shoot = Some(value);
        } else if let Some(value) = take(args, &mut index, "--answers")? {
            answers = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--duration")? {
            duration = Some(
                value
                    .parse()
                    .map_err(|_| usage(format!("--duration expects seconds, got {value:?}")))?,
            );
        } else if let Some(value) = take(args, &mut index, "--cap")? {
            cap = value
                .parse()
                .map_err(|_| usage(format!("--cap expects a number, got {value:?}")))?;
        } else if let Some(value) = take(args, &mut index, "--signal-cap")? {
            signal_cap = value
                .parse()
                .map_err(|_| usage(format!("--signal-cap expects a number, got {value:?}")))?;
        } else {
            return Err(usage(format!("unexpected argument {:?}", args[index])));
        }
    }
    Ok(MergeHitsArgs {
        note,
        shoot: shoot.ok_or_else(|| usage("merge-hits needs --shoot NAME".into()))?,
        answers: answers.ok_or_else(|| usage("merge-hits needs --answers FILE".into()))?,
        duration,
        cap,
        signal_cap,
    })
}

fn chunk_number(value: Option<&serde_json::Value>) -> Option<f64> {
    match value? {
        serde_json::Value::Number(number) => number.as_f64().filter(|value| value.is_finite()),
        serde_json::Value::String(text) => text
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite()),
        _ => None,
    }
}

fn integer(value: Option<&serde_json::Value>) -> Option<u64> {
    let value = chunk_number(value)?;
    (value >= 0.0 && value.fract() == 0.0 && value < u64::MAX as f64).then_some(value as u64)
}

fn run_merge_hits(args: &MergeHitsArgs) -> Result<(), CourseError> {
    let note = load_outline(args.note.as_deref())?;
    let value = read_json(&args.answers)?;
    let entries: Vec<serde_json::Value> = match &value {
        serde_json::Value::Array(items) => items.clone(),
        serde_json::Value::Object(map) => match map.get("answers") {
            Some(serde_json::Value::Array(items)) => items.clone(),
            Some(_) => {
                return Err(CourseError::Invalid("answers must be a JSON array".into()));
            }
            None if map.contains_key("answer")
                || map.contains_key("hits")
                || map.contains_key("signals") =>
            {
                vec![value.clone()]
            }
            None => {
                return Err(CourseError::Invalid(
                    "answers must be an array or a raw answer object".into(),
                ));
            }
        },
        _ => {
            return Err(CourseError::Invalid(
                "answers must be a JSON array or object".into(),
            ));
        }
    };
    let mut hits = Vec::new();
    let mut signals = Vec::new();
    let mut stats = course_expert::SanitizeStats::default();
    for (number, entry) in entries.iter().enumerate() {
        if !entry.is_object() {
            return Err(CourseError::Invalid(format!(
                "answer {number} must be an object"
            )));
        }
        let chunk = match entry.get("chunk") {
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::Object(chunk)) => Some(course_expert::ChunkRef {
                index: integer(chunk.get("index")).ok_or_else(|| {
                    CourseError::Invalid(format!(
                        "answer {number}: chunk needs a non-negative integer index"
                    ))
                })? as usize,
                start: chunk_number(chunk.get("start")).ok_or_else(|| {
                    CourseError::Invalid(format!("answer {number}: chunk needs a numeric start"))
                })?,
                end: chunk_number(chunk.get("end")).ok_or_else(|| {
                    CourseError::Invalid(format!("answer {number}: chunk needs a numeric end"))
                })?,
            }),
            _ => {
                return Err(CourseError::Invalid(format!(
                    "answer {number}: chunk must be an object"
                )));
            }
        };
        let answer = entry.get("answer").unwrap_or(entry);
        if !answer.is_object() && !answer.is_array() {
            return Err(CourseError::Invalid(format!(
                "answer {number}: answer must be an object or hit array"
            )));
        }
        hits.extend(course_expert::sanitize_hits(
            answer,
            &note.items,
            &args.shoot,
            chunk,
            args.duration,
            &mut stats,
        ));
        signals.extend(course_expert::sanitize_signals(
            answer,
            &args.shoot,
            chunk,
            args.duration,
        ));
    }
    let merged = course_expert::merge_hits(&hits, args.cap);
    let signals = course_expert::merge_signals(&signals, args.signal_cap);
    print_json(&serde_json::json!({
        "shoot": args.shoot,
        "hits": merged,
        "signals": signals,
        "stats": stats,
    }))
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

fn read_transcript(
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
fn take(args: &[String], index: &mut usize, name: &str) -> Result<Option<String>, CourseError> {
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

fn usage(message: String) -> CourseError {
    CourseError::Invalid(format!("{message}\n\n{USAGE}"))
}

fn print_json<T: serde::Serialize>(value: &T) -> Result<(), CourseError> {
    let text = serde_json::to_string_pretty(value).map_err(|error| CourseError::Json {
        path: "stdout".into(),
        detail: error.to_string(),
    })?;
    println!("{text}");
    Ok(())
}
