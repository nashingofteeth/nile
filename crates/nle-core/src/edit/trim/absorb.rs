//! Absorbing a straddled neighbour for the extend paths: trim it to the
//! target, or remove it whole when under a frame would remain.

use crate::project::Project;
use crate::time::{Seconds, checked_add, checked_sub};
use crate::timeline::{
    Clip, Effect, Gap, MAX_TIMELINE_SECONDS, Segment, Transition, TransitionSource,
};

use super::super::transitions::{Straddle, move_blend_edge};
use super::super::util::{at_least_a_frame, checked_time_add, checked_time_sub};
use super::super::{EditError, EditOp};

/// Reconcile the side of a straddled blend after its outer edge moved: the
/// absorbed/grown neighbour replaced the old clip on that side, so a normal
/// clip side must still match the surviving clip or become black against a
/// gap. Owned full-fade sides are refused before an edge moves.
fn reconcile_side(
    moved: Transition,
    left_side: bool,
    neighbour: &Segment,
    other_neighbour: Option<&Segment>,
) -> Result<Transition, EditError> {
    let id = moved.id;
    let side = if left_side { &moved.a } else { &moved.b };
    match side {
        TransitionSource::Black => {
            if matches!(neighbour, Segment::Clip(_)) {
                return Err(EditError::BlendNoHandle {
                    id,
                    detail: "the blend's black side would touch the absorbed clip".into(),
                });
            }
            Ok(moved)
        }
        TransitionSource::Clip { owner: Some(_), .. } => Err(EditError::TransitionOnlySpan),
        TransitionSource::Clip { owner: None, .. } => match neighbour {
            Segment::Clip(clip) => {
                if side_matches_clip(side, clip, moved.dur, left_side) {
                    Ok(moved)
                } else {
                    Err(EditError::BlendNoHandle {
                        id,
                        detail: format!(
                            "clip #{} changed under the blend — trim the transition first",
                            clip.id
                        ),
                    })
                }
            }
            Segment::Gap(_) => {
                let other_has_clip = if left_side {
                    matches!(moved.b, TransitionSource::Clip { .. })
                } else {
                    matches!(moved.a, TransitionSource::Clip { .. })
                };
                // A clip side only survives across a gap when the transition's
                // other side still touches a clip directly; once this side
                // becomes black, a gap on both sides leaves the remaining clip
                // side dangling.
                if !other_has_clip || !matches!(other_neighbour, Some(Segment::Clip(_))) {
                    return Err(EditError::NoClip);
                }
                Ok(if left_side {
                    Transition {
                        a: TransitionSource::Black,
                        ..moved
                    }
                } else {
                    Transition {
                        b: TransitionSource::Black,
                        ..moved
                    }
                })
            }
            _ => Err(EditError::BlendNoHandle {
                id,
                detail: "the blend's side no longer touches a clip — trim the transition first"
                    .into(),
            }),
        },
    }
}

/// Reconcile a surviving blend side that now touches `neighbour` after a
/// destructive grow landed exactly on its edge, without moving the blend.
pub(in crate::edit) fn reconcile_boundary_side(
    tr: &Transition,
    left_side: bool,
    neighbour: &Segment,
    other_neighbour: Option<&Segment>,
) -> Result<Transition, EditError> {
    reconcile_side(tr.clone(), left_side, neighbour, other_neighbour)
}

fn side_matches_clip(side: &TransitionSource, clip: &Clip, dur: Seconds, outgoing: bool) -> bool {
    let TransitionSource::Clip {
        asset,
        src_in,
        src_out,
        effects,
        ..
    } = side
    else {
        return false;
    };
    let Some(rate) = side.checked_rate(dur) else {
        return false;
    };
    let static_effects = |list: &[Effect]| -> Vec<Effect> {
        list.iter()
            .filter(|effect| !effect.is_keyed())
            .cloned()
            .collect()
    };
    clip.asset == *asset
        && clip.speed == rate
        && if outgoing {
            clip.asset_out == *src_in
        } else {
            clip.asset_in == *src_out
        }
        && static_effects(&clip.effects) == static_effects(effects)
}

/// Trim or absorb one straddled clip's head with checked source arithmetic;
/// split out so `trim_or_absorb_head` stays within the complexity budget.
#[allow(clippy::too_many_arguments)]
fn straddled_clip_head(
    project: &Project,
    ti: usize,
    index: usize,
    start: Seconds,
    t: Seconds,
    c: Clip,
    ops: &mut Vec<EditOp>,
    absorbed: &mut Vec<String>,
) -> Result<(), EditError> {
    let dur = c
        .checked_duration()
        .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let end = checked_add(&start, &dur).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let remainder = checked_sub(&end, &t).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    if at_least_a_frame(project, &remainder).is_err() {
        absorbed.push(format!("clip #{}", c.id));
        ops.push(EditOp::Remove {
            track: ti,
            index,
            segment: Segment::Clip(c),
        });
        return Ok(());
    }
    let cut = checked_sub(&t, &start).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let after = c
        .checked_split_right_at(cut)
        .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    absorbed.push(format!("trimmed clip #{}", c.id));
    ops.push(EditOp::Replace {
        track: ti,
        index,
        before: Segment::Clip(c),
        after: Segment::Clip(after),
    });
    Ok(())
}

/// The segment on the far side of the transition straddled at `start`.
fn transition_other_neighbour(
    project: &Project,
    ti: usize,
    start: Seconds,
    right_of_transition: bool,
) -> Option<Segment> {
    let tr = project.timeline.track(ti)?;
    let index = (0..tr.segments.len())
        .find(|&i| tr.start_of(i) == start && matches!(tr.segments[i], Segment::Transition(_)))?;
    let j = if right_of_transition {
        index + 1
    } else {
        index.checked_sub(1)?
    };
    tr.segments.get(j).cloned()
}

/// Trim a straddled follower's head to `t`, or absorb it whole when under
/// a frame would remain. A straddled gap simply shrinks to its uncovered
/// remainder. Appends to `ops`/`absorbed`.
#[allow(clippy::too_many_arguments)]
fn absorb_text_edge(
    project: &Project,
    ti: usize,
    index: usize,
    start: Seconds,
    t: Seconds,
    text: crate::timeline::TextSegment,
    head: bool,
    ops: &mut Vec<EditOp>,
    absorbed: &mut Vec<String>,
) -> Result<(), EditError> {
    let end = checked_time_add(&start, &text.duration)?;
    let remainder = if head {
        checked_time_sub(&end, &t)?
    } else {
        checked_time_sub(&t, &start)?
    };
    if at_least_a_frame(project, &remainder).is_err() {
        absorbed.push(format!("text #{}", text.id));
        ops.push(EditOp::Remove {
            track: ti,
            index,
            segment: Segment::Text(text),
        });
        return Ok(());
    }
    let mut after = text.clone();
    after.duration = remainder;
    absorbed.push(format!("trimmed text #{}", text.id));
    ops.push(EditOp::Replace {
        track: ti,
        index,
        before: Segment::Text(text),
        after: Segment::Text(after),
    });
    Ok(())
}

/// Trim a straddled nested window from its head or tail, or absorb it whole
/// when under one frame would remain.
#[allow(clippy::too_many_arguments)]
fn absorb_nested_edge(
    project: &Project,
    ti: usize,
    index: usize,
    start: Seconds,
    t: Seconds,
    nested: crate::timeline::NestedSequence,
    head: bool,
    ops: &mut Vec<EditOp>,
    absorbed: &mut Vec<String>,
) -> Result<(), EditError> {
    let dur = nested
        .checked_duration()
        .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
    let end = checked_time_add(&start, &dur)?;
    let remainder = if head {
        checked_time_sub(&end, &t)?
    } else {
        checked_time_sub(&t, &start)?
    };
    if at_least_a_frame(project, &remainder).is_err() {
        absorbed.push(format!("nested sequence #{}", nested.id));
        ops.push(EditOp::Remove {
            track: ti,
            index,
            segment: Segment::Sequence(nested),
        });
        return Ok(());
    }
    let removed = if head {
        checked_time_sub(&t, &start)?
    } else {
        Seconds::from_integer(0)
    };
    let after = nested.trimmed(removed, remainder)?;
    absorbed.push(format!("trimmed nested sequence #{}", nested.id));
    ops.push(EditOp::Replace {
        track: ti,
        index,
        before: Segment::Sequence(nested),
        after: Segment::Sequence(after),
    });
    Ok(())
}

pub(in crate::edit) fn trim_or_absorb_head(
    project: &Project,
    ti: usize,
    target: Straddle,
    t: Seconds,
    neighbour: Option<&Segment>,
    ops: &mut Vec<EditOp>,
    absorbed: &mut Vec<String>,
) -> Result<(), EditError> {
    let (index, start, seg) = (target.index, target.start, target.seg);
    match seg {
        // A straddled gap shrinks to its uncovered remainder.
        Segment::Gap(g) => {
            ops.push(EditOp::Replace {
                track: ti,
                index,
                before: Segment::Gap(g.clone()),
                after: Segment::Gap(Gap {
                    duration: checked_time_sub(&checked_time_add(&start, &g.duration)?, &t)?,
                }),
            });
            Ok(())
        }
        // A straddled transition shrinks to its uncovered tail: the blend's
        // left edge moves to `t` and each side follows its neighbour, so the
        // crossfade stays whole at the neighbours' rate. Under a frame is a
        // sliver, not a transition: drop it whole.
        Segment::Transition(tr) => {
            // `move_blend_edge` shrinks both sides to keep their rates, so an
            // owned side would silently lose the consumed clip's source span.
            if tr.a.owner().is_some() || tr.b.owner().is_some() {
                return Err(EditError::TransitionOnlySpan);
            }
            let end = checked_time_add(&start, &tr.dur)?;
            let remainder = checked_time_sub(&end, &t)?;
            if at_least_a_frame(project, &remainder).is_err() {
                absorbed.push(format!("transition #{}", tr.id));
                ops.push(EditOp::Remove {
                    track: ti,
                    index,
                    segment: Segment::Transition(tr),
                });
                return Ok(());
            }
            let moved = move_blend_edge(&tr, start, t, end, true)?;
            let other = transition_other_neighbour(project, ti, start, true);
            let moved = match neighbour {
                Some(neighbour) => reconcile_side(moved, true, neighbour, other.as_ref())?,
                None => moved,
            };
            ops.push(EditOp::Replace {
                track: ti,
                index,
                before: Segment::Transition(tr.clone()),
                after: Segment::Transition(moved),
            });
            Ok(())
        }
        Segment::Clip(c) => straddled_clip_head(project, ti, index, start, t, c, ops, absorbed),
        Segment::Text(text) => {
            absorb_text_edge(project, ti, index, start, t, text, true, ops, absorbed)
        }
        Segment::Sequence(nested) => {
            absorb_nested_edge(project, ti, index, start, t, nested, true, ops, absorbed)
        }
        Segment::Adjustment(adjustment) => {
            let remainder = checked_time_sub(&checked_time_add(&start, &adjustment.duration)?, &t)?;
            if at_least_a_frame(project, &remainder).is_err() {
                absorbed.push(format!("adjustment #{}", adjustment.id));
                ops.push(EditOp::Remove {
                    track: ti,
                    index,
                    segment: Segment::Adjustment(adjustment),
                });
                return Ok(());
            }
            let removed = checked_time_sub(&t, &start)?;
            let mut after = adjustment.clone();
            after.duration = remainder;
            after.shift_key_origins(removed)?;
            absorbed.push(format!("trimmed adjustment #{}", adjustment.id));
            ops.push(EditOp::Replace {
                track: ti,
                index,
                before: Segment::Adjustment(adjustment),
                after: Segment::Adjustment(after),
            });
            Ok(())
        }
    }
}

/// Trim a straddled predecessor's tail to `t`, or absorb it whole when
/// under a frame would remain.
pub(in crate::edit) fn trim_or_absorb_tail(
    project: &Project,
    ti: usize,
    target: Straddle,
    t: Seconds,
    neighbour: Option<&Segment>,
    ops: &mut Vec<EditOp>,
    absorbed: &mut Vec<String>,
) -> Result<(), EditError> {
    let (index, start, seg) = (target.index, target.start, target.seg);
    match seg {
        // A straddled gap shrinks to its uncovered remainder.
        Segment::Gap(g) => {
            ops.push(EditOp::Replace {
                track: ti,
                index,
                before: Segment::Gap(g.clone()),
                after: Segment::Gap(Gap {
                    duration: checked_time_sub(&g.duration, &checked_time_sub(&t, &start)?)?,
                }),
            });
            Ok(())
        }
        // A straddled transition shrinks to its uncovered head: the blend's
        // right edge moves to `t`, each side following its neighbour. Under a
        // frame is a sliver, not a transition: drop it whole.
        Segment::Transition(tr) => {
            // `move_blend_edge` shrinks both sides to keep their rates, so an
            // owned side would silently lose the consumed clip's source span.
            if tr.a.owner().is_some() || tr.b.owner().is_some() {
                return Err(EditError::TransitionOnlySpan);
            }
            let remainder = checked_time_sub(&tr.dur, &checked_time_sub(&t, &start)?)?;
            if at_least_a_frame(project, &remainder).is_err() {
                absorbed.push(format!("transition #{}", tr.id));
                ops.push(EditOp::Remove {
                    track: ti,
                    index,
                    segment: Segment::Transition(tr),
                });
                return Ok(());
            }
            let moved = move_blend_edge(&tr, start, start, t, false)?;
            let other = transition_other_neighbour(project, ti, start, false);
            let moved = match neighbour {
                Some(neighbour) => reconcile_side(moved, false, neighbour, other.as_ref())?,
                None => moved,
            };
            ops.push(EditOp::Replace {
                track: ti,
                index,
                before: Segment::Transition(tr.clone()),
                after: Segment::Transition(moved),
            });
            Ok(())
        }
        Segment::Clip(c) => {
            let remainder =
                checked_sub(&t, &start).ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            if at_least_a_frame(project, &remainder).is_err() {
                absorbed.push(format!("clip #{}", c.id));
                ops.push(EditOp::Remove {
                    track: ti,
                    index,
                    segment: Segment::Clip(c),
                });
                return Ok(());
            }
            let after = c
                .checked_split_left_at(remainder)
                .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS))?;
            absorbed.push(format!("trimmed clip #{}", c.id));
            ops.push(EditOp::Replace {
                track: ti,
                index,
                before: Segment::Clip(c),
                after: Segment::Clip(after),
            });
            Ok(())
        }
        Segment::Text(text) => {
            absorb_text_edge(project, ti, index, start, t, text, false, ops, absorbed)
        }
        Segment::Sequence(nested) => {
            absorb_nested_edge(project, ti, index, start, t, nested, false, ops, absorbed)
        }
        Segment::Adjustment(adjustment) => {
            let remainder = checked_time_sub(&t, &start)?;
            if at_least_a_frame(project, &remainder).is_err() {
                absorbed.push(format!("adjustment #{}", adjustment.id));
                ops.push(EditOp::Remove {
                    track: ti,
                    index,
                    segment: Segment::Adjustment(adjustment),
                });
                return Ok(());
            }
            let mut after = adjustment.clone();
            after.duration = remainder;
            absorbed.push(format!("trimmed adjustment #{}", adjustment.id));
            ops.push(EditOp::Replace {
                track: ti,
                index,
                before: Segment::Adjustment(adjustment),
                after: Segment::Adjustment(after),
            });
            Ok(())
        }
    }
}
