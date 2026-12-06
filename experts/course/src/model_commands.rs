//! Model-driven course commands: the map runner and the step pass.
//!
//! Both share the `opencode`/fixture miner boundary and a prompt-hash cache.
//! A failed chunk or item is reported, never allowed to hide the rest.

use std::path::PathBuf;

use course_expert::CourseError;

use crate::{load_outline, print_json, read_json, take, usage};

#[derive(Debug)]
pub(crate) struct StepsRunArgs {
    note: Option<PathBuf>,
    coverage: PathBuf,
    transcript: PathBuf,
    cache: PathBuf,
    no_cache: bool,
    dry_run: bool,
    miner: String,
    fixture: Option<PathBuf>,
    model: Option<String>,
    timeout: std::time::Duration,
    max_chars: usize,
    concurrency: usize,
}

#[derive(Debug)]
pub(crate) struct MapRunArgs {
    note: Option<PathBuf>,
    shoot: String,
    transcript: PathBuf,
    duration: Option<f64>,
    max_chars: usize,
    overlap: usize,
    cap: usize,
    signal_cap: usize,
    cache: PathBuf,
    no_cache: bool,
    dry_run: bool,
    miner: String,
    fixture: Option<PathBuf>,
    model: Option<String>,
    timeout: std::time::Duration,
    concurrency: usize,
}

pub(crate) fn steps_run_args(args: &[String]) -> Result<StepsRunArgs, CourseError> {
    let mut note = None;
    let mut coverage = None;
    let mut transcript = None;
    let mut cache = PathBuf::from("experts/course/cache/steps");
    let mut no_cache = false;
    let mut dry_run = false;
    let mut miner = "opencode".to_string();
    let mut fixture = None;
    let mut model = None;
    let mut timeout = 300_u64;
    let mut max_chars = 24_000;
    let mut concurrency = 1;
    let mut index = 0;
    while index < args.len() {
        if let Some(value) = take(args, &mut index, "--concurrency")? {
            concurrency = value
                .parse()
                .ok()
                .filter(|value| *value > 0)
                .ok_or_else(|| {
                    usage(format!(
                        "--concurrency expects a positive number, got {value:?}"
                    ))
                })?;
        } else if let Some(value) = take(args, &mut index, "--note")? {
            note = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--coverage")? {
            coverage = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--transcript")? {
            transcript = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--cache")? {
            cache = PathBuf::from(value);
        } else if let Some(value) = take(args, &mut index, "--miner")? {
            miner = value;
        } else if let Some(value) = take(args, &mut index, "--fixture")? {
            fixture = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--model")? {
            model = Some(value);
        } else if let Some(value) = take(args, &mut index, "--timeout")? {
            timeout = value
                .parse()
                .map_err(|_| usage(format!("--timeout expects seconds, got {value:?}")))?;
        } else if let Some(value) = take(args, &mut index, "--max-chars")? {
            max_chars = value
                .parse()
                .map_err(|_| usage(format!("--max-chars expects a number, got {value:?}")))?;
        } else if args[index] == "--no-cache" {
            no_cache = true;
            index += 1;
        } else if args[index] == "--dry-run" {
            dry_run = true;
            index += 1;
        } else {
            return Err(usage(format!("unexpected argument {:?}", args[index])));
        }
    }
    if miner == "fixture" && fixture.is_none() {
        return Err(usage("--miner fixture needs --fixture FILE".into()));
    }
    if miner != "opencode" && miner != "fixture" {
        return Err(usage(format!(
            "--miner must be opencode or fixture (got {miner:?})"
        )));
    }
    Ok(StepsRunArgs {
        note,
        coverage: coverage.ok_or_else(|| usage("steps-run needs --coverage FILE".into()))?,
        transcript: transcript.ok_or_else(|| usage("steps-run needs --transcript FILE".into()))?,
        cache,
        no_cache,
        dry_run,
        miner,
        fixture,
        model,
        timeout: std::time::Duration::from_secs(timeout),
        max_chars,
        concurrency,
    })
}

pub(crate) fn run_steps_run(args: &StepsRunArgs) -> Result<(), CourseError> {
    let note = load_outline(args.note.as_deref())?;
    let transcript = crate::read_transcript(&args.transcript)?;
    let value = read_json(&args.coverage)?;
    let items_value = value.get("items").cloned().unwrap_or(value);
    let items = items_value.as_object().ok_or_else(|| {
        CourseError::Invalid("coverage must be a map of item id to coverage item".into())
    })?;
    let mut evidence = std::collections::BTreeMap::new();
    let mut selected = Vec::new();
    let mut selected_ids = std::collections::BTreeSet::new();
    for item in &note.items {
        let Some(value) = items.get(&item.id) else {
            continue;
        };
        // Validate the coverage item before any billable step call.
        let _: course_expert::Classification = serde_json::from_value(value.clone())
            .map_err(|error| CourseError::json(&args.coverage, error))?;
        selected.push(item.clone());
        selected_ids.insert(item.id.clone());
        let hits: Vec<course_expert::Hit> = value
            .get("hits")
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|error| CourseError::json(&args.coverage, error))?
            .unwrap_or_default();
        let signals: Vec<course_expert::Signal> = value
            .get("signals")
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|error| CourseError::json(&args.coverage, error))?
            .unwrap_or_default();
        let notes = hits
            .iter()
            .filter(|hit| hit.note.as_deref().is_some_and(|note| !note.is_empty()))
            .filter_map(|hit| hit.note.clone())
            .collect();
        evidence.insert(
            item.id.clone(),
            course_expert::Evidence {
                hits,
                signals,
                notes,
            },
        );
    }
    let mut miner: Box<dyn course_expert::Miner> = if args.miner == "fixture" {
        Box::new(course_expert::FixtureMiner::load(
            args.fixture.as_deref().expect("fixture checked"),
        )?)
    } else {
        Box::new(course_expert::OpencodeMiner::new(
            args.model.clone(),
            args.timeout,
        ))
    };
    let options = course_expert::StepOptions {
        cache: args.cache.clone(),
        no_cache: args.no_cache,
        dry_run: args.dry_run,
        model: args.model.clone(),
        max_chars: args.max_chars,
        selected: Some(selected_ids),
        concurrency: args.concurrency,
    };
    let outcome = course_expert::run_steps(
        &note.items,
        &evidence,
        &transcript,
        &options,
        miner.as_mut(),
    )?;
    if outcome.dry_run {
        return print_json(&serde_json::json!({
            "dryRun": true,
            "prompts": outcome.prompts,
            "chars": outcome.chars,
            "truncated": outcome.truncated,
        }));
    }
    let mut updated = items.clone();
    for item in &selected {
        let Some(value) = updated.get_mut(&item.id) else {
            continue;
        };
        let Some(verdicts) = outcome.verdicts.get(&item.id) else {
            continue;
        };
        let mut classification: course_expert::Classification =
            serde_json::from_value(value.clone())
                .map_err(|error| CourseError::json(&args.coverage, error))?;
        classification = course_expert::apply_steps(classification, verdicts);
        let visual = classification.visual.clone();
        classification = course_expert::apply_visual(classification, visual);
        if let (Some(object), serde_json::Value::Object(classified)) = (
            value.as_object_mut(),
            serde_json::to_value(&classification).unwrap_or_default(),
        ) {
            object.extend(classified);
        }
    }
    let mut counts = std::collections::BTreeMap::new();
    for value in updated.values() {
        if let Some(status) = value.get("status").and_then(serde_json::Value::as_str) {
            *counts.entry(status.to_string()).or_insert(0_usize) += 1;
        }
    }
    print_json(&serde_json::json!({
        "items": updated,
        "counts": counts,
        "stepErrors": outcome.errors,
        "stepWarnings": outcome.warnings,
        "cached": outcome.cached,
        "prompts": outcome.prompts,
        "chars": outcome.chars,
        "truncated": outcome.truncated,
    }))
}

pub(crate) fn map_args(args: &[String]) -> Result<MapRunArgs, CourseError> {
    let mut note = None;
    let mut shoot = None;
    let mut transcript = None;
    let mut duration = None;
    let mut max_chars = 9_000;
    let mut overlap = 2;
    let mut cap = 8;
    let mut signal_cap = 300;
    let mut cache = PathBuf::from("experts/course/cache/map");
    let mut no_cache = false;
    let mut dry_run = false;
    let mut miner = "opencode".to_string();
    let mut fixture = None;
    let mut model = None;
    let mut timeout = 300_u64;
    let mut concurrency = 1;
    let mut index = 0;
    while index < args.len() {
        if let Some(value) = take(args, &mut index, "--concurrency")? {
            concurrency = value
                .parse()
                .ok()
                .filter(|value| *value > 0)
                .ok_or_else(|| {
                    usage(format!(
                        "--concurrency expects a positive number, got {value:?}"
                    ))
                })?;
        } else if let Some(value) = take(args, &mut index, "--note")? {
            note = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--shoot")? {
            shoot = Some(value);
        } else if let Some(value) = take(args, &mut index, "--transcript")? {
            transcript = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--duration")? {
            duration = Some(
                value
                    .parse()
                    .map_err(|_| usage(format!("--duration expects seconds, got {value:?}")))?,
            );
        } else if let Some(value) = take(args, &mut index, "--max-chars")? {
            max_chars = value
                .parse()
                .map_err(|_| usage(format!("--max-chars expects a number, got {value:?}")))?;
        } else if let Some(value) = take(args, &mut index, "--overlap")? {
            overlap = value
                .parse()
                .map_err(|_| usage(format!("--overlap expects a number, got {value:?}")))?;
        } else if let Some(value) = take(args, &mut index, "--cap")? {
            cap = value
                .parse()
                .map_err(|_| usage(format!("--cap expects a number, got {value:?}")))?;
        } else if let Some(value) = take(args, &mut index, "--signal-cap")? {
            signal_cap = value
                .parse()
                .map_err(|_| usage(format!("--signal-cap expects a number, got {value:?}")))?;
        } else if let Some(value) = take(args, &mut index, "--cache")? {
            cache = PathBuf::from(value);
        } else if let Some(value) = take(args, &mut index, "--miner")? {
            miner = value;
        } else if let Some(value) = take(args, &mut index, "--fixture")? {
            fixture = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--model")? {
            model = Some(value);
        } else if let Some(value) = take(args, &mut index, "--timeout")? {
            timeout = value
                .parse()
                .map_err(|_| usage(format!("--timeout expects seconds, got {value:?}")))?;
        } else if args[index] == "--no-cache" {
            no_cache = true;
            index += 1;
        } else if args[index] == "--dry-run" {
            dry_run = true;
            index += 1;
        } else {
            return Err(usage(format!("unexpected argument {:?}", args[index])));
        }
    }
    if miner == "fixture" && fixture.is_none() {
        return Err(usage("--miner fixture needs --fixture FILE".into()));
    }
    if miner != "opencode" && miner != "fixture" {
        return Err(usage(format!(
            "--miner must be opencode or fixture (got {miner:?})"
        )));
    }
    Ok(MapRunArgs {
        note,
        shoot: shoot.ok_or_else(|| usage("map needs --shoot NAME".into()))?,
        transcript: transcript.ok_or_else(|| usage("map needs --transcript FILE".into()))?,
        duration,
        max_chars,
        overlap,
        cap,
        signal_cap,
        cache,
        no_cache,
        dry_run,
        miner,
        fixture,
        model,
        timeout: std::time::Duration::from_secs(timeout),
        concurrency,
    })
}

pub(crate) fn run_map_command(args: &MapRunArgs) -> Result<(), CourseError> {
    let note = load_outline(args.note.as_deref())?;
    let transcript = crate::read_transcript(&args.transcript)?;
    let lines = transcript.get(&args.shoot).ok_or_else(|| {
        CourseError::Invalid(format!("shoot {:?} is not in the transcript", args.shoot))
    })?;
    let mut miner: Box<dyn course_expert::Miner> = if args.miner == "fixture" {
        Box::new(course_expert::FixtureMiner::load(
            args.fixture.as_deref().expect("fixture checked"),
        )?)
    } else {
        Box::new(course_expert::OpencodeMiner::new(
            args.model.clone(),
            args.timeout,
        ))
    };
    let options = course_expert::MapOptions {
        shoot: args.shoot.clone(),
        duration: args.duration,
        max_chars: args.max_chars,
        overlap: args.overlap,
        cap: args.cap,
        signal_cap: args.signal_cap,
        cache: args.cache.clone(),
        no_cache: args.no_cache,
        dry_run: args.dry_run,
        model: args.model.clone(),
        concurrency: args.concurrency,
    };
    let outcome = course_expert::run_map(&note.items, lines, &options, miner.as_mut())?;
    if outcome.dry_run {
        return print_json(&serde_json::json!({
            "shoot": args.shoot,
            "dryRun": true,
            "chunks": outcome.chunks,
            "chars": outcome.chars,
        }));
    }
    let evidence = course_expert::build_evidence(&note.items, &outcome.hits, &outcome.signals);
    let visuals = std::collections::BTreeMap::new();
    let classified = course_expert::classify_all(&note.items, &evidence, &visuals);
    let (items, counts) = coverage_json(&note, &outcome.hits, &outcome.signals, &classified)?;
    print_json(&serde_json::json!({
        "shoot": args.shoot,
        "dryRun": false,
        "chunks": outcome.chunks,
        "chars": outcome.chars,
        "cached": outcome.cached,
        "warnings": outcome.warnings,
        "errors": outcome.errors,
        "stats": outcome.stats,
        "hits": outcome.hits,
        "signals": outcome.signals,
        "items": items,
        "counts": counts,
    }))
}

type CoverageJson = (
    serde_json::Map<String, serde_json::Value>,
    std::collections::BTreeMap<String, usize>,
);

fn coverage_json(
    note: &course_expert::Outline,
    hits: &std::collections::BTreeMap<String, Vec<course_expert::MappedHit>>,
    signals: &[course_expert::MappedSignal],
    classified: &std::collections::BTreeMap<String, course_expert::Classification>,
) -> Result<CoverageJson, CourseError> {
    let mut items = serde_json::Map::new();
    let mut counts = std::collections::BTreeMap::new();
    for item in &note.items {
        let classification = classified.get(&item.id).expect("every item classified");
        let status = classification.status;
        let mut value = serde_json::to_value(item).map_err(|error| CourseError::Json {
            path: std::path::PathBuf::from("coverage"),
            detail: error.to_string(),
        })?;
        if let (Some(object), serde_json::Value::Object(classified)) = (
            value.as_object_mut(),
            serde_json::to_value(classification).unwrap_or_default(),
        ) {
            object.extend(classified);
        }
        let item_hits = hits.get(&item.id).cloned().unwrap_or_default();
        let item_signals = course_expert::near_signals(&item_hits, signals);
        value["hits"] = serde_json::to_value(item_hits).map_err(|error| CourseError::Json {
            path: std::path::PathBuf::from("coverage"),
            detail: error.to_string(),
        })?;
        value["signals"] =
            serde_json::to_value(item_signals).map_err(|error| CourseError::Json {
                path: std::path::PathBuf::from("coverage"),
                detail: error.to_string(),
            })?;
        items.insert(item.id.clone(), value);
        *counts.entry(status.as_str().to_string()).or_insert(0_usize) += 1;
    }
    Ok((items, counts))
}
