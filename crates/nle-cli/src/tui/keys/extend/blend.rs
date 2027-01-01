use super::*;

/// Which clip boundary of a cut to work on: the clip that ENDS there
/// (its tail) or the clip that STARTS there (its head). At a clip|clip
/// cut both exist; against a gap only one side has a clip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Side {
    Left,
    Right,
}

/// First segment index of the adjacent-gap region containing `index`.
fn gap_region_first(track: &Track, index: usize) -> usize {
    let mut first = index;
    while first > 0 && matches!(track.segments[first - 1], TimelineSegment::Gap(_)) {
        first -= 1;
    }
    first
}

/// The clip boundary on `side` of the cut at `t`, with its exact edge
/// position. `None` when no clip sits on that side (a gap, or nothing).
pub(crate) fn armed_on_side(
    project: &Project,
    t: f64,
    side: Side,
    ti: usize,
) -> Option<(Armed, f64)> {
    let track = project.timeline.track(ti)?;
    let eps = 1e-6;
    let mut acc = 0.0;
    for (i, seg) in track.segments.iter().enumerate() {
        let start = acc;
        acc += secs(&seg.duration());
        let end = acc;
        match seg {
            // A blend's far edge is the neighbour's real edge: the clip
            // before it ends there (`]`), the clip after it starts there
            // (`[`). At its near edge the same bracket arms the same clip
            // and `blend_far_end` hops across afterwards.
            TimelineSegment::Transition(_) => match side {
                Side::Left if (end - t).abs() < eps => {
                    if let Some(TimelineSegment::Clip(c)) =
                        i.checked_sub(1).and_then(|p| track.segments.get(p))
                    {
                        return Some((
                            Armed::Clip {
                                id: c.id,
                                head: false,
                            },
                            t,
                        ));
                    }
                }
                Side::Right if (start - t).abs() < eps => {
                    if let Some(TimelineSegment::Clip(c)) = track.segments.get(i + 1) {
                        return Some((
                            Armed::Clip {
                                id: c.id,
                                head: true,
                            },
                            t,
                        ));
                    }
                }
                _ => {}
            },
            TimelineSegment::Clip(c) => match side {
                Side::Left if (end - t).abs() < eps => {
                    return Some((
                        Armed::Clip {
                            id: c.id,
                            head: false,
                        },
                        end,
                    ));
                }
                Side::Right if (start - t).abs() < eps => {
                    return Some((
                        Armed::Clip {
                            id: c.id,
                            head: true,
                        },
                        start,
                    ));
                }
                _ => {}
            },
            // A gap region presents the edge at the cut: its tail where the
            // region ends (left side) or its head where the region starts
            // (right side). Internal seams between adjacent gaps are not cuts.
            TimelineSegment::Gap(_) => match side {
                Side::Left
                    if (end - t).abs() < eps
                        && !matches!(track.segments.get(i + 1), Some(TimelineSegment::Gap(_))) =>
                {
                    return Some((
                        Armed::GapTail {
                            index: gap_region_first(track, i),
                        },
                        end,
                    ));
                }
                Side::Right
                    if (start - t).abs() < eps
                        && (i == 0
                            || !matches!(track.segments[i - 1], TimelineSegment::Gap(_))) =>
                {
                    return Some((Armed::GapHead { index: i }, start));
                }
                _ => {}
            },
            // Text and adjustment layers have no source material to extend;
            // the bracket callers turn this into the typed refusal.
            TimelineSegment::Text(_)
            | TimelineSegment::Adjustment(_)
            | TimelineSegment::Sequence(_) => {}
        }
    }
    None
}

/// Does a text segment sit on `side` of the cut at `t`? Extend is a source
/// operation, so a bracket on a text refuses typed rather than "no clip".
pub(crate) fn text_on_side(project: &Project, t: f64, side: Side, ti: usize) -> bool {
    let Some(track) = project.timeline.track(ti) else {
        return false;
    };
    let eps = 1e-6;
    let mut acc = 0.0;
    for seg in &track.segments {
        let (start, end) = (acc, acc + secs(&seg.duration()));
        acc = end;
        if matches!(
            seg,
            TimelineSegment::Text(_)
                | TimelineSegment::Adjustment(_)
                | TimelineSegment::Sequence(_)
        ) {
            let hit = match side {
                Side::Left => (end - t).abs() < eps,
                Side::Right => (start - t).abs() < eps,
            };
            if hit {
                return true;
            }
        }
    }
    false
}

/// Is `t` a blend's edge — the cut between a clip and a transition?
pub(crate) fn at_blend_edge(project: &Project, ti: usize, t: f64) -> bool {
    let Some(track) = project.timeline.track(ti) else {
        return false;
    };
    let mut acc = 0.0;
    for seg in &track.segments {
        if let TimelineSegment::Transition(_) = seg
            && (acc - t).abs() < 1e-6
        {
            return true;
        }
        acc += secs(&seg.duration());
        if let TimelineSegment::Transition(_) = seg
            && (acc - t).abs() < 1e-6
        {
            return true;
        }
    }
    false
}

/// The far end of the blend beside a clip's armed edge, if one is there. A
/// transition is part of both neighbours, so entering extend mode at a
/// clip|transition cut hops past it to the clip's real edge.
pub(crate) fn blend_far_end(
    project: &Project,
    ti: usize,
    armed: &Armed,
    edge: f64,
) -> Option<(f64, &'static str)> {
    let track = project.timeline.track(ti)?;
    let Armed::Clip { id, head } = armed else {
        return None;
    };
    let idx = track.clip_index(*id)?;
    // The blend sits on the side the armed edge opens toward: a head reaches
    // left, a tail right.
    let ni = if *head { idx.checked_sub(1)? } else { idx + 1 };
    let TimelineSegment::Transition(tr) = track.segments.get(ni)? else {
        return None;
    };
    let (near, far) = (
        secs(&track.start_of(ni)),
        secs(&(track.start_of(ni) + tr.dur)),
    );
    // The edge the clip's edge touches, and the blend's far end past it.
    let (want, far_end) = if *head { (far, near) } else { (near, far) };
    ((edge - want).abs() < 1e-6)
        .then_some((far_end, "the blend is part of the clip — armed its far end"))
}

/// The material at a blend's far edge: the preceding clip's tail ends on
/// `a.src_out` (the blend's end), the following clip's head starts on
/// `b.src_in` (its start). `None` when the edge isn't a blend's far end or
/// that side is black.
/// The duration of the transition adjacent to `clip_idx` on the armed side.
/// The plan cannot offer an extension the commit's `ensure_blend_fits` will
/// refuse: shifting a blend side needs that much more source.
pub(crate) fn adjacent_blend_dur(track: &Track, clip_idx: usize, head: bool) -> Option<Seconds> {
    let ni = if head {
        clip_idx.checked_sub(1)?
    } else {
        clip_idx + 1
    };
    match track.segments.get(ni)? {
        TimelineSegment::Transition(tr) => Some(tr.dur),
        _ => None,
    }
}

pub(crate) fn blend_edge_source(
    track: &Track,
    clip_idx: usize,
    edge: f64,
    head: bool,
) -> Option<Seconds> {
    let ni = if head {
        clip_idx.checked_sub(1)?
    } else {
        clip_idx + 1
    };
    let TimelineSegment::Transition(tr) = track.segments.get(ni)? else {
        return None;
    };
    let near = secs(&track.start_of(ni));
    let far = near + secs(&tr.dur);
    // A tail's edge is the blend's end; a head's is its start.
    let (want, side) = if head { (near, &tr.b) } else { (far, &tr.a) };
    if (edge - want).abs() > 1e-6 {
        return None;
    }
    match side {
        TransitionSource::Clip {
            src_in, src_out, ..
        } => Some(if head { *src_in } else { *src_out }),
        TransitionSource::Black => None,
    }
}

pub(crate) fn side_hint(side: Side) -> &'static str {
    // Name the *other* bracket: the hint fires on the key that just failed.
    match side {
        Side::Left => "no clip ends here — [ works the clip on the right",
        Side::Right => "no clip starts here — ] works the clip on the left",
    }
}

/// `[` / `]` at a cut: enter extend mode already armed on the clip on
/// that side — `[` opens right, so it works the clip starting (right)
/// there; `]` opens left, so the clip ending (left). `e`/`E` keep the
/// default (right at a shared cut).
pub(crate) fn enter_extend_side(app: &mut App, player: &dyn Mpv, side: Side) {
    let Some((armed, mut edge)) = armed_on_side(&app.project, app.playhead, side, app.active())
    else {
        if text_on_side(&app.project, app.playhead, side, app.active()) {
            app.fail("a text or adjustment segment can't be extended — trim it instead");
        } else {
            app.set_message(side_hint(side));
        }
        return;
    };
    // The blend beside the cut is part of the clip: arm its far end.
    let note = match blend_far_end(&app.project, app.active(), &armed, edge) {
        Some((far, note)) => {
            edge = far;
            Some(note)
        }
        None => None,
    };
    match plan_for_armed(&app.project, armed, edge, app.active()) {
        Ok(plan) => {
            // Land on the armed edge (a gap presents its tail, which can
            // be away from the cut we armed it from).
            app.playhead = edge;
            app.follow_timeline();
            apply_extend_plan(app, player, plan, false);
            if let Some(note) = note {
                app.append_message(&format!(" — {note}"));
            }
        }
        Err(m) => app.fail(&m),
    }
}

/// `[` / `]` inside extend mode: move to the clip on the other side of
/// the same cut, keeping the ripple flag and playhead.
pub(crate) fn set_extend_side(app: &mut App, player: &dyn Mpv, side: Side) {
    let Some(st) = extend_state(app) else { return };
    let Some((armed, mut edge)) = armed_on_side(&app.project, st.edge_pos, side, st.track) else {
        if text_on_side(&app.project, st.edge_pos, side, st.track) {
            app.fail("a text or adjustment segment can't be extended — trim it instead");
        } else {
            app.set_message(side_hint(side));
        }
        return;
    };
    // Same hop as entering the mode: a blend beside the cut is part of the
    // clip, so its edge is the blend's far end.
    if let Some((far, _)) = blend_far_end(&app.project, st.track, &armed, edge) {
        edge = far;
    }
    if armed == st.armed {
        return;
    }
    match plan_for_armed(&app.project, armed, edge, st.track) {
        Ok(plan) => {
            app.playhead = edge;
            app.follow_timeline();
            apply_extend_plan(app, player, plan, st.ripple);
        }
        Err(m) => app.fail(&m),
    }
}

/// The armed edge on the requested end of the same segment (clip or gap),
/// and its position. `None` when the segment is gone.
pub(crate) fn flip_target(
    project: &Project,
    armed: Armed,
    head: bool,
    ti: usize,
) -> Option<(Armed, f64)> {
    match armed {
        Armed::Clip { id, .. } => clip_span(project, id, ti)
            .map(|(s, e)| (Armed::Clip { id, head }, if head { s } else { e })),
        Armed::GapHead { index } | Armed::GapTail { index } => {
            gap_span(project, index, ti).map(|(s, e)| {
                if head {
                    (Armed::GapHead { index }, s)
                } else {
                    (Armed::GapTail { index }, e)
                }
            })
        }
    }
}

/// `<` / `>` (and `,` / `.`) inside extend mode: re-anchor the armed edge
/// to the head or tail of the segment being edited (clip or gap), keeping
/// the ripple flag.
pub(crate) fn flip_extend_edge(app: &mut App, player: &dyn Mpv, head: bool) {
    let Some(st) = extend_state(app) else { return };
    let Some((armed, edge)) = flip_target(&app.project, st.armed, head, st.track) else {
        app.fail("segment is gone");
        return;
    };
    if st.armed == armed {
        return; // already on that end
    }
    match plan_for_armed(&app.project, armed, edge, st.track) {
        Ok(plan) => {
            // Anchor the playhead before handing the monitor over so the
            // material preview opens on the armed source point.
            app.playhead = edge;
            app.follow_timeline();
            apply_extend_plan(app, player, plan, st.ripple);
        }
        Err(m) => app.fail(&m),
    }
}
