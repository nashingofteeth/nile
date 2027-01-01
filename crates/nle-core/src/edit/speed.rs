//! Clip speed: a rational rate whose timeline span is the source span over
//! that rate. A speed change always ripples, and a transition side the clip
//! owns is retimed with it.

use crate::project::Project;
use crate::time::{Seconds, checked_add, checked_div, checked_mul, checked_sub, format_seconds};
use crate::timeline::{
    Clip, MAX_TIMELINE_SECONDS, Segment, Track, TransitionSource, checked_source_span,
};

use super::effects::{AdjacentTransition, adjacent_transitions};
use super::util::{at_least_a_frame, track_at, video_track_index};
use super::{Batch, EditError, EditOp, planned};

/// The frame-grid plan for a speed change: the rate the render applies, the
/// span each adjacent transition keeps, and the clip span left after snap.
struct SpeedPlan {
    speed: Seconds,
    new_durs: Vec<Seconds>,
    mine_dur: Seconds,
}

/// Snap the clip plus its transition sides onto the frame grid. `src_lo` and
/// `src_hi` are the whole source contribution, so the rate that fits is
/// `(src_hi - src_lo) / total`; a request that cannot land exactly is rounded,
/// never silently bent to read an extra source frame.
fn plan_speed(
    project: &Project,
    c: &Clip,
    adjacent: &[AdjacentTransition],
    requested: Seconds,
    src_lo: &Seconds,
    src_hi: &Seconds,
) -> Result<SpeedPlan, EditError> {
    let fps = project.fps.ok_or(EditError::NoFps)?;
    let limit = Seconds::from_integer(MAX_TIMELINE_SECONDS);
    // A hostile pair of coprime denominators overflows a raw subtraction;
    // the checked form turns that into the promised typed refusal.
    let span = checked_sub(src_hi, src_lo).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    // A rate so slow that the contribution can't fit the timeline limit
    // overflows the rational long before the limit check below could see it
    // (`num-rational`'s `Div` panics in debug and wraps in release). Divide
    // checked, and refuse anything past the limit before the frame arithmetic
    // multiplies it.
    let Some(want) = checked_div(&span, &requested) else {
        return Err(EditError::TooLong(MAX_TIMELINE_SECONDS));
    };
    if want > limit {
        return Err(EditError::TooLong(MAX_TIMELINE_SECONDS));
    }
    // Refuse a sub-frame *request* instead of rounding it up: 3 s at "100×"
    // must not quietly become 90×. Blends cannot rescue a contribution that
    // is itself under a frame.
    at_least_a_frame(project, &want)?;
    // Snap the whole contribution to the frame grid. A rate whose total is
    // under a frame has no room for the clip, let alone its blends.
    let frames = checked_mul(&want, &fps).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let total_frames = frames.round().to_integer();
    if total_frames < 1 {
        return Err(no_room(c, adjacent));
    }
    // A transition keeps at least one frame. If the current lengths would
    // starve the retimed clip, every adjacent blend gives its span back down
    // to one frame — the probe's 1 s clip + 1 s blend at 200% leaves the clip
    // 29 frames and the blend 1, not a clip trimmed to a sliver.
    let mut side_frames: Vec<i64> = adjacent
        .iter()
        .map(|a| {
            checked_mul(&a.dur, &fps)
                .map(|frames| frames.round().to_integer())
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let available = total_frames - 1;
    if side_frames.iter().sum::<i64>() > available {
        if available < adjacent.len() as i64 {
            return Err(no_room(c, adjacent));
        }
        side_frames.fill(1);
    }
    let mut new_durs = Vec::with_capacity(side_frames.len());
    let mut new_owned = Seconds::from_integer(0);
    for f in &side_frames {
        let d = checked_div(&Seconds::from_integer(*f), &fps)
            .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        new_durs.push(d);
        new_owned = checked_add(&new_owned, &d).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    }
    let total = checked_div(&Seconds::from_integer(total_frames), &fps)
        .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let mine_dur =
        checked_sub(&total, &new_owned).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    at_least_a_frame(project, &mine_dur)?;
    let Some(speed) = checked_div(&span, &total) else {
        return Err(EditError::TooLong(MAX_TIMELINE_SECONDS));
    };
    Ok(SpeedPlan {
        speed,
        new_durs,
        mine_dur,
    })
}

/// Retime one transition beside the retimed clip, returning the timeline
/// length it gives up when its other side is black (a clip-sided neighbour
/// reclaims that span, so the two cancel).
fn retime_transition_side(
    tr: &Track,
    ti: usize,
    a: &AdjacentTransition,
    new_dur: Seconds,
    speed: Seconds,
    after: &mut Clip,
    ops: &mut Vec<EditOp>,
) -> Result<Seconds, EditError> {
    let Segment::Transition(t) = &a.segment else {
        unreachable!("adjacent_transitions only yields transitions")
    };
    let mut t = t.clone();
    let old_dur = t.dur;
    let scaled =
        checked_source_span(new_dur, speed).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    // The retimed clip's own side: keep its outer cut fixed and play the
    // new duration at the clip's new rate.
    if a.outgoing {
        if let TransitionSource::Clip {
            src_in, src_out, ..
        } = &mut t.a
        {
            *src_in =
                checked_sub(src_out, &scaled).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            after.asset_out = *src_in;
        }
    } else if let TransitionSource::Clip {
        src_in, src_out, ..
    } = &mut t.b
    {
        *src_out = checked_add(src_in, &scaled).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        after.asset_in = *src_out;
    }
    t.dur = new_dur;

    // The other side belongs to the neighbour clip. Keeping its own rate
    // while `dur` shrinks gives that neighbour back the material, which
    // it reclaims at its visible edge — so the two spans stay contiguous.
    let mut reclaimed = false;
    if a.outgoing {
        if matches!(t.b, TransitionSource::Clip { .. }) {
            let rate =
                t.b.checked_rate(old_dur)
                    .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            let extended = checked_source_span(new_dur, rate)
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            let TransitionSource::Clip {
                asset,
                src_in,
                src_out,
                ..
            } = &mut t.b
            else {
                unreachable!("checked clip side above")
            };
            let new_out =
                checked_add(src_in, &extended).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            if let Some(Segment::Clip(right)) =
                a.index.checked_add(1).and_then(|i| tr.segments.get(i))
                && right.asset == *asset
                && right.asset_in == *src_out
            {
                let mut grown = right.clone();
                grown.asset_in = new_out;
                grown.retime_crop_keys(right.asset_in, right.speed)?;
                ops.push(EditOp::Replace {
                    track: ti,
                    index: a.index + 1,
                    before: Segment::Clip(right.clone()),
                    after: Segment::Clip(grown),
                });
                reclaimed = true;
            }
            *src_out = new_out;
        }
    } else if matches!(t.a, TransitionSource::Clip { .. }) {
        let rate =
            t.a.checked_rate(old_dur)
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        let extended =
            checked_source_span(new_dur, rate).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        let TransitionSource::Clip {
            asset,
            src_in,
            src_out,
            ..
        } = &mut t.a
        else {
            unreachable!("checked clip side above")
        };
        let new_in =
            checked_sub(src_out, &extended).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
        if let Some(Segment::Clip(left)) = a.index.checked_sub(1).and_then(|i| tr.segments.get(i))
            && left.asset == *asset
            && left.asset_out == *src_in
        {
            let mut grown = left.clone();
            grown.asset_out = new_in;
            grown.retime_crop_keys(left.asset_in, left.speed)?;
            ops.push(EditOp::Replace {
                track: ti,
                index: a.index - 1,
                before: Segment::Clip(left.clone()),
                after: Segment::Clip(grown),
            });
            reclaimed = true;
        }
        *src_in = new_in;
    }
    ops.push(EditOp::Replace {
        track: ti,
        index: a.index,
        before: a.segment.clone(),
        after: Segment::Transition(t),
    });
    Ok(if !reclaimed && new_dur != old_dur {
        checked_sub(&old_dur, &new_dur).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?
    } else {
        Seconds::from_integer(0)
    })
}

/// Set clip `clip_id`'s speed on `track` to `requested` (a rational rate, 1 =
/// normal). The timeline span becomes source / rate, followers ripple, and any
/// transition side the clip owns is retimed with it. A non-positive rate is
/// refused.
pub fn set_speed_on(
    project: &Project,
    track: usize,
    clip_id: u32,
    requested: Seconds,
) -> Result<Batch, EditError> {
    if requested <= Seconds::from_integer(0) {
        return Err(EditError::BadSpeed(format_seconds(&requested)));
    }
    let ti = track;
    let tr = track_at(project, ti)?;
    let si = tr
        .clip_or_text_index(clip_id)
        .ok_or(EditError::ClipNotFound(clip_id))?;
    let c = match &tr.segments[si] {
        Segment::Clip(c) => c.clone(),
        Segment::Text(_) => return Err(EditError::TextSpeed),
        Segment::Adjustment(_) => return Err(EditError::AdjustmentSpeed),
        Segment::Sequence(_) => return Err(EditError::NestedSpeed),
        Segment::Gap(_) | Segment::Transition(_) => return Err(EditError::ClipNotFound(clip_id)),
    };

    // A transition beside this clip owns a source span *and* renders it into
    // its own `dur`, so its side plays at `span / dur` — which is this clip's
    // rate, the way `add_transition` built it. Retiming the clip must retime
    // those sides too, or the crossfade keeps a rate the neighbouring clip no
    // longer plays (a speed step at the seam).
    let adjacent = adjacent_transitions(&tr.segments, si, &c);
    let src_lo = adjacent
        .iter()
        .find(|a| !a.outgoing)
        .map(|a| a.outer)
        .unwrap_or(c.asset_in);
    let src_hi = adjacent
        .iter()
        .find(|a| a.outgoing)
        .map(|a| a.outer)
        .unwrap_or(c.asset_out);

    // One rate plays the whole contribution — this clip plus the transition
    // sides it owns — and the timeline duration lands on the frame grid, like
    // every other duration-changing op. `speed` is then `source / duration`,
    // the rate the render applies, so the model and the export can't disagree.
    // The source spans stay exactly as selected; only how they are split
    // between the clip and the transition sides changes. (Bending a span to
    // fit instead reads one extra source frame, and the render grows a frame
    // per retimed clip — measured 87, 174 against the model's 86, 172.)
    let SpeedPlan {
        speed,
        new_durs,
        mine_dur,
    } = plan_speed(project, &c, &adjacent, requested, &src_lo, &src_hi)?;

    let mut after = c.clone();
    after.speed = speed;
    let mut ops: Vec<EditOp> = Vec::new();
    // Shrinking a blend whose other side is black shortens the track by the
    // given-up `dur`; a clip-sided neighbour reclaims that span, so the two
    // cancel. Track it here for the length-limit check below.
    let mut length_lost = Seconds::from_integer(0);
    for (k, a) in adjacent.iter().enumerate() {
        let lost = retime_transition_side(tr, ti, a, new_durs[k], speed, &mut after, &mut ops)?;
        length_lost =
            checked_add(&length_lost, &lost).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    }
    // A key stays on its source frame. The duration ratio is not enough when
    // a neighbouring transition moved the clip's head (`asset_in`), so map
    // each key's old source time through the new source boundary.
    after.retime_crop_keys(c.asset_in, c.speed)?;

    // A slow-down lengthens the track: keep it inside the timeline limit
    // (the validate backstop would call it "corrupt", which it isn't).
    let grown = checked_sub(
        &tr.checked_end()
            .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?,
        &c.checked_duration()
            .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?,
    )
    .and_then(|end| checked_add(&end, &mine_dur))
    .and_then(|end| checked_sub(&end, &length_lost))
    .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    if grown > Seconds::from_integer(MAX_TIMELINE_SECONDS) {
        return Err(EditError::TooLong(MAX_TIMELINE_SECONDS));
    }

    ops.push(EditOp::Replace {
        track: ti,
        index: si,
        before: Segment::Clip(c.clone()),
        after: Segment::Clip(after),
    });

    // Setting the rate a clip (and the transition sides it owns) already
    // plays builds `before == after` ops. Drop them: `History::apply` skips
    // an empty batch, so `u` does not consume a dead step and redo survives.
    // Compare the built ops, not the request — the frame-grid rounding is
    // what decides the final rate.
    ops.retain(|op| match op {
        EditOp::Replace { before, after, .. } => before != after,
        EditOp::Insert { .. } | EditOp::Remove { .. } => true,
    });
    if ops.is_empty() {
        return Ok(Batch {
            ops,
            desc: format!(
                "speed clip #{clip_id} unchanged at {}x",
                format_seconds(&speed)
            ),
            ..Batch::default()
        });
    }

    // 0.7× of a 2 s clip is 85.714 frames: the grid takes 86, and the rate
    // that fits is 30/43. The notice says both, so a typed rate that can't
    // land exactly doesn't look like a bug.
    let mut desc = if speed == requested {
        format!("speed clip #{clip_id} to {}x", format_seconds(&speed))
    } else {
        format!(
            "speed clip #{clip_id} to {}x ({}x rounded to the frame grid)",
            format_seconds(&speed),
            format_seconds(&requested)
        )
    };
    if !adjacent.is_empty() {
        desc += " · transition side(s) retimed";
    }
    let batch = Batch {
        ops,
        desc,
        ..Batch::default()
    };
    planned(project, ti, batch)
}

/// The refusal when a retime cannot leave both the clip and its nearest blend
/// a visible frame. Naming the blend is what tells the editor which seam to
/// shorten; without one the clip itself is simply too fast for a frame.
fn no_room(clip: &crate::timeline::Clip, adjacent: &[AdjacentTransition]) -> EditError {
    match adjacent.first() {
        Some(a) => {
            let Segment::Transition(t) = &a.segment else {
                unreachable!("adjacent_transitions only yields transitions")
            };
            EditError::SpeedBlend {
                clip: clip.id,
                id: t.id,
            }
        }
        None => EditError::TooShort,
    }
}

/// Set a clip's speed on the first video track. See [`set_speed_on`].
pub fn set_speed(project: &Project, clip_id: u32, speed: Seconds) -> Result<Batch, EditError> {
    set_speed_on(project, video_track_index(project)?, clip_id, speed)
}
