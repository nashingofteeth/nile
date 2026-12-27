//! Linked non-ripple gap-edge trims: resolve one snapped edge from the
//! addressed gap, require every member's own adjacent gap to accept that same
//! edge, then extend each lined clip's edge into its gap in one batch.

use crate::edit::{self, EditError};
use crate::project::{LinkId, Project};
use crate::time::{Seconds, checked_add, checked_div, checked_sub, format_seconds};
use crate::timeline::{MAX_TIMELINE_SECONDS, Segment};

use super::{LinkedPlan, Member, members_of};

fn frame(project: &Project) -> Result<Seconds, EditError> {
    match project.fps {
        Some(fps) => checked_div(&Seconds::from_integer(1), &fps)
            .ok_or(EditError::TooLong(MAX_TIMELINE_SECONDS)),
        None => Ok(Seconds::from_integer(1)),
    }
}

fn too_long() -> EditError {
    EditError::TooLong(MAX_TIMELINE_SECONDS)
}

fn layout(link: LinkId, member: &Member, raw: Seconds) -> EditError {
    EditError::LinkGroup(
        link.get(),
        format!(
            "linked clip #{} has no matching gap layout at {}",
            member.clip.id,
            format_seconds(&raw)
        ),
    )
}

fn gap_run(project: &Project, track: usize, index: usize) -> Result<(usize, usize), EditError> {
    let tr = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?;
    let mut first = index;
    while first > 0 && matches!(tr.segments[first - 1], Segment::Gap(_)) {
        first -= 1;
    }
    let mut last = index;
    while last + 1 < tr.segments.len() && matches!(tr.segments[last + 1], Segment::Gap(_)) {
        last += 1;
    }
    Ok((first, last))
}

fn region(
    project: &Project,
    track: usize,
    first: usize,
    last: usize,
) -> Result<(Seconds, Seconds), EditError> {
    let tr = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?;
    let start = tr.start_of(first);
    let end =
        checked_add(&tr.start_of(last), &tr.segments[last].duration()).ok_or_else(too_long)?;
    Ok((start, end))
}

fn addressed_edge(
    project: &Project,
    track: usize,
    at: f64,
    link: LinkId,
) -> Result<Seconds, EditError> {
    let tr = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?;
    let raw = edit::exact_time(at)?;
    let mut acc = Seconds::from_integer(0);
    let mut gap_index = None;
    for (index, seg) in tr.segments.iter().enumerate() {
        let end = checked_add(&acc, &seg.duration()).ok_or_else(too_long)?;
        if acc < raw && raw < end && matches!(seg, Segment::Gap(_)) {
            gap_index = Some(index);
            break;
        }
        acc = end;
    }
    let index = gap_index.ok_or_else(|| {
        EditError::LinkGroup(
            link.get(),
            "the addressed gap is not on the track".to_string(),
        )
    })?;
    let (first, last) = gap_run(project, track, index)?;
    let (start, end) = region(project, track, first, last)?;
    let frame = frame(project)?;
    let lo = checked_add(&start, &frame).ok_or_else(too_long)?;
    let hi = checked_sub(&end, &frame).ok_or_else(too_long)?;
    if lo > hi {
        return Err(EditError::NothingToTrim(format_seconds(&raw)));
    }
    let snapped = edit::snap_time(project, at)?;
    Ok(snapped.max(lo).min(hi))
}

/// The adjacent gap region for `member` on the edge side, or a layout error.
fn member_region(
    project: &Project,
    member: &Member,
    out: bool,
    link: LinkId,
    raw: Seconds,
) -> Result<(usize, Seconds, Seconds), EditError> {
    let tr = project
        .timeline
        .track(member.track)
        .ok_or(EditError::TrackNotFound(member.track))?;
    let ci = tr
        .clip_index(member.clip.id)
        .ok_or_else(|| layout(link, member, raw))?;
    if !matches!(tr.segments.get(ci), Some(Segment::Clip(_))) {
        return Err(layout(link, member, raw));
    }
    let gap_index = if out {
        ci.checked_sub(1)
            .filter(|&i| matches!(tr.segments.get(i), Some(Segment::Gap(_))))
            .ok_or_else(|| layout(link, member, raw))?
    } else {
        let i = ci + 1;
        if matches!(tr.segments.get(i), Some(Segment::Gap(_))) {
            i
        } else {
            return Err(layout(link, member, raw));
        }
    };
    let (first, last) = gap_run(project, member.track, gap_index)?;
    let (start, end) = region(project, member.track, first, last)?;
    if out && last + 1 != ci {
        return Err(layout(link, member, raw));
    }
    if !out && first != ci + 1 {
        return Err(layout(link, member, raw));
    }
    let frame = frame(project)?;
    let lo = checked_add(&start, &frame).ok_or_else(too_long)?;
    let hi = checked_sub(&end, &frame).ok_or_else(too_long)?;
    if lo > hi {
        return Err(layout(link, member, raw));
    }
    Ok((gap_index, lo, hi))
}

pub(super) fn gap_trim_plan(
    project: &Project,
    track: usize,
    at: f64,
    out: bool,
    link: LinkId,
) -> Result<LinkedPlan, EditError> {
    let edge = addressed_edge(project, track, at, link)?;
    let raw = edit::exact_time(at)?;
    let members = members_of(project, link)?;
    let mut targets = Vec::with_capacity(members.len());
    for member in &members {
        let (gap_index, lo, hi) = member_region(project, member, out, link, raw)?;
        if edge < lo || edge > hi {
            return Err(layout(link, member, raw));
        }
        targets.push((member.track, gap_index));
    }
    let mut ops = Vec::new();
    let mut touched = std::collections::HashSet::new();
    let mut desc = String::new();
    for (i, (track, gap_index)) in targets.into_iter().enumerate() {
        let batch = if out {
            edit::trim_out_at_on(project, track, gap_index, edge, false)?
        } else {
            edit::trim_in_at_on(project, track, gap_index, edge, false)?
        };
        if i == 0 {
            desc = batch.desc;
        }
        ops.extend(batch.ops);
        touched.insert(track);
    }
    desc = format!("{} (linked {} clips)", desc, members.len());
    Ok(LinkedPlan {
        ops,
        skip_sync: touched.clone(),
        touched,
        desc,
    })
}
