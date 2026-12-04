//! Project-free commands over per-chunk map answers.
//!
//! `merge-hits` validates and merges the model's chunk answers; `classify-map`
//! attaches nearby signals, classifies every item and prints the coverage map;
//! `verify-plan` chooses the sampling windows for the visual check, `note`
//! merges the generated block into a hand-owned note, `pickups` turns the
//! coverage map into a grouped shot list and `pickup-list` renders the same as
//! Markdown. All are deterministic and need no nile project.

use std::path::PathBuf;

use course_expert::CourseError;

use crate::{load_outline, print_json, read_json, take, usage};

#[derive(Debug)]
pub(crate) struct MergeHitsArgs {
    note: Option<PathBuf>,
    shoot: String,
    answers: PathBuf,
    duration: Option<f64>,
    cap: usize,
    signal_cap: usize,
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
}

#[derive(Debug)]
pub(crate) struct PickupsArgs {
    coverage: PathBuf,
    evidence_prefix: Option<String>,
}

#[derive(Debug)]
pub(crate) struct NoteArgs {
    existing: PathBuf,
    generated: PathBuf,
    begin: String,
    end: String,
}

#[derive(Debug)]
pub(crate) struct VerifyPlanArgs {
    coverage: PathBuf,
    durations: Option<PathBuf>,
    pad: f64,
    max: usize,
}

#[derive(Debug)]
pub(crate) struct ClassifyMapArgs {
    note: Option<PathBuf>,
    shoot: String,
    answers: PathBuf,
    duration: Option<f64>,
    cap: usize,
    signal_cap: usize,
    visuals: Option<PathBuf>,
    transcript: Option<PathBuf>,
    verdicts: Option<PathBuf>,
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
    let mut index = 0;
    while index < args.len() {
        if let Some(value) = take(args, &mut index, "--note")? {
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

pub(crate) fn pickups_args(args: &[String]) -> Result<PickupsArgs, CourseError> {
    pickup_args(args, "pickups")
}

pub(crate) fn pickup_list_args(args: &[String]) -> Result<PickupsArgs, CourseError> {
    pickup_args(args, "pickup-list")
}

fn pickup_args(args: &[String], command: &str) -> Result<PickupsArgs, CourseError> {
    let mut coverage = None;
    let mut evidence_prefix = None;
    let mut index = 0;
    while index < args.len() {
        if let Some(value) = take(args, &mut index, "--coverage")? {
            coverage = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--evidence-prefix")? {
            evidence_prefix = Some(value);
        } else {
            return Err(usage(format!("unexpected argument {:?}", args[index])));
        }
    }
    Ok(PickupsArgs {
        coverage: coverage.ok_or_else(|| usage(format!("{command} needs --coverage FILE")))?,
        evidence_prefix,
    })
}

fn read_pickup_items(
    path: &std::path::Path,
) -> Result<std::collections::BTreeMap<String, course_expert::PickupItem>, CourseError> {
    let value = read_json(path)?;
    let items_value = value.get("items").cloned().unwrap_or(value);
    let items = items_value.as_object().ok_or_else(|| {
        CourseError::Invalid("coverage must be a map of item id to coverage item".into())
    })?;
    let mut parsed = std::collections::BTreeMap::new();
    for (id, item) in items {
        if !item.is_object() {
            return Err(CourseError::Invalid(format!(
                "coverage item {id:?} must be an object"
            )));
        }
        let item: course_expert::PickupItem =
            serde_json::from_value(item.clone()).map_err(|error| CourseError::json(path, error))?;
        parsed.insert(id.clone(), item);
    }
    Ok(parsed)
}

pub(crate) fn run_pickups(args: &PickupsArgs) -> Result<(), CourseError> {
    let items = read_pickup_items(&args.coverage)?;
    let build = course_expert::build_pickups(&items, args.evidence_prefix.as_deref());
    print_json(&build)
}

pub(crate) fn run_pickup_list(args: &PickupsArgs) -> Result<(), CourseError> {
    let items = read_pickup_items(&args.coverage)?;
    let build = course_expert::build_pickups(
        &items,
        Some(
            args.evidence_prefix
                .as_deref()
                .unwrap_or(course_expert::report::DEFAULT_EVIDENCE_PREFIX),
        ),
    );
    print_json(&serde_json::json!({
        "markdown": course_expert::render_pickup_build(&build),
    }))
}

pub(crate) fn note_args(args: &[String]) -> Result<NoteArgs, CourseError> {
    let mut existing = None;
    let mut generated = None;
    let mut begin = course_expert::NOTE_BEGIN.to_string();
    let mut end = course_expert::NOTE_END.to_string();
    let mut index = 0;
    while index < args.len() {
        if let Some(value) = take(args, &mut index, "--existing")? {
            existing = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--generated")? {
            generated = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--begin")? {
            begin = value;
        } else if let Some(value) = take(args, &mut index, "--end")? {
            end = value;
        } else {
            return Err(usage(format!("unexpected argument {:?}", args[index])));
        }
    }
    Ok(NoteArgs {
        existing: existing.ok_or_else(|| usage("note needs --existing FILE".into()))?,
        generated: generated.ok_or_else(|| usage("note needs --generated FILE".into()))?,
        begin,
        end,
    })
}

pub(crate) fn run_note(args: &NoteArgs) -> Result<(), CourseError> {
    let existing = match std::fs::read_to_string(&args.existing) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(CourseError::io(&args.existing, error)),
    };
    let generated = std::fs::read_to_string(&args.generated)
        .map_err(|error| CourseError::io(&args.generated, error))?;
    let generated = course_expert::strip_title(&generated);
    let merged = course_expert::merge_note(&existing, &generated, &args.begin, &args.end);
    print_json(&merged)
}

pub(crate) fn verify_plan_args(args: &[String]) -> Result<VerifyPlanArgs, CourseError> {
    let mut coverage = None;
    let mut durations = None;
    let mut pad = 10.0;
    let mut max = 2;
    let mut index = 0;
    while index < args.len() {
        if let Some(value) = take(args, &mut index, "--coverage")? {
            coverage = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--durations")? {
            durations = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--pad")? {
            pad = value
                .parse()
                .map_err(|_| usage(format!("--pad expects seconds, got {value:?}")))?;
        } else if let Some(value) = take(args, &mut index, "--max")? {
            max = value
                .parse()
                .map_err(|_| usage(format!("--max expects a number, got {value:?}")))?;
        } else {
            return Err(usage(format!("unexpected argument {:?}", args[index])));
        }
    }
    Ok(VerifyPlanArgs {
        coverage: coverage.ok_or_else(|| usage("verify-plan needs --coverage FILE".into()))?,
        durations,
        pad,
        max,
    })
}

pub(crate) fn run_verify_plan(args: &VerifyPlanArgs) -> Result<(), CourseError> {
    let durations: std::collections::BTreeMap<String, f64> = match &args.durations {
        Some(path) => serde_json::from_value(read_json(path)?)
            .map_err(|error| CourseError::json(path, error))?,
        None => std::collections::BTreeMap::new(),
    };
    let value = read_json(&args.coverage)?;
    let items_value = value.get("items").cloned().unwrap_or(value);
    let items = items_value.as_object().ok_or_else(|| {
        CourseError::Invalid("coverage must be a map of item id to coverage item".into())
    })?;
    let mut out = serde_json::Map::new();
    for (id, item) in items {
        let item: course_expert::WindowItem = serde_json::from_value(item.clone())
            .map_err(|error| CourseError::json(&args.coverage, error))?;
        let candidates = course_expert::window_candidates(&item);
        let windows = course_expert::choose_windows(&candidates, &durations, args.pad, args.max);
        let signature = course_expert::window_signature(&windows);
        out.insert(
            id.clone(),
            serde_json::json!({
                "candidates": candidates.len(),
                "windows": windows,
                "signature": signature,
            }),
        );
    }
    print_json(&serde_json::json!({ "items": out }))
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

pub(crate) fn merge_hits_args(args: &[String]) -> Result<MergeHitsArgs, CourseError> {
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

type MergedAnswers = (
    std::collections::BTreeMap<String, Vec<course_expert::MappedHit>>,
    Vec<course_expert::MappedSignal>,
    course_expert::SanitizeStats,
);

fn collect_answers(
    args: &MergeHitsArgs,
    items: &[course_expert::OutlineItem],
) -> Result<MergedAnswers, CourseError> {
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
            items,
            &args.shoot,
            chunk,
            args.duration,
            &mut stats,
        ));
        // An array answer is a hit list; it is not a signal list too.
        let signal_raw = if answer.is_array() {
            &serde_json::Value::Null
        } else {
            answer
        };
        signals.extend(course_expert::sanitize_signals(
            signal_raw,
            &args.shoot,
            chunk,
            args.duration,
        ));
    }
    let merged = course_expert::merge_hits(&hits, args.cap);
    let signals = course_expert::merge_signals(&signals, args.signal_cap);
    Ok((merged, signals, stats))
}

pub(crate) fn run_merge_hits(args: &MergeHitsArgs) -> Result<(), CourseError> {
    let note = load_outline(args.note.as_deref())?;
    let (hits, signals, stats) = collect_answers(args, &note.items)?;
    print_json(&serde_json::json!({
        "shoot": args.shoot,
        "hits": hits,
        "signals": signals,
        "stats": stats,
    }))
}

fn read_step_verdicts(
    path: &std::path::Path,
) -> Result<std::collections::BTreeMap<String, Vec<course_expert::RawVerdict>>, CourseError> {
    let value = read_json(path)?;
    let map = match value.get("items") {
        Some(serde_json::Value::Object(map)) => map,
        Some(_) => {
            return Err(CourseError::Invalid(
                "verdicts items must be a map of item id to step answers".into(),
            ));
        }
        None => {
            if value.get("steps").is_some() {
                return Err(CourseError::Invalid(
                    "verdicts must be a map of item id to step answers".into(),
                ));
            }
            value.as_object().ok_or_else(|| {
                CourseError::Invalid("verdicts must be a map of item id to step answers".into())
            })?
        }
    };
    let mut out = std::collections::BTreeMap::new();
    for (item, entry) in map {
        let list = if entry.is_array() {
            entry.clone()
        } else {
            entry
                .get("steps")
                .cloned()
                .unwrap_or(serde_json::Value::Array(Vec::new()))
        };
        let items = match list {
            serde_json::Value::Array(items) => items
                .into_iter()
                .filter(serde_json::Value::is_object)
                .collect(),
            _ => Vec::new(),
        };
        let raw = serde_json::from_value(serde_json::Value::Array(items))
            .map_err(|error| CourseError::json(path, error))?;
        out.insert(item.clone(), raw);
    }
    Ok(out)
}

fn read_visuals(
    path: &std::path::Path,
) -> Result<std::collections::BTreeMap<String, course_expert::Visual>, CourseError> {
    let value = read_json(path)?;
    let value = value.get("items").cloned().unwrap_or(value);
    let map = value
        .as_object()
        .ok_or_else(|| CourseError::Invalid("visuals must be a map of item id to visual".into()))?;
    let mut out = std::collections::BTreeMap::new();
    for (item, entry) in map {
        let visual = match entry.get("visual") {
            Some(serde_json::Value::Null) => continue,
            Some(visual) => visual.clone(),
            None => entry.clone(),
        };
        let visual: course_expert::Visual =
            serde_json::from_value(visual).map_err(|error| CourseError::json(path, error))?;
        out.insert(item.clone(), visual);
    }
    Ok(out)
}

pub(crate) fn classify_map_args(args: &[String]) -> Result<ClassifyMapArgs, CourseError> {
    let mut note = None;
    let mut shoot = None;
    let mut answers = None;
    let mut duration = None;
    let mut cap = 8;
    let mut signal_cap = 300;
    let mut visuals = None;
    let mut transcript = None;
    let mut verdicts = None;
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
        } else if let Some(value) = take(args, &mut index, "--visuals")? {
            visuals = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--transcript")? {
            transcript = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--verdicts")? {
            verdicts = Some(PathBuf::from(value));
        } else {
            return Err(usage(format!("unexpected argument {:?}", args[index])));
        }
    }
    if verdicts.is_some() != transcript.is_some() {
        return Err(usage(
            "classify-map needs --transcript FILE together with --verdicts FILE".into(),
        ));
    }
    Ok(ClassifyMapArgs {
        note,
        shoot: shoot.ok_or_else(|| usage("classify-map needs --shoot NAME".into()))?,
        answers: answers.ok_or_else(|| usage("classify-map needs --answers FILE".into()))?,
        duration,
        cap,
        signal_cap,
        visuals,
        transcript,
        verdicts,
    })
}

pub(crate) fn run_classify_map(args: &ClassifyMapArgs) -> Result<(), CourseError> {
    let note = load_outline(args.note.as_deref())?;
    let merge = MergeHitsArgs {
        note: args.note.clone(),
        shoot: args.shoot.clone(),
        answers: args.answers.clone(),
        duration: args.duration,
        cap: args.cap,
        signal_cap: args.signal_cap,
    };
    let (hits, signals, stats) = collect_answers(&merge, &note.items)?;
    let evidence = course_expert::build_evidence(&note.items, &hits, &signals);
    let visuals: std::collections::BTreeMap<String, course_expert::Visual> = match &args.visuals {
        Some(path) => read_visuals(path)?,
        None => std::collections::BTreeMap::new(),
    };
    let transcript = match (&args.transcript, &args.verdicts) {
        (Some(transcript), Some(_)) => Some(crate::read_transcript(transcript)?),
        _ => None,
    };
    let step_verdicts = match &args.verdicts {
        Some(path) => {
            let verdicts = read_step_verdicts(path)?;
            if let Some(unknown) = verdicts
                .keys()
                .find(|id| !note.items.iter().any(|item| &item.id == *id))
            {
                return Err(CourseError::Invalid(format!(
                    "verdicts item {unknown:?} not found"
                )));
            }
            Some(verdicts)
        }
        None => None,
    };
    let mut items = serde_json::Map::new();
    let mut counts = std::collections::BTreeMap::new();
    for item in &note.items {
        let mut classification = course_expert::classify_transcript(
            item,
            evidence.get(&item.id).expect("every item has evidence"),
        );
        if let (Some(transcript), Some(verdicts)) = (&transcript, &step_verdicts)
            && let Some(raw) = verdicts.get(&item.id)
            && !raw.is_empty()
        {
            let steps = course_expert::steps_for(item);
            let sanitized = course_expert::sanitize_steps(raw, &steps, transcript);
            classification = course_expert::apply_steps(classification, &sanitized);
        }
        classification =
            course_expert::apply_visual(classification, visuals.get(&item.id).cloned());
        let status = classification.status;
        let mut value = serde_json::to_value(item).map_err(|error| CourseError::Json {
            path: args.answers.clone(),
            detail: error.to_string(),
        })?;
        if let (Some(object), serde_json::Value::Object(classified)) = (
            value.as_object_mut(),
            serde_json::to_value(classification).unwrap_or_default(),
        ) {
            object.extend(classified);
        }
        // The coverage item carries the merged evidence, not the classifier's
        // confidence-gated slices.
        let item_hits = hits.get(&item.id).cloned().unwrap_or_default();
        let item_signals = course_expert::near_signals(&item_hits, &signals);
        value["hits"] = serde_json::to_value(item_hits).map_err(|error| CourseError::Json {
            path: args.answers.clone(),
            detail: error.to_string(),
        })?;
        value["signals"] =
            serde_json::to_value(item_signals).map_err(|error| CourseError::Json {
                path: args.answers.clone(),
                detail: error.to_string(),
            })?;
        items.insert(item.id.clone(), value);
        *counts.entry(status.as_str().to_string()).or_insert(0_usize) += 1;
    }
    print_json(&serde_json::json!({
        "shoot": args.shoot,
        "stats": stats,
        "hits": hits,
        "signals": signals,
        "items": items,
        "counts": counts,
    }))
}
