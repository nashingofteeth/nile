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

pub(crate) fn takes_from_coverage(
    path: &std::path::Path,
    shoot: &str,
) -> Result<Vec<course_expert::AudioTake>, CourseError> {
    let value = read_json(path)?;
    let items = value.get("items").cloned().unwrap_or(value);
    let items = items
        .as_object()
        .ok_or_else(|| CourseError::Invalid("coverage must be a map of item id".into()))?;
    let mut takes = Vec::new();
    for (id, item) in items {
        let item_id = item
            .get("id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(id)
            .to_string();
        let title = item
            .get("title")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string);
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
                        item: Some(item_id.clone()),
                        title: title.clone(),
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
                        item: Some(item_id.clone()),
                        title: title.clone(),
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
    Ok(takes)
}

#[derive(Debug)]
pub(crate) struct AudioScanArgs {
    shoot: String,
    window: f64,
    coverage: Option<PathBuf>,
}

#[derive(Debug)]
pub(crate) struct AudioCoverageArgs {
    shoot: Option<String>,
    seconds: Option<PathBuf>,
    takes: Option<PathBuf>,
    coverage: Option<PathBuf>,
    verify: Option<PathBuf>,
}

/// Group seconds and takes into the coverage audio block.
fn build_coverage_audio(
    seconds: &[f64],
    takes: &[course_expert::AudioTake],
) -> course_expert::CoverageAudio {
    let events = course_expert::group_clip_events(seconds, 2.0);
    let in_takes = course_expert::clip_events_in_takes(&events, takes, 1.0);
    course_expert::coverage_audio(&events, &in_takes)
}

pub(crate) fn audio_coverage_args(args: &[String]) -> Result<AudioCoverageArgs, CourseError> {
    let mut shoot = None;
    let mut seconds = None;
    let mut takes = None;
    let mut coverage = None;
    let mut verify = None;
    let mut index = 0;
    while index < args.len() {
        if let Some(value) = take(args, &mut index, "--shoot")? {
            shoot = Some(value);
        } else if let Some(value) = take(args, &mut index, "--seconds")? {
            seconds = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--takes")? {
            takes = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--coverage")? {
            coverage = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--verify")? {
            verify = Some(PathBuf::from(value));
        } else {
            return Err(usage(format!("unexpected argument {:?}", args[index])));
        }
    }
    if verify.is_some() {
        if shoot.is_some() || seconds.is_some() || takes.is_some() {
            return Err(usage(
                "audio-coverage --verify takes only --coverage FILE".into(),
            ));
        }
        if coverage.is_none() {
            return Err(usage(
                "audio-coverage --verify needs --coverage FILE for the lesson takes".into(),
            ));
        }
    } else if shoot.is_none() {
        return Err(usage(
            "audio-coverage needs --shoot NAME and --seconds FILE, or --verify".into(),
        ));
    } else if seconds.is_none() {
        return Err(usage("audio-coverage needs --seconds FILE".into()));
    }
    Ok(AudioCoverageArgs {
        shoot,
        seconds,
        takes,
        coverage,
        verify,
    })
}

pub(crate) fn run_audio_coverage(args: &AudioCoverageArgs) -> Result<(), CourseError> {
    if let Some(verify) = &args.verify {
        let coverage = args
            .coverage
            .as_ref()
            .ok_or_else(|| usage("audio-coverage --verify needs --coverage FILE".into()))?;
        let value = read_json(verify)?;
        let audio = value
            .get("audio")
            .and_then(serde_json::Value::as_object)
            .ok_or_else(|| CourseError::Invalid("verify has no audio map".into()))?;
        let mut out = std::collections::BTreeMap::new();
        for (shoot, entry) in audio {
            let Some(seconds) = entry.get("seconds") else {
                continue;
            };
            let seconds: Vec<f64> = serde_json::from_value(seconds.clone())
                .map_err(|error| CourseError::json(verify, error))?;
            let takes = takes_from_coverage(coverage, shoot)?;
            out.insert(shoot.clone(), build_coverage_audio(&seconds, &takes));
        }
        return print_json(&serde_json::json!({ "audio": out }));
    }
    let shoot = args
        .shoot
        .as_ref()
        .ok_or_else(|| usage("audio-coverage needs --shoot NAME".into()))?;
    let seconds_path = args
        .seconds
        .as_ref()
        .ok_or_else(|| usage("audio-coverage needs --seconds FILE".into()))?;
    let seconds: Vec<f64> = serde_json::from_value(read_json(seconds_path)?)
        .map_err(|error| CourseError::json(seconds_path, error))?;
    let mut takes: Vec<course_expert::AudioTake> = match &args.takes {
        Some(path) => serde_json::from_value(read_json(path)?)
            .map_err(|error| CourseError::json(path, error))?,
        None => Vec::new(),
    };
    if let Some(coverage) = &args.coverage {
        takes.extend(takes_from_coverage(coverage, shoot)?);
    }
    let block = build_coverage_audio(&seconds, &takes);
    print_json(&serde_json::json!({ "audio": { shoot: block } }))
}

pub(crate) fn audio_scan_args(args: &[String]) -> Result<AudioScanArgs, CourseError> {
    let mut shoot = None;
    let mut window = 1.0;
    let mut coverage = None;
    let mut index = 0;
    while index < args.len() {
        if let Some(value) = take(args, &mut index, "--shoot")? {
            shoot = Some(value);
        } else if let Some(value) = take(args, &mut index, "--window")? {
            window = finite(&value, "--window")?;
        } else if let Some(value) = take(args, &mut index, "--coverage")? {
            coverage = Some(PathBuf::from(value));
        } else {
            return Err(usage(format!("unexpected argument {:?}", args[index])));
        }
    }
    if window <= 0.0 || (window * 1000.0).round() < 1.0 {
        return Err(usage("--window must be at least one millisecond".into()));
    }
    Ok(AudioScanArgs {
        shoot: shoot.ok_or_else(|| usage("audio-scan needs --shoot NAME".into()))?,
        window,
        coverage,
    })
}

pub(crate) fn run_audio_scan(
    nile: &mut dyn course_expert::CourseNile,
    inventory: &course_expert::Inventory,
    args: &AudioScanArgs,
) -> Result<(), CourseError> {
    let window = nle_core::Seconds::new((args.window * 1000.0).round() as i64, 1000);
    let scanned = course_expert::scan_mic(nile, inventory, &args.shoot, window)?;
    let takes = match &args.coverage {
        Some(path) => takes_from_coverage(path, &args.shoot)?,
        None => Vec::new(),
    };
    let output = scan_output(&args.shoot, &scanned, &takes, args.coverage.is_some());
    print_json(&output)
}

fn scan_output(
    shoot: &str,
    scanned: &course_expert::ScannedAudio,
    takes: &[course_expert::AudioTake],
    coverage_supplied: bool,
) -> serde_json::Value {
    let events = course_expert::group_clip_events(&scanned.seconds, 2.0);
    let in_takes = course_expert::clip_events_in_takes(&events, takes, 1.0);
    let clipping = clipping_summary(&events, &in_takes, coverage_supplied);
    let mut output = serde_json::json!({
        "shoot": shoot,
        "seconds": scanned.seconds,
        "health": scanned.health,
        "events": events,
        "inTakeEvents": in_takes,
        "clipping": clipping,
    });
    if coverage_supplied {
        // The block answers the take-overlap question, so it needs coverage.
        let audio_map = std::collections::BTreeMap::from([(
            shoot.to_string(),
            course_expert::coverage_audio(&events, &in_takes),
        )]);
        output["audio"] = serde_json::json!(audio_map);
    }
    output
}

fn clipping_summary(
    events: &[course_expert::ClipEvent],
    in_takes: &[course_expert::InTakeEvent],
    coverage_supplied: bool,
) -> course_expert::ClipVerdict {
    let mut clipping = course_expert::clip_verdict(events, in_takes);
    if !coverage_supplied && clipping.seconds > 0 && clipping.in_takes == 0 {
        clipping.verdict = "unchecked".into();
        clipping.note = format!(
            "{}s clipped in {} event(s); pass --coverage to check take overlap",
            clipping.seconds, clipping.events
        );
    }
    clipping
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
        takes.extend(takes_from_coverage(path, shoot)?);
    }
    let events = course_expert::group_clip_events(&seconds, 2.0);
    let in_takes = course_expert::clip_events_in_takes(&events, &takes, 1.0);
    let clipping = course_expert::clip_verdict(&events, &in_takes);
    let measured = args.mean_db.is_some()
        || args.max_db.is_some()
        || (args.silent_seconds > 0.0 && args.duration.is_some());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_coverage_clipping_is_unchecked() {
        let events = course_expert::group_clip_events(&[1.0], 2.0);
        let clipping = clipping_summary(&events, &[], false);
        assert_eq!(clipping.verdict, "unchecked");
        assert!(clipping.note.contains("--coverage"));
        assert_eq!(clipping_summary(&events, &[], true).verdict, "ok");
    }

    #[test]
    fn a_window_that_rounds_to_zero_is_refused() {
        assert!(
            audio_scan_args(&[
                "--shoot".into(),
                "S1".into(),
                "--window".into(),
                "0.0001".into(),
            ])
            .is_err()
        );
    }

    #[test]
    fn audio_coverage_accepts_a_verify_document_or_one_shoot() {
        let verify = audio_coverage_args(&[
            "--coverage".into(),
            "coverage.json".into(),
            "--verify".into(),
            "verify.json".into(),
        ])
        .expect("verify mode");
        assert!(verify.verify.is_some());
        assert!(verify.shoot.is_none());
        let one = audio_coverage_args(&[
            "--shoot".into(),
            "S1".into(),
            "--seconds".into(),
            "seconds.json".into(),
        ])
        .expect("one shoot");
        assert_eq!(one.shoot.as_deref(), Some("S1"));
        let missing_seconds =
            audio_coverage_args(&["--shoot".into(), "S1".into()]).expect_err("needs seconds");
        assert!(
            missing_seconds.to_string().contains("--seconds"),
            "{missing_seconds}"
        );
        assert!(audio_coverage_args(&["--verify".into(), "verify.json".into()]).is_err());
    }

    #[test]
    fn audio_scan_only_emits_the_coverage_block_with_coverage() {
        let scanned = course_expert::ScannedAudio {
            seconds: vec![100.0, 101.0],
            health: course_expert::AudioHealth::classify(2, 995_000, 500_000, 2),
        };
        let takes = [course_expert::AudioTake {
            item: Some("skills.template".into()),
            title: Some("Template".into()),
            start: 95.0,
            end: 110.0,
        }];
        let without = scan_output("S1", &scanned, &[], false);
        assert!(without.get("audio").is_none(), "{without}");
        assert_eq!(without["clipping"]["verdict"], "unchecked");
        let with = scan_output("S1", &scanned, &takes, true);
        assert_eq!(with["audio"]["S1"]["seconds"], 2);
        assert_eq!(with["audio"]["S1"]["inTakes"], 1);
    }

    #[test]
    fn the_coverage_block_carries_the_event_array_and_take_match() {
        let seconds = [100.0, 101.0, 200.0];
        let takes = [course_expert::AudioTake {
            item: Some("skills.template".into()),
            title: Some("Template".into()),
            start: 95.0,
            end: 110.0,
        }];
        let block = build_coverage_audio(&seconds, &takes);
        assert_eq!(block.seconds, 3);
        assert_eq!(block.events.len(), 2);
        assert_eq!(block.in_takes, 1);
        assert_eq!(
            block.in_take_events[0].take.title.as_deref(),
            Some("Template")
        );
    }
}
