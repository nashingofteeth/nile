//! The live visual-angle judge: prompt, `opencode` transport and reply parse.
//!
//! `opencode run --format json` is the only model transport, matching the
//! miner: it owns provider auth and model choice, and nile keeps no HTTP
//! stack. The expert never builds the contact sheet (ffmpeg stays out of
//! experts); it reads a prepared image and asks the model to judge it.
//!
//! The reply is the same `JudgeReply` a fixture yields, so prompt building,
//! transport and planning stay separately testable: a fake `--judge-bin`
//! replays a recorded answer without a model.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use nle_core::{Project, secs_f64};

use crate::candidate::Candidate;
use crate::error::Error;
use crate::frames::{Frame, FrameSet};
use crate::judge::{JudgeReply, camera_assets};
use crate::miner::{parse_stream, run_with_timeout};
use crate::variety::cam_usable;
use crate::visual::PerCam;

/// Where and how to run the live judge.
#[derive(Debug, Clone, PartialEq)]
pub struct JudgeOptions {
    /// Prepared contact sheet: one row per camera, left-to-right in time.
    pub sheet: PathBuf,
    /// Provider/model passed to `opencode run`.
    pub model: String,
    /// Binary to run (`opencode` on `PATH` by default).
    pub bin: PathBuf,
    /// Agent passed to `opencode run` (`general` keeps plan-mode chatter out).
    pub agent: String,
    /// Working directory for the child (the nile project).
    pub dir: PathBuf,
    /// Deadline for one judge call.
    pub timeout: Duration,
}

/// A transcript phrase, in seconds from the candidate start.
struct Phrase {
    start: f64,
    end: f64,
    text: String,
}

fn relative(
    word: &nle_core::Word,
    origin: f64,
    candidate: &Candidate,
) -> Option<(f64, f64, String)> {
    let start = secs_f64(&word.start).max(secs_f64(&candidate.start)) - origin;
    let end = secs_f64(&word.end).min(secs_f64(&candidate.end)) - origin;
    (end > start).then(|| (start, end, word.text.clone()))
}

/// Group words into lines on a short pause or a long line.
fn phrases(candidate: &Candidate) -> Vec<Phrase> {
    let origin = secs_f64(&candidate.start);
    let mut out: Vec<Phrase> = Vec::new();
    for word in &candidate.words {
        let Some((start, end, text)) = relative(word, origin, candidate) else {
            continue;
        };
        match out.last_mut() {
            Some(phrase) if start - phrase.end <= 0.6 && phrase.text.len() + text.len() < 90 => {
                phrase.text.push(' ');
                phrase.text.push_str(&text);
                phrase.end = end;
            }
            _ => out.push(Phrase { start, end, text }),
        }
    }
    out
}

/// The cameras a live judge may name.
///
/// The project must have `CAM n` groups at all; with `--per-cam` the rows are
/// its scored, usable cameras (clipgen's `judgeCams`, independent of per-part
/// window coverage), otherwise every camera group. An empty result means there
/// is no live judge to run and the planner falls back.
pub(crate) fn judge_cameras(
    project: &Project,
    candidate: &Candidate,
    per_cam: &PerCam,
    allowed: &[u32],
) -> Vec<u32> {
    let origin = crate::angles::session_part(project, candidate).map(|(origin, _)| origin);
    let cams = camera_assets(project, origin, candidate, false);
    if cams.is_empty() {
        return Vec::new();
    }
    let mut numbers: Vec<u32> = if per_cam.is_empty() {
        cams.keys().copied().collect()
    } else {
        // A dead input is not an angle, but a usable camera with a short part
        // is still a sheet row: the sheet builder does not filter coverage.
        per_cam
            .keys()
            .copied()
            .filter(|cam| cam_usable(per_cam, *cam))
            .collect()
    };
    if !allowed.is_empty() {
        numbers.retain(|cam| allowed.contains(cam));
    }
    numbers
}

fn mean_and_spread(values: &[f64]) -> Option<(f64, f64)> {
    if values.is_empty() {
        return None;
    }
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let min = values.iter().copied().fold(f64::INFINITY, f64::min);
    let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    Some((mean, max - min))
}

fn material_fact(cam: u32, frames: &[Frame]) -> String {
    let values: Vec<f64> = frames
        .iter()
        .filter_map(|frame| frame.material.as_ref().and_then(|point| point.frac))
        .collect();
    if values.is_empty() {
        return format!("CAM {cam}: n/a");
    }
    let mean = values.iter().sum::<f64>() / values.len() as f64 * 100.0;
    format!("CAM {cam}: {mean:.0}%")
}

fn brightness_fact(cam: u32, frames: &FrameSet, per_cam: &PerCam) -> String {
    let samples: Vec<f64> = frames
        .get(&cam)
        .into_iter()
        .flatten()
        .filter_map(|frame| frame.luma3)
        .map(|[left, centre, right]| (left + centre + right) / 3.0)
        .filter(|value| value.is_finite())
        .collect();
    if samples.len() >= 3
        && let Some((mean, spread)) = mean_and_spread(&samples)
    {
        let unstable = if spread > 30.0 { " (UNSTABLE)" } else { "" };
        return format!(
            "CAM {cam}: brightness {mean:.0} \u{b1}{:.0}{unstable}",
            spread / 2.0
        );
    }
    match per_cam.get(&cam) {
        Some(score) => format!("CAM {cam}: brightness {:.0}", score.luma),
        None => format!("CAM {cam}: brightness n/a"),
    }
}

fn work_fact(cam: u32, frames: &[Frame]) -> String {
    if frames.is_empty() {
        return format!("CAM {cam}: work n/a");
    }
    let material: Vec<f64> = frames
        .iter()
        .filter_map(|frame| frame.material.as_ref())
        .filter(|point| point.x.is_some() && point.frac.unwrap_or(0.0) >= 0.0015)
        .filter_map(|point| point.x)
        .collect();
    if material.is_empty() {
        return format!("CAM {cam}: work not detected");
    }
    let mut xs = material.clone();
    xs.sort_by(f64::total_cmp);
    let median = xs[xs.len() / 2];
    format!(
        "CAM {cam}: work in {:.0}% of frames at x\u{2248}{:.0}%",
        material.len() as f64 / frames.len() as f64 * 100.0,
        median * 100.0
    )
}

/// Build the reviewer prompt for one candidate.
pub(crate) fn judge_prompt(
    project: &Project,
    candidate: &Candidate,
    per_cam: &PerCam,
    frames: &FrameSet,
    face_cam: u32,
    work_cams: [u32; 2],
    directives: &[String],
    allowed: &[u32],
) -> String {
    let origin = crate::angles::session_part(project, candidate).map(|(origin, _)| origin);
    let cams = camera_assets(project, origin, candidate, false);
    let numbers = judge_cameras(project, candidate, per_cam, allowed);
    let cam_list = if numbers.is_empty() {
        "(none)".to_string()
    } else {
        numbers
            .iter()
            .map(|cam| format!("CAM {cam}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let live_cam = cams
        .iter()
        .find(|(_, asset)| **asset == candidate.asset)
        .map(|(cam, _)| *cam);
    let judged = live_cam.filter(|cam| numbers.contains(cam));
    let live = match (live_cam, judged) {
        (Some(cam), Some(_)) => format!("The live cut inside this clip is: CAM {cam}. "),
        (Some(cam), None) => format!(
            "The live cut inside this clip is: CAM {cam}, which is not in the judged rows. "
        ),
        // A selection pointing at the flattened programme has no camera in the
        // project's groups; naming its file would invite the model to "keep"
        // something it cannot see.
        (None, _) => {
            "The live cut inside this clip is not one of the project's camera assets. ".to_string()
        }
    };
    let keep_live = if judged.is_some() {
        "Keep the live angle by default when it already matches, and keep the clip MULTICAM — never collapse it to a single camera."
    } else {
        "Keep the clip MULTICAM — never collapse it to a single camera."
    };
    let work_list = work_cams
        .iter()
        .map(|cam| format!("CAM{cam}"))
        .collect::<Vec<_>>()
        .join("/");
    let brightness = numbers
        .iter()
        .map(|cam| brightness_fact(*cam, frames, per_cam))
        .collect::<Vec<_>>()
        .join(" \u{b7} ");
    let work = numbers
        .iter()
        .map(|cam| work_fact(*cam, frames.get(cam).map(Vec::as_slice).unwrap_or(&[])))
        .collect::<Vec<_>>()
        .join(" \u{b7} ");
    let coverage = numbers
        .iter()
        .map(|cam| material_fact(*cam, frames.get(cam).map(Vec::as_slice).unwrap_or(&[])))
        .collect::<Vec<_>>()
        .join(" \u{b7} ");
    let mean_material = |cam: u32| -> Option<f64> {
        let values: Vec<f64> = frames
            .get(&cam)
            .into_iter()
            .flatten()
            .filter_map(|frame| frame.material.as_ref().and_then(|point| point.frac))
            .collect();
        (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
    };
    let mut ranked: Vec<(u32, f64)> = numbers
        .iter()
        .filter_map(|cam| mean_material(*cam).map(|mean| (*cam, mean)))
        .collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    let roles = match (ranked.first(), ranked.last()) {
        (Some((closest, _)), Some((widest, _))) if closest != widest => format!(
            "Measured roles: CAM {closest} is the closest detail camera; CAM {widest} is the widest work view; CAM {face_cam} is the face camera. "
        ),
        _ => String::new(),
    };
    let duration = secs_f64(&candidate.end) - secs_f64(&candidate.start);
    let transcript = phrases(candidate)
        .iter()
        .map(|phrase| format!("[{:.1}-{:.1}s] {}", phrase.start, phrase.end, phrase.text))
        .collect::<Vec<_>>()
        .join("\n");
    let human = if directives.is_empty() {
        String::new()
    } else {
        format!(
            "HUMAN DIRECTIVES for this clip (authoritative — apply where they apply, in preference to the policy above):\n{}\n",
            directives
                .iter()
                .map(|rule| format!("- {rule}"))
                .collect::<Vec<_>>()
                .join("\n")
        )
    };

    let min_spans = if duration > 8.0 {
        format!(
            "This moment is {duration:.0}s: return at least {} contiguous spans covering the whole moment (no single span for the whole clip) when more than one camera is judged. ",
            (duration / 8.0).ceil() as usize
        )
    } else {
        String::new()
    };
    let mut prompt = String::new();
    let _ = write!(
        prompt,
        "You are a live vision-switching director editing a clip. The image has one row per camera (top to bottom: {cam_list}); left-to-right is time across a {duration:.0}s moment: \"{}\". \
         {live}\
         Measured brightness per camera over this span: {brightness}. \
         Sheet columns are evenly spaced from the clip start. Measured work coverage: {work}. \
         Measured material coverage (higher usually means a closer shot): {coverage}. \
         {roles}\
         Read the speech semantically: detailed handwork words (fold, cut, clip, fringe, petal, stem) prefer the CLOSEST camera; layout/whole-table words (table, stack, place, tap, arrange, whole) prefer the WIDER overhead camera. \
         The clip's speech, with times in seconds from the clip start:\n{transcript}\n\
         Angle policy — the cut should FOLLOW WHAT IS BEING TALKED ABOUT: when the speech refers to the demonstrated work/materials/steps, prefer a work camera ({work_list}) that shows exactly that; when the speech is general (greetings, backstory, addressing the audience, opinions), prefer CAM {face_cam} so we see the speaker — do not linger on a work shot that is irrelevant to the narration. \
         If the speech describes work but NO work camera actually shows it (empty table, hands out of frame), stay on the speaker — never cut to an empty work shot. \
         When a demonstration ends and the next beat is conversational, enter the speaker shot at the first speech pause rather than holding the work shot. \
         Also avoid CAM {face_cam} holds where the speaking host is looking off to the side (at the monitor beside the camera — visible in the sheet) while talking generally; prefer a work camera for that span. \
         Camera roles: if one row is a tighter close-up of the hands and another is a wide/overhead view of the table, use the close-up for detailed handwork (folding, clipping, cutting) and the wide/overhead only for layout or when the whole table genuinely matters. Do not hold the overhead view for a close-up beat. \
         When a camera's brightness is UNSTABLE, weigh that against what it shows. \
         {keep_live} {min_spans}\
         {human}\
         Return ONLY JSON, no explanation: {{\"best_cam\":N,\"confidence\":0-1,\"reason\":string,\"reject_flags\":[],\"speaker_side\":\"left\"|\"right\"|\"center\"|null,\"spans\":[{{\"start\":S,\"end\":E,\"cam\":N,\"reason\":string}}]}} \
         where each `spans` entry is in seconds FROM THE CLIP START (0 = the first frame of this moment, never source timecode); an empty list means \"propose no angle change\" (the planner then falls back to its deterministic plan).",
        candidate.label(),
    );
    prompt
}

/// Extract the first balanced JSON object, tolerating prose or a code fence.
///
/// A greedy `{`..`}` would span two back-to-back answers; models sometimes
/// emit a second object in a later text part.
pub(crate) fn first_json_object(text: &str) -> Option<&str> {
    let start = text.find('{')?;
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (offset, ch) in text[start..].char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&text[start..=start + offset]);
                }
            }
            _ => {}
        }
    }
    None
}

/// Ask the live judge for one reply.
pub(crate) fn run_live_judge(judge: &JudgeOptions, prompt: &str) -> Result<JudgeReply, Error> {
    let mut command = Command::new(&judge.bin);
    // Pin the judge to the nile project (opencode v2 selects its project from
    // cwd) so a coding agent cannot wander into whatever repo the caller ran
    // from instead of answering the prompt.
    command.current_dir(&judge.dir);
    // Pin the judge to the image: a coding agent with repo access must not
    // wander into the project instead of answering the prompt.
    let ask = format!(
        "Do not use any tools. Do not read, list, or search any files. Judge ONLY the attached image. {prompt}"
    );
    command
        .arg("run")
        .arg(ask)
        .arg("--model")
        .arg(&judge.model)
        .arg("--format")
        .arg("json")
        .arg("-f")
        .arg(&judge.sheet)
        .arg("--agent")
        .arg(&judge.agent);
    let stdout = run_with_timeout(command, judge.timeout)?;
    let text = parse_stream(&stdout).text;
    let json = first_json_object(&text)
        .ok_or_else(|| Error::Mining("the judge returned no JSON object".into()))?;
    let reply: JudgeReply = serde_json::from_str(json)
        .map_err(|error| Error::Mining(format!("judge reply did not parse: {error}")))?;
    if reply.best_cam.is_none() && reply.spans.is_empty() && !reply.segments.is_empty() {
        return Err(Error::Mining(
            "judge reply has only segments; only best_cam/spans are mapped".into(),
        ));
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::media::{RawFormat, RawProbe, RawStream};
    use nle_core::timeline::{Clip, Segment, TrackKind};
    use nle_core::{Asset, MediaGroup, MediaPart, Seconds, Word};
    use std::collections::BTreeMap;

    use crate::candidate::{Candidate, CandidateSource, SelectOptions};

    fn asset(id: u32, name: &str) -> Asset {
        Asset {
            id,
            path: name.into(),
            probe: RawProbe {
                streams: vec![RawStream {
                    index: 0,
                    codec_type: Some("video".into()),
                    width: Some(320),
                    height: Some(240),
                    r_frame_rate: Some("30/1".into()),
                    ..RawStream::default()
                }],
                format: RawFormat {
                    duration: Some("60".into()),
                    ..RawFormat::default()
                },
            },
        }
    }

    fn part(asset: u32) -> MediaPart {
        MediaPart {
            asset,
            group_start: Seconds::from_integer(0),
            file_start: Seconds::from_integer(0),
            duration: Seconds::from_integer(60),
        }
    }

    fn project() -> Project {
        let mut project = Project::new();
        project.active_sequence_mut().fps = Some(Seconds::from_integer(30));
        for (id, name) in [(1, "a.mp4"), (2, "b.mp4"), (3, "c.mp4")] {
            project.media.push(asset(id, name));
        }
        for cam in 1..=3 {
            project
                .groups
                .push(MediaGroup::new(cam, format!("CAM {cam}"), vec![part(cam)]));
        }
        project
            .active_sequence_mut()
            .timeline
            .add_track(TrackKind::Video);
        project.active_sequence_mut().timeline.tracks[0]
            .segments
            .push(Segment::Clip(Clip::new(
                1,
                1,
                Seconds::from_integer(0),
                Seconds::from_integer(60),
            )));
        project
    }

    fn candidate() -> Candidate {
        Candidate {
            asset: 1,
            asset_name: "a.mp4".into(),
            start: Seconds::from_integer(10),
            end: Seconds::from_integer(20),
            moments: Vec::new(),
            words: vec![
                Word {
                    text: "hello".into(),
                    start: Seconds::new(50, 5),
                    end: Seconds::new(21, 2),
                },
                Word {
                    text: "work".into(),
                    start: Seconds::new(106, 10),
                    end: Seconds::from_integer(11),
                },
                Word {
                    text: "again".into(),
                    start: Seconds::from_integer(15),
                    end: Seconds::new(77, 5),
                },
            ],
            score: 1,
            rationale: "test".into(),
            source: CandidateSource::Selection,
        }
    }

    fn per_cam() -> PerCam {
        BTreeMap::from([
            (
                1,
                crate::visual::CamScore {
                    luma: 100.0,
                    motion: 1.0,
                    frames: 10,
                    ..Default::default()
                },
            ),
            (
                2,
                crate::visual::CamScore {
                    luma: 90.0,
                    motion: 1.0,
                    frames: 10,
                    ..Default::default()
                },
            ),
            (
                3,
                crate::visual::CamScore {
                    luma: 80.0,
                    motion: 1.0,
                    frames: 10,
                    ..Default::default()
                },
            ),
        ])
    }

    fn material_frame(cam: u32, t: f64) -> Frame {
        Frame {
            cam: Some(cam),
            t: Some(t),
            material: Some(crate::frames::Point {
                x: Some(0.5),
                y: None,
                frac: Some(0.01),
            }),
            ..Frame::default()
        }
    }

    #[test]
    fn the_prompt_names_cameras_work_live_cut_and_speech() {
        let mut frames = FrameSet::new();
        frames.insert(2, vec![material_frame(2, 10.0), material_frame(2, 11.0)]);
        let prompt = judge_prompt(
            &project(),
            &candidate(),
            &per_cam(),
            &frames,
            1,
            [2, 3],
            &[],
            &[],
        );
        assert!(
            prompt.contains("top to bottom: CAM 1, CAM 2, CAM 3"),
            "{prompt}"
        );
        assert!(
            prompt.contains("The live cut inside this clip is: CAM 1"),
            "{prompt}"
        );
        assert!(prompt.contains("Camera roles:"), "{prompt}");
        assert!(prompt.contains("Measured material coverage"), "{prompt}");
        assert!(prompt.contains("prefer the CLOSEST camera"), "{prompt}");
        assert!(
            prompt.contains("return at least 2 contiguous spans"),
            "a 10 s moment must ask for multiple spans: {prompt}"
        );
        assert!(
            prompt.contains("CAM 2: work in 100% of frames at x≈50%"),
            "{prompt}"
        );
        assert!(prompt.contains("[0.0-1.0s] hello work"), "{prompt}");
        assert!(prompt.contains("[5.0-5.4s] again"), "{prompt}");
        assert!(prompt.contains("Return ONLY JSON"), "{prompt}");
    }

    #[test]
    fn brightness_uses_frames_then_the_score() {
        let mut frames = FrameSet::new();
        frames.insert(
            3,
            (10..14)
                .map(|t| Frame {
                    cam: Some(3),
                    t: Some(t as f64),
                    luma3: Some([40.0, 40.0, 40.0]),
                    ..Frame::default()
                })
                .collect(),
        );
        assert_eq!(
            brightness_fact(3, &frames, &per_cam()),
            "CAM 3: brightness 40 ±0"
        );
        assert_eq!(
            brightness_fact(1, &frames, &per_cam()),
            "CAM 1: brightness 100"
        );
        assert_eq!(
            brightness_fact(9, &frames, &per_cam()),
            "CAM 9: brightness n/a"
        );
    }

    #[test]
    fn first_json_object_skips_prose_and_stops_at_the_first_answer() {
        let text =
            "thinking\n```json\n{\"best_cam\":2,\"reason\":\"a } brace\"}\n```\n{\"best_cam\":3}";
        assert_eq!(
            first_json_object(text),
            Some("{\"best_cam\":2,\"reason\":\"a } brace\"}")
        );
        assert_eq!(first_json_object("no object"), None);
        assert_eq!(first_json_object("{\"cam\":1"), None);
    }

    #[cfg(unix)]
    fn fake_judge(dir: &std::path::Path, answer: &str) -> JudgeOptions {
        use std::os::unix::fs::PermissionsExt;

        let bin = dir.join("judge.sh");
        std::fs::write(
            &bin,
            format!(
                "#!/bin/sh\n\
                 [ \"$1\" = run ] || exit 3\n\
                 pwd > \"{}\"\n\
                 case \" $* \" in *\" -f \"*) ;; *) exit 4;; esac\n\
                 cat \"{}\"\n",
                dir.join("cwd.txt").display(),
                dir.join("reply.ndjson").display()
            ),
        )
        .expect("script");
        let mut permissions = std::fs::metadata(&bin).expect("stat").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&bin, permissions).expect("chmod");
        let event = serde_json::json!({"type": "text", "part": {"text": answer}}).to_string();
        std::fs::write(dir.join("reply.ndjson"), format!("{event}\n")).expect("reply");
        let sheet = dir.join("sheet.jpg");
        std::fs::write(&sheet, b"not an image").expect("sheet");
        JudgeOptions {
            sheet,
            model: "test/model".into(),
            bin,
            agent: "general".into(),
            dir: dir.to_path_buf(),
            timeout: Duration::from_secs(10),
        }
    }

    #[cfg(unix)]
    fn live_options(judge: JudgeOptions) -> SelectOptions {
        SelectOptions {
            angles: true,
            judge: Some(judge),
            ..SelectOptions::default()
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_live_judge_reply_is_clip_relative() {
        let dir = tempfile::tempdir().expect("temp dir");
        let options = live_options(fake_judge(
            dir.path(),
            r#"{"best_cam":1,"spans":[{"start":0,"end":5,"cam":3},{"start":5,"end":10,"cam":1}]}"#,
        ));
        let spans = crate::plan::planned_angles(&project(), &candidate(), &options).expect("plan");
        assert_eq!(spans.len(), 2, "{spans:?}");
        assert_eq!(
            (spans[0].asset, spans[0].start, spans[0].end),
            (3, Seconds::from_integer(10), Seconds::from_integer(15))
        );
        assert_eq!(
            (spans[1].asset, spans[1].start, spans[1].end),
            (1, Seconds::from_integer(15), Seconds::from_integer(20))
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_fake_judge_binary_plans_its_reply() {
        let dir = tempfile::tempdir().expect("temp dir");
        let options = live_options(fake_judge(dir.path(), r#"{"best_cam":3,"reason":"fake"}"#));
        let spans = crate::plan::planned_angles(&project(), &candidate(), &options).expect("plan");
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].asset, 3);
        let cwd = std::fs::read_to_string(dir.path().join("cwd.txt")).expect("cwd");
        assert_eq!(
            std::fs::canonicalize(cwd.trim()).expect("canonical cwd"),
            std::fs::canonicalize(dir.path()).expect("canonical dir")
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_empty_keep_reply_falls_back_like_a_fixture() {
        let dir = tempfile::tempdir().expect("temp dir");
        let options = live_options(fake_judge(
            dir.path(),
            r#"{"best_cam":null,"reason":"keep","spans":[],"segments":[]}"#,
        ));
        let spans = crate::plan::planned_angles(&project(), &candidate(), &options).expect("plan");
        let expected = crate::angles::plan_angles(&project(), &candidate(), options.angle_hold);
        let key = |span: &crate::angles::AngleSpan| (span.asset, span.start, span.end);
        assert!(
            !expected.is_empty(),
            "the base clip gives the fallback a plan"
        );
        assert_eq!(
            spans.iter().map(key).collect::<Vec<_>>(),
            expected.iter().map(key).collect::<Vec<_>>()
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_all_dead_camera_set_is_not_judged() {
        let dir = tempfile::tempdir().expect("temp dir");
        let per_cam = dir.path().join("per-cam.json");
        std::fs::write(
            &per_cam,
            r#"{"per_cam":{
              "1":{"score":0.1,"sharp":1,"luma":10,"frames_with_face":0,"frames":10,"motion":0},
              "2":{"score":0.1,"sharp":1,"luma":10,"frames_with_face":0,"frames":10,"motion":0}
            }}"#,
        )
        .expect("per-cam");
        let options = SelectOptions {
            angles: true,
            per_cam: Some(per_cam),
            judge: Some(JudgeOptions {
                sheet: dir.path().join("sheet.jpg"),
                model: "test/model".into(),
                bin: dir.path().join("missing-judge"),
                agent: "general".into(),
                dir: dir.path().to_path_buf(),
                timeout: Duration::from_secs(10),
            }),
            ..SelectOptions::default()
        };
        let spans = crate::plan::planned_angles(&project(), &candidate(), &options)
            .expect("fallback, not a model call");
        let expected = crate::angles::plan_angles(&project(), &candidate(), options.angle_hold);
        assert!(
            !expected.is_empty(),
            "the base clip gives the fallback a plan"
        );
        let key = |span: &crate::angles::AngleSpan| (span.asset, span.start, span.end);
        assert_eq!(
            spans.iter().map(key).collect::<Vec<_>>(),
            expected.iter().map(key).collect::<Vec<_>>()
        );
    }

    #[cfg(unix)]
    #[test]
    fn null_reply_fields_are_tolerated() {
        let dir = tempfile::tempdir().expect("temp dir");
        let options = live_options(fake_judge(
            dir.path(),
            r#"{"best_cam":3,"reason":null,"spans":null,"reject_flags":null}"#,
        ));
        let spans = crate::plan::planned_angles(&project(), &candidate(), &options).expect("plan");
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].asset, 3);
    }

    #[cfg(unix)]
    #[test]
    fn a_segments_only_live_reply_is_refused() {
        let dir = tempfile::tempdir().expect("temp dir");
        let options = live_options(fake_judge(
            dir.path(),
            r#"{"best_cam":null,"spans":[],"segments":[{"index":0,"cam":3}]}"#,
        ));
        let error = crate::plan::planned_angles(&project(), &candidate(), &options)
            .expect_err("segments-only");
        assert!(error.to_string().contains("segments"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn a_project_without_cam_groups_is_not_judged() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut plain = Project::new();
        plain.active_sequence_mut().fps = Some(Seconds::from_integer(30));
        plain.media.push(asset(1, "a.mp4"));
        plain.media.push(asset(2, "b.mp4"));
        plain
            .active_sequence_mut()
            .timeline
            .add_track(TrackKind::Video);
        plain.active_sequence_mut().timeline.tracks[0]
            .segments
            .push(Segment::Clip(Clip::new(
                1,
                1,
                Seconds::from_integer(0),
                Seconds::from_integer(60),
            )));
        let options = SelectOptions {
            angles: true,
            judge: Some(JudgeOptions {
                sheet: dir.path().join("sheet.jpg"),
                model: "test/model".into(),
                bin: dir.path().join("missing-judge"),
                agent: "general".into(),
                dir: dir.path().to_path_buf(),
                timeout: Duration::from_secs(10),
            }),
            ..SelectOptions::default()
        };
        let spans = crate::plan::planned_angles(&plain, &candidate(), &options)
            .expect("fallback, not a model call");
        let expected = crate::angles::plan_angles(&plain, &candidate(), options.angle_hold);
        assert!(
            !expected.is_empty(),
            "the base clip gives the fallback a plan"
        );
        let key = |span: &crate::angles::AngleSpan| (span.asset, span.start, span.end);
        assert_eq!(
            spans.iter().map(key).collect::<Vec<_>>(),
            expected.iter().map(key).collect::<Vec<_>>()
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_failing_judge_names_the_configured_binary() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("temp dir");
        let bin = dir.path().join("bad-judge");
        std::fs::write(&bin, "#!/bin/sh\nexit 3\n").expect("script");
        let mut permissions = std::fs::metadata(&bin).expect("stat").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&bin, permissions).expect("chmod");
        let sheet = dir.path().join("sheet.jpg");
        std::fs::write(&sheet, b"not an image").expect("sheet");
        let judge = JudgeOptions {
            sheet,
            model: "test/model".into(),
            bin,
            agent: "general".into(),
            dir: dir.path().to_path_buf(),
            timeout: Duration::from_secs(10),
        };
        let error = run_live_judge(&judge, "prompt").expect_err("failed child");
        assert!(error.to_string().contains("bad-judge exited"), "{error}");
    }

    #[test]
    fn judge_cameras_skip_dead_cams_but_keep_partial_rows() {
        let mut per_cam = per_cam();
        per_cam.get_mut(&2).expect("cam 2").luma = 10.0;
        assert_eq!(
            judge_cameras(&project(), &candidate(), &per_cam, &[]),
            vec![1, 3]
        );
        per_cam.get_mut(&1).expect("cam 1").luma = 10.0;
        per_cam.get_mut(&3).expect("cam 3").luma = 10.0;
        assert!(judge_cameras(&project(), &candidate(), &per_cam, &[]).is_empty());

        // A usable camera with a short part is still a sheet row; clipgen's
        // judgeCams do not filter range coverage.
        let mut short = project();
        short.groups[0].parts[0] = MediaPart {
            asset: 1,
            group_start: Seconds::from_integer(0),
            file_start: Seconds::from_integer(0),
            duration: Seconds::from_integer(5),
        };
        let one = BTreeMap::from([(
            1,
            crate::visual::CamScore {
                luma: 100.0,
                motion: 1.0,
                ..Default::default()
            },
        )]);
        assert_eq!(judge_cameras(&short, &candidate(), &one, &[]), vec![1]);
        let prompt = judge_prompt(
            &short,
            &candidate(),
            &one,
            &FrameSet::new(),
            1,
            [2, 3],
            &[],
            &[],
        );
        assert!(
            prompt.contains("The live cut inside this clip is: CAM 1. "),
            "{prompt}"
        );

        // A project with no `CAM n` groups has no rows, even with scores.
        let mut plain = Project::new();
        plain.active_sequence_mut().fps = Some(Seconds::from_integer(30));
        plain.media.push(asset(1, "a.mp4"));
        assert!(judge_cameras(&plain, &candidate(), &PerCam::new(), &[]).is_empty());
        assert!(judge_cameras(&plain, &candidate(), &one, &[]).is_empty());
    }

    #[test]
    fn the_judge_allowlist_excludes_holding_slides() {
        let mut project = project();
        project.media.push(asset(8, "slide.mp4"));
        project
            .groups
            .push(MediaGroup::new(8, "CAM 8", vec![part(8)]));
        let allowed = [1, 2, 3, 4];
        assert_eq!(
            judge_cameras(&project, &candidate(), &PerCam::new(), &allowed),
            vec![1, 2, 3]
        );
        let prompt = judge_prompt(
            &project,
            &candidate(),
            &PerCam::new(),
            &FrameSet::new(),
            1,
            [2, 3],
            &[],
            &allowed,
        );
        assert!(!prompt.contains("CAM 8"), "{prompt}");

        // A reply that names the excluded slide is not an angle.
        let reply = crate::judge::JudgeReply {
            best_cam: Some(8),
            confidence: None,
            reason: String::new(),
            spans: Vec::new(),
            segments: Vec::new(),
            reject_flags: Vec::new(),
        };
        let spans = crate::judge::plan_judged_angles_full(
            &project,
            &candidate(),
            &reply,
            &PerCam::new(),
            [2, 3],
            &FrameSet::new(),
            1,
            &allowed,
            true,
            false,
        );
        assert!(spans.is_empty(), "an excluded slide is not an angle");
    }

    #[test]
    fn a_programme_candidate_is_not_named_as_a_camera() {
        let mut project = project();
        project.media.push(asset(4, "programme.mp4"));
        project
            .groups
            .push(MediaGroup::new(4, "PRG", vec![part(4)]));
        let mut candidate = candidate();
        candidate.asset = 4;
        candidate.asset_name = "programme.mp4".into();
        let prompt = judge_prompt(
            &project,
            &candidate,
            &per_cam(),
            &FrameSet::new(),
            1,
            [2, 3],
            &[],
            &[],
        );
        assert!(
            prompt.contains("not one of the project's camera assets"),
            "{prompt}"
        );
        assert!(!prompt.contains("CAM programme.mp4"), "{prompt}");
    }

    #[test]
    fn a_dead_live_camera_is_not_called_a_programme() {
        let mut per_cam = per_cam();
        per_cam.get_mut(&1).expect("cam 1").luma = 10.0;
        let prompt = judge_prompt(
            &project(),
            &candidate(),
            &per_cam,
            &FrameSet::new(),
            1,
            [2, 3],
            &[],
            &[],
        );
        assert!(
            prompt.contains(
                "The live cut inside this clip is: CAM 1, which is not in the judged rows."
            ),
            "{prompt}"
        );
        assert!(!prompt.contains("camera assets"), "{prompt}");
    }

    #[test]
    fn human_directives_reach_the_live_prompt() {
        let prompt = judge_prompt(
            &project(),
            &candidate(),
            &per_cam(),
            &FrameSet::new(),
            1,
            [2, 3],
            &["keep CAM 2 on the host".into()],
            &[],
        );
        assert!(
            prompt.contains("HUMAN DIRECTIVES") && prompt.contains("- keep CAM 2 on the host"),
            "{prompt}"
        );
    }
    #[cfg(unix)]
    #[test]
    fn a_composite_judges_each_moment_with_its_own_sheet() {
        let first = tempfile::tempdir().expect("first dir");
        let second = tempfile::tempdir().expect("second dir");
        let options = SelectOptions {
            angles: true,
            moment_judges: vec![
                fake_judge(
                    first.path(),
                    r#"{"best_cam":null,"spans":[{"start":0,"end":5,"cam":3}]}"#,
                ),
                fake_judge(second.path(), r#"{"best_cam":1}"#),
            ],
            ..SelectOptions::default()
        };
        let mut candidate = candidate();
        candidate.start = Seconds::from_integer(10);
        candidate.end = Seconds::from_integer(25);
        candidate.moments = vec![
            crate::candidate::CandidateMoment {
                start: Seconds::from_integer(10),
                end: Seconds::from_integer(15),
            },
            crate::candidate::CandidateMoment {
                start: Seconds::from_integer(20),
                end: Seconds::from_integer(25),
            },
        ];
        let spans = crate::plan::planned_angles(&project(), &candidate, &options).expect("plan");
        assert_eq!(spans.len(), 2, "{spans:?}");
        assert_eq!(
            (spans[0].asset, spans[0].start, spans[0].end),
            (3, Seconds::from_integer(10), Seconds::from_integer(15))
        );
        assert_eq!(
            (spans[1].asset, spans[1].start, spans[1].end),
            (1, Seconds::from_integer(20), Seconds::from_integer(25))
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_composite_with_the_wrong_number_of_sheets_is_refused() {
        let dir = tempfile::tempdir().expect("dir");
        let options = SelectOptions {
            angles: true,
            moment_judges: vec![fake_judge(dir.path(), r#"{"best_cam":1}"#)],
            ..SelectOptions::default()
        };
        let mut candidate = candidate();
        candidate.moments = vec![
            crate::candidate::CandidateMoment {
                start: Seconds::from_integer(10),
                end: Seconds::from_integer(15),
            },
            crate::candidate::CandidateMoment {
                start: Seconds::from_integer(20),
                end: Seconds::from_integer(25),
            },
        ];
        let error = crate::plan::planned_angles(&project(), &candidate, &options)
            .expect_err("one sheet cannot judge two moments");
        assert!(
            error.to_string().contains("one --judge-sheet per moment"),
            "{error}"
        );
    }
}
