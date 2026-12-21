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

/// How closely the contact sheet samples the moment, stated to the judge so
/// it does not treat sparse stills as continuous video.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SheetDensity {
    Dense,
    Moderate,
    Sparse,
}

const DENSE_SHEET_SECONDS: f64 = 2.5;
const MODERATE_SHEET_SECONDS: f64 = 6.0;

impl SheetDensity {
    fn for_spacing(spacing: f64) -> Self {
        if spacing <= DENSE_SHEET_SECONDS {
            Self::Dense
        } else if spacing <= MODERATE_SHEET_SECONDS {
            Self::Moderate
        } else {
            Self::Sparse
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Dense => "dense",
            Self::Moderate => "moderate",
            Self::Sparse => "sparse",
        }
    }
}

/// Sampling interval in seconds and density class for a sheet of `columns`
/// still samples spanning `duration` seconds.
fn sheet_density(duration: f64, columns: u32) -> (SheetDensity, f64) {
    let spacing = duration / f64::from(columns.max(1));
    (SheetDensity::for_spacing(spacing), spacing)
}

#[allow(clippy::too_many_arguments)]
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
    columns: u32,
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
    let columns = columns.max(1);
    let column_times = (0..columns)
        .map(|column| format!("{:.1}s", duration * column as f64 / columns as f64))
        .collect::<Vec<_>>()
        .join(", ");
    let (density, spacing) = sheet_density(duration, columns);
    let density_policy = match density {
        SheetDensity::Dense => {
            "Adjacent columns are close enough to confirm visible changes, but each cell is still one sample."
        }
        SheetDensity::Moderate => {
            "Use the transcript phrase timestamps for precise cuts; do not infer unseen action between cells."
        }
        SheetDensity::Sparse => {
            "Sampling is sparse: prefer longer holds, cut on transcript phrase boundaries or a clear change between adjacent columns, and do not guess an in-between instant."
        }
    };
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

    let min_spans = if duration > 8.0 && numbers.len() > 1 {
        format!(
            "This moment is {duration:.1}s: return at least {} contiguous spans covering the whole moment when more than one camera is judged and the material changes (never collapse a multicam moment to one camera), keeping each span on a complete phrase. ",
            (duration / 10.0).ceil().max(2.0) as usize
        )
    } else {
        String::new()
    };
    let density_name = density.name();
    let mut prompt = String::new();
    let _ = write!(
        prompt,
        "You are a live vision-switching director editing a clip. The image has one row per camera (top to bottom: {cam_list}); left-to-right is time across a {duration:.0}s moment: \"{}\". \
         {live}\
         Measured brightness per camera over this span: {brightness}. \
         Sheet columns are at clip-relative times [{column_times}] (column c = duration * c / {columns}, starting at the first frame). The image has {columns} still samples about {spacing:.1}s apart ({density_name} sampling) — it is a contact sheet, not continuous video, so never infer unseen motion between stills. {density_policy} Measured work coverage: {work}. \
         Measured material coverage (higher usually means a closer shot): {coverage}. \
         {roles}\
         Read the speech semantically: detailed handwork words (fold, cut, clip, fringe, petal, stem) prefer the CLOSEST camera only when the wider overhead view cannot show the hands/action clearly; otherwise prefer the WIDER overhead work camera; layout/whole-table words (table, stack, place, tap, arrange, whole) prefer the WIDER overhead camera. \
         The clip's speech, with times in seconds from the clip start:\n{transcript}\n\
         Angle policy — the cut should FOLLOW WHAT IS BEING TALKED ABOUT: when the speech refers to the demonstrated work/materials/steps, prefer a work camera ({work_list}) that shows exactly that; when the speech is general (greetings, backstory, addressing the audience, opinions), prefer CAM {face_cam} so we see the speaker — do not linger on a work shot that is irrelevant to the narration. \
         If the speech describes work but NO work camera actually shows it (empty table, hands out of frame), stay on the speaker — never cut to an empty work shot. \
         When a demonstration ends and the next beat is conversational, enter the speaker shot at the first speech pause rather than holding the work shot. \
         Also avoid CAM {face_cam} holds where the speaking host is looking off to the side (at the monitor beside the camera — visible in the sheet) while talking generally; prefer a work camera for that span. \
         Camera roles: if one row is a tighter close-up of the hands and another is a wide/overhead view of the table, prefer the wide/overhead view when it clearly shows the ongoing hands-on work; use the close-up selectively for a detail beat the overhead cannot show (a hand out of frame or a very fine tool), then return to the overhead or the speaker at a pause. Do not hold the tight close-up across unrelated narration. \
         When a camera's brightness is UNSTABLE, weigh that against what it shows. \
         Cut policy: cut only at transcript phrase boundaries or where adjacent columns clearly show a camera/visibility change; hold a camera through one continuous phrase, keep spans at least 2.0s unless the beat is genuinely shorter, and avoid rapid A-B-A camera flapping. \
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
#[path = "judge_live_tests.rs"]
mod tests;
