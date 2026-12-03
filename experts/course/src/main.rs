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
    let root = resolve_project_root(parsed.project.as_deref().unwrap_or(Path::new(".")))?;
    let manifest = course_expert::manifest()?;
    let mut nile = ProtocolNile::spawn(&root, &manifest)?;
    match parsed.command {
        Command::Inventory(args) => {
            let inventory = build_inventory(&mut nile, &options(args))?;
            print_json(&inventory)?;
        }
        Command::Outline(_) | Command::Steps(_) | Command::Excerpts(_) | Command::Verdicts(_) => {
            unreachable!("outline/steps/excerpts/verdicts return before connecting")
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
    match &args.note {
        Some(path) => {
            let text = std::fs::read_to_string(path).map_err(|error| CourseError::Io {
                path: path.clone(),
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

fn run_verdicts(args: &VerdictArgs) -> Result<(), CourseError> {
    let note = match &args.note {
        Some(path) => {
            let text =
                std::fs::read_to_string(path).map_err(|error| CourseError::io(path, error))?;
            course_expert::parse_outline(&text, Some(&path.display().to_string()))
        }
        None => course_expert::catalog_outline(),
    };
    let item = note
        .items
        .iter()
        .find(|item| item.id == args.item)
        .ok_or_else(|| CourseError::Invalid(format!("outline item {:?} not found", args.item)))?;
    let transcript: std::collections::BTreeMap<String, Vec<course_expert::TranscriptLine>> = {
        let text = std::fs::read_to_string(&args.transcript)
            .map_err(|error| CourseError::io(&args.transcript, error))?;
        serde_json::from_str(&text).map_err(|error| CourseError::json(&args.transcript, error))?
    };
    let value: serde_json::Value = {
        let text = std::fs::read_to_string(&args.verdicts)
            .map_err(|error| CourseError::io(&args.verdicts, error))?;
        serde_json::from_str(&text).map_err(|error| CourseError::json(&args.verdicts, error))?
    };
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
    let raw: Vec<course_expert::RawVerdict> =
        serde_json::from_value(serde_json::Value::Array(items))
            .map_err(|error| CourseError::json(&args.verdicts, error))?;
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
    let note = match &args.note {
        Some(path) => {
            let text =
                std::fs::read_to_string(path).map_err(|error| CourseError::io(path, error))?;
            course_expert::parse_outline(&text, Some(&path.display().to_string()))
        }
        None => course_expert::catalog_outline(),
    };
    let transcript: std::collections::BTreeMap<String, Vec<course_expert::TranscriptLine>> = {
        let text = std::fs::read_to_string(&args.transcript)
            .map_err(|error| CourseError::io(&args.transcript, error))?;
        serde_json::from_str(&text).map_err(|error| CourseError::json(&args.transcript, error))?
    };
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
