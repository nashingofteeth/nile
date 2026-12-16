//! Speaker-aware crop hints, seats and correction crop-side overrides.

use nle_core::{Project, Seconds, secs_f64};

use super::crop_plan::CropHint;
use crate::candidate::{Candidate, SelectOptions};
use crate::error::Error;
use crate::frames::{FrameSet, read_frames};
use crate::speakers::{Side, dominant_side, read_speaker_map, read_turns, speaker_side_map};
use crate::subjects::{Seats, Subjects, read_subjects, subjects_from_frames};

/// Work cameras follow their own moving hands; only the face camera takes the
/// diarized speaker side and turns. Applying the speaker side to the table
/// view made the overhead crop chase the speaker's seat instead of the work.
pub(crate) fn crop_side_and_turns(
    cam: u32,
    face_cam: u32,
    speaker_side: Option<Side>,
    work_side: Option<Side>,
    speaker_segments: &[(Seconds, Seconds, Side)],
) -> (Option<Side>, &[(Seconds, Seconds, Side)]) {
    if cam == face_cam {
        (speaker_side, speaker_segments)
    } else {
        (work_side, &[])
    }
}

/// Override the per-turn crop side where a correction pin asks for one
/// (e.g. "put cam 1 shot in this gap cropped to left side person").
pub(crate) fn apply_pin_crop_sides(
    project: &Project,
    hint: &mut CropHint,
    candidate: &Candidate,
    corrections: &crate::pins::Corrections,
    active: Option<u32>,
) {
    let mut pins: Vec<_> = corrections
        .pins
        .iter()
        .filter(|pin| {
            crate::pins::sequence_applies(project, active, pin.sequence)
                && pin
                    .crop_side
                    .is_some_and(|side| matches!(side, Side::Left | Side::Right))
        })
        .collect();
    if pins.is_empty() {
        return;
    }
    pins.sort_by(|left, right| left.start.total_cmp(&right.start));
    for pin in pins {
        let Some(side) = pin.crop_side else {
            continue;
        };
        for (candidate_start, candidate_end) in candidate.spans() {
            let start = secs_f64(&candidate_start).max(pin.start);
            let end = secs_f64(&candidate_end).min(pin.end);
            if end <= start {
                continue;
            }
            let start = seconds_from_f64(start);
            let end = seconds_from_f64(end);
            let mut segments = Vec::with_capacity(hint.segments.len() + 1);
            for (old_start, old_end, old_side) in hint.segments.drain(..) {
                if old_end <= start || old_start >= end {
                    segments.push((old_start, old_end, old_side));
                    continue;
                }
                if old_start < start {
                    segments.push((old_start, start, old_side));
                }
                if old_end > end {
                    segments.push((end, old_end, old_side));
                }
            }
            segments.push((start, end, side));
            segments.sort_by(|left, right| left.0.cmp(&right.0));
            hint.segments = segments;
        }
        if hint.side.is_none() {
            hint.side = Some(side);
        }
    }
}

/// Whether sampled rows carry any signal the visual backstops consume.
pub(crate) fn frames_have_signal(frames: &FrameSet) -> bool {
    frames.values().flatten().any(|frame| {
        frame.vivid.is_some()
            || frame.material.is_some()
            || frame.subject.is_some()
            || frame.luma3.is_some()
            || frame
                .faces
                .iter()
                .any(|face| face.yaw.is_some() || face.mar.is_some())
    })
}

/// The speaker side for the candidate window, the matching show seat, and the
/// per-turn seat timeline.
///
/// All are empty without `--turns`, below the confidence floor, or when the
/// dominant turn is off screen; a seat also needs the candidate's camera to be
/// named in a `CAM n` group. Diarized turns are on the mic/show clock while
/// the candidate window is on the camera file clock, so both are mapped
/// through the asset's shared part offset; parts that disagree leave the crop
/// unsteered rather than pan to the wrong seat.
pub(crate) fn planned_speaker_crop(
    project: &Project,
    candidate: &Candidate,
    options: &SelectOptions,
) -> Result<CropHint, Error> {
    let Some(path) = &options.turns else {
        return Ok(CropHint::default());
    };
    let Some(offset) = crate::angles::show_offset(project, candidate.asset) else {
        return Ok(CropHint::default());
    };
    // Diarized turns are on the mic/show clock; the frames and the candidate
    // are on the camera file clock. Shift the turns once so both the side map
    // (which aligns turn windows with sampled faces) and the pan timeline read
    // the same clock.
    let offset = secs_f64(&offset);
    let mut turns = read_turns(path)?;
    for turn in &mut turns {
        turn.start -= offset;
        turn.end -= offset;
    }
    let frames = match &options.frames {
        Some(path) => read_frames(path)?,
        None => FrameSet::new(),
    };
    // Sparse `clipgen cv` rows can carry luma/activity but no work boxes,
    // faces or luma3. Feeding those to the backstops would read "no data" as
    // "empty shot" and re-angle every work span to the face camera, merging a
    // judged multicam plan into one shot. Only run the backstops when the
    // rows actually carry a signal they consume.
    let frames = if frames_have_signal(&frames) {
        frames
    } else {
        FrameSet::new()
    };
    let map = match &options.speakers {
        Some(path) => {
            let mut map = read_speaker_map(path)?;
            for (speaker, side) in &options.speaker_pins {
                if side.is_pin() {
                    map.side_map.insert(speaker.clone(), *side);
                    map.confidence = map.confidence.max(crate::speakers::CONFIDENCE_FLOOR);
                }
            }
            map
        }
        None => speaker_side_map(&turns, &frames, &options.speaker_pins),
    };
    let side = dominant_side(
        &turns,
        &map,
        secs_f64(&candidate.start),
        secs_f64(&candidate.end),
    );
    let show = match &options.subjects {
        Some(path) => Some(read_subjects(path)?),
        None => None,
    };
    let seat_for =
        |side: Side| candidate_seat(project, candidate, &frames, options, side, show.as_ref());
    let seat = side.and_then(seat_for);

    // A key is the *destination* of its move, so a key at each turn's start
    // would pan away during that turn. Hold the outgoing seat until a short
    // ramp before the boundary, then arrive on the newcomer's first frame:
    // the window stays on whoever is talking, and a hold key plus a ramp key
    // makes the move end exactly at the turn.
    let max_ramp = Seconds::new(1, 2);
    let min_gap = Seconds::new(1, 24);
    // Diarizers emit sub-100 ms overlaps around the window head/tail; a
    // window that flashes to them is worse than ignoring them.
    let min_overlap = 0.1;
    let mut spans: Vec<(Seconds, Seconds, f64)> = Vec::new();
    let mut side_segments: Vec<(Seconds, Seconds, Side)> = Vec::new();
    if side.is_some() {
        for turn in &turns {
            if !turn.start.is_finite() || !turn.end.is_finite() || turn.end <= turn.start {
                continue;
            }
            let start = turn.start.max(secs_f64(&candidate.start));
            let end = turn.end.min(secs_f64(&candidate.end));
            if end - start < min_overlap {
                continue;
            }
            let Some(turn_side) = map.side_map.get(&turn.speaker).copied() else {
                continue;
            };
            if !matches!(turn_side, Side::Left | Side::Right) {
                continue;
            }
            let Some(turn_seat) = seat_for(turn_side) else {
                continue;
            };
            side_segments.push((seconds_from_f64(start), seconds_from_f64(end), turn_side));
            spans.push((
                seconds_from_f64(start) - candidate.start,
                seconds_from_f64(end) - candidate.start,
                turn_seat,
            ));
        }
    }
    // A turn ends where it ends: a short interjection inside a longer turn
    // must not hold the window after it stops. Evaluate every start and end
    // on the clip clock and take the most recently started still-open turn
    // (the longer one at a shared start). Between turns the previous seat
    // holds.
    let mut events: Vec<Seconds> = vec![Seconds::from_integer(0)];
    for &(start, end, _) in &spans {
        events.push(start);
        events.push(end);
    }
    events.sort();
    events.dedup();
    let mut changes: Vec<(Seconds, f64)> = Vec::new();
    for at in events {
        let active = spans
            .iter()
            .filter(|(start, end, _)| *start <= at && at < *end)
            .max_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.total_cmp(&b.2)));
        let Some(&(_, _, turn_seat)) = active else {
            continue;
        };
        if changes.last().map(|(_, previous)| *previous) != Some(turn_seat) {
            changes.push((at, turn_seat));
        }
    }
    let mut timeline = Vec::new();
    if let Some(&(first_at, first_seat)) = changes.first() {
        // A silent head has no speaker to hold: use the dominant/static seat
        // until the first turn starts instead of pre-rolling a later
        // interjection across the whole gap.
        let head_seat = if first_at > Seconds::from_integer(0) {
            seat.unwrap_or(first_seat)
        } else {
            first_seat
        };
        timeline.push((Seconds::from_integer(0), head_seat));
        let mut current = head_seat;
        let mut previous_at = Seconds::from_integer(0);
        for &(at, turn_seat) in &changes {
            if at <= previous_at {
                continue; // the first change at zero
            }
            if turn_seat == current {
                continue; // the same seat holds through this turn
            }
            let gap = at - previous_at;
            if gap >= min_gap + min_gap {
                let ramp = (gap / Seconds::from_integer(2)).min(max_ramp);
                timeline.push((at - ramp, current));
            }
            timeline.push((at, turn_seat));
            current = turn_seat;
            previous_at = at;
        }
    }
    Ok(CropHint {
        side,
        segments: side_segments,
        seat,
        timeline,
    })
}

/// Convert a finite wall-clock float to exact seconds at the speaker clock's
/// millisecond precision; the crop planner aligns keys to frames later.
fn seconds_from_f64(value: f64) -> Seconds {
    Seconds::new((value * 1000.0).round() as i64, 1000)
}

/// The candidate asset's show seat for `side`.
fn candidate_seat(
    project: &Project,
    candidate: &Candidate,
    frames: &FrameSet,
    options: &SelectOptions,
    side: Side,
    show: Option<&Subjects>,
) -> Option<f64> {
    if !matches!(side, Side::Left | Side::Right) {
        return None;
    }
    let derived;
    let subjects = match show {
        Some(show) => show,
        None => {
            derived = subjects_from_frames(frames, options.face_cam, options.work_cams);
            &derived
        }
    };
    let origin = crate::angles::session_part(project, candidate).map(|(origin, _)| origin);
    let cams = crate::judge::camera_assets(project, origin, candidate, false);
    let cam = cams
        .iter()
        .find_map(|(cam, asset)| (*asset == candidate.asset).then_some(*cam))?;
    match subjects.seats.get(&cam)? {
        Seats::Single { single } => Some(*single),
        Seats::Pair { left, right } => match side {
            Side::Left => Some(*left),
            Side::Right => Some(*right),
            _ => None,
        },
    }
}
