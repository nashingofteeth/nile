//! The project-free audio verification command.

use std::path::PathBuf;

use course_expert::CourseError;

use crate::{print_json, read_json, take, usage};

#[derive(Debug)]
pub(crate) struct AudioArgs {
    seconds: PathBuf,
    takes: Option<PathBuf>,
    coverage: Option<PathBuf>,
    shoot: Option<String>,
    mean_db: Option<f64>,
    max_db: Option<f64>,
    silent_seconds: f64,
    duration: Option<f64>,
}

pub(crate) fn audio_args(args: &[String]) -> Result<AudioArgs, CourseError> {
    let mut seconds = None;
    let mut takes = None;
    let mut coverage = None;
    let mut shoot = None;
    let mut mean_db = None;
    let mut max_db = None;
    let mut silent_seconds = 0.0;
    let mut duration = None;
    let mut index = 0;
    while index < args.len() {
        if let Some(value) = take(args, &mut index, "--seconds")? {
            seconds = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--takes")? {
            takes = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--coverage")? {
            coverage = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--shoot")? {
            shoot = Some(value);
        } else if let Some(value) = take(args, &mut index, "--mean-db")? {
            mean_db = Some(finite(&value, "--mean-db")?);
        } else if let Some(value) = take(args, &mut index, "--max-db")? {
            max_db = Some(finite(&value, "--max-db")?);
        } else if let Some(value) = take(args, &mut index, "--silent-seconds")? {
            silent_seconds = finite(&value, "--silent-seconds")?;
        } else if let Some(value) = take(args, &mut index, "--duration")? {
            duration = Some(finite(&value, "--duration")?);
        } else {
            return Err(usage(format!("unexpected argument {:?}", args[index])));
        }
    }
    if coverage.is_some() != shoot.is_some() {
        return Err(usage(
            "audio-verify needs --coverage FILE together with --shoot NAME".into(),
        ));
    }
    Ok(AudioArgs {
        seconds: seconds.ok_or_else(|| usage("audio-verify needs --seconds FILE".into()))?,
        takes,
        coverage,
        shoot,
        mean_db,
        max_db,
        silent_seconds,
        duration,
    })
}

pub(crate) fn run_audio(args: &AudioArgs) -> Result<(), CourseError> {
    let seconds: Vec<f64> = serde_json::from_value(read_json(&args.seconds)?)
        .map_err(|error| CourseError::json(&args.seconds, error))?;
    let mut takes: Vec<course_expert::AudioTake> = match &args.takes {
        Some(path) => serde_json::from_value(read_json(path)?)
            .map_err(|error| CourseError::json(path, error))?,
        None => Vec::new(),
    };
    if let (Some(path), Some(shoot)) = (&args.coverage, &args.shoot) {
        let value = read_json(path)?;
        let items = value.get("items").cloned().unwrap_or(value);
        let items = items
            .as_object()
            .ok_or_else(|| CourseError::Invalid("coverage must be a map of item id".into()))?;
        for (id, item) in items {
            if let Some(hits) = item.get("hits").and_then(serde_json::Value::as_array) {
                for hit in hits {
                    if hit.get("shoot").and_then(serde_json::Value::as_str) != Some(shoot) {
                        continue;
                    }
                    if !matches!(
                        hit.get("kind").and_then(serde_json::Value::as_str),
                        Some("teach") | Some("demo")
                    ) {
                        continue;
                    }
                    if let (Some(start), Some(end)) = (
                        hit.get("start").and_then(serde_json::Value::as_f64),
                        hit.get("end").and_then(serde_json::Value::as_f64),
                    ) {
                        takes.push(course_expert::AudioTake {
                            item: Some(
                                item.get("id")
                                    .and_then(serde_json::Value::as_str)
                                    .unwrap_or(id)
                                    .to_string(),
                            ),
                            title: item
                                .get("title")
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_string),
                            start,
                            end,
                        });
                    }
                }
            }
            if let Some(evidence) = item
                .get("stepResult")
                .and_then(|result| result.get("evidence"))
                .and_then(serde_json::Value::as_array)
            {
                for step in evidence {
                    if step.get("shoot").and_then(serde_json::Value::as_str) != Some(shoot) {
                        continue;
                    }
                    if let Some(start) = step.get("start").and_then(serde_json::Value::as_f64) {
                        takes.push(course_expert::AudioTake {
                            item: Some(
                                item.get("id")
                                    .and_then(serde_json::Value::as_str)
                                    .unwrap_or(id)
                                    .to_string(),
                            ),
                            title: item
                                .get("title")
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_string),
                            start,
                            end: step
                                .get("end")
                                .and_then(serde_json::Value::as_f64)
                                .unwrap_or(start + 10.0),
                        });
                    }
                }
            }
        }
    }
    let events = course_expert::group_clip_events(&seconds, 2.0);
    let in_takes = course_expert::clip_events_in_takes(&events, &takes, 1.0);
    let clipping = course_expert::clip_verdict(&events, &in_takes);
    let measured = args.mean_db.is_some()
        || args.max_db.is_some()
        || args.silent_seconds > 0.0
        || args.duration.is_some();
    let health = measured.then(|| {
        course_expert::audio_verdict(
            args.mean_db,
            args.max_db,
            args.silent_seconds,
            args.duration,
            course_expert::AudioThresholds::default(),
        )
    });
    print_json(&serde_json::json!({
        "health": health,
        "events": events,
        "inTakeEvents": in_takes,
        "clipping": clipping,
    }))
}

fn finite(value: &str, flag: &str) -> Result<f64, CourseError> {
    value
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
        .ok_or_else(|| usage(format!("{flag} expects a finite number, got {value:?}")))
}
