//! Linked A/V and multi-cam edits: one resolver expands an action on a
//! linked clip to its whole group, builds every member's plan before
//! applying anything, and applies the combined batch as one undo entry.
//!
//! Members keep independent assets, source spans and rates. A timeline edge
//! maps to each member's own source span (timeline delta × that member's
//! speed); the link group is ordered by track, and a base track in the group
//! syncs the remaining non-linked tracks exactly once.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::edit::{self, Batch, EditError, EditOp, History};
use crate::extend::{self as extend_ops, Armed};
use crate::project::{LinkId, Project};
use crate::time::Seconds;
use crate::timeline::{Clip, Gap, Segment, TrackKind};

use super::super::{Edge, Outcome, Target, TrimTarget};
use super::apply_shifted;
use super::ops::segment_index_at;
use super::sync::plan_sync_skipping;

/// One clip member of a link group, ordered by track.
#[derive(Debug, Clone)]
pub(super) struct Member {
    pub(super) track: usize,
    pub(super) index: usize,
    pub(super) clip: Clip,
}

/// A planned multi-track linked edit: ops for every affected track, the
/// touched track set (so base sync can skip them), and its message.
pub(super) struct LinkedPlan {
    pub(super) ops: Vec<EditOp>,
    pub(super) touched: HashSet<usize>,
    pub(super) desc: String,
}

fn find_clip(project: &Project, id: u32) -> Result<Member, EditError> {
    for (track, tr) in project.timeline.tracks.iter().enumerate() {
        if let Some(index) = tr.clip_index(id)
            && let Segment::Clip(clip) = &tr.segments[index]
        {
            return Ok(Member {
                track,
                index,
                clip: clip.clone(),
            });
        }
    }
    Err(EditError::ClipNotFound(id))
}

fn members_of(project: &Project, link: LinkId) -> Result<Vec<Member>, EditError> {
    let mut members = Vec::new();
    for (track, tr) in project.timeline.tracks.iter().enumerate() {
        for (index, segment) in tr.segments.iter().enumerate() {
            if let Segment::Clip(clip) = segment
                && clip.link == Some(link)
            {
                members.push(Member {
                    track,
                    index,
                    clip: clip.clone(),
                });
            }
        }
    }
    if members.len() < 2 {
        return Err(EditError::LinkGroup(
            link.get(),
            "dangling link id — needs at least two clips on distinct tracks".to_string(),
        ));
    }
    let mut tracks = HashSet::new();
    if members.iter().any(|m| !tracks.insert(m.track)) {
        return Err(EditError::LinkGroup(
            link.get(),
            "two members sit on the same track".to_string(),
        ));
    }
    Ok(members)
}

fn segment_link(segment: &Segment) -> Option<LinkId> {
    match segment {
        Segment::Clip(c) => c.link,
        _ => None,
    }
}

/// Apply a linked plan as one history entry, running base-track sync once on
/// the remaining synced tracks while skipping tracks the link already moved.
pub(super) fn apply_plan(
    project: &mut Project,
    history: &mut History,
    plan: LinkedPlan,
    from: f64,
) -> Result<Outcome, EditError> {
    if plan.ops.is_empty() {
        return Ok(Outcome {
            desc: plan.desc,
            changed: false,
            playhead: None,
        });
    }
    let base = project
        .timeline
        .tracks
        .iter()
        .position(|t| t.kind == TrackKind::Video);
    let Some(base) = base.filter(|base| plan.touched.contains(base)) else {
        return apply_shifted(
            project,
            history,
            Batch::new(plan.ops, plan.desc),
            from,
            None,
        );
    };
    let mut batch = edit::plan_ops(project, base, plan.ops, plan.desc)?;
    let synced = plan_sync_skipping(project, base, &batch, &plan.touched)?;
    if let Some(reason) = synced.skipped {
        batch.desc.push_str(&format!(" — sync skipped: {reason}"));
    }
    batch.ops.extend(synced.ops);
    apply_shifted(project, history, batch, from, synced.shift)
}

// ------------------------------------------------------------- add/link/unlink

/// Run `AddLinked`: validate both clips, insert them on their tracks in one
/// batch with one fresh link id, and let `InsertGap`-style ripple sync follow
/// the base track without re-shifting the audio member.
pub(super) struct AddLinkedArgs<'a> {
    pub(super) track: usize,
    pub(super) audio_track: usize,
    pub(super) at: f64,
    pub(super) video: &'a Segment,
    pub(super) audio: &'a Segment,
}

pub(super) fn add_linked(
    project: &mut Project,
    history: &mut History,
    args: AddLinkedArgs<'_>,
    from: f64,
) -> Result<Outcome, EditError> {
    let AddLinkedArgs {
        track,
        audio_track,
        at,
        video,
        audio,
    } = args;
    if track == audio_track {
        return Err(EditError::LinkNeedsTwo);
    }
    let video_clip = match video {
        Segment::Clip(c) => c,
        _ => {
            return Err(EditError::InvalidSegment(
                "add-linked needs a video clip".to_string(),
            ));
        }
    };
    let audio_clip = match audio {
        Segment::Clip(c) => c,
        _ => {
            return Err(EditError::InvalidSegment(
                "add-linked needs an audio clip".to_string(),
            ));
        }
    };
    let link = project.next_link_id()?;
    let mut video_seg = Segment::Clip(video_clip.clone());
    let mut audio_seg = Segment::Clip(audio_clip.clone());
    if let Segment::Clip(c) = &mut video_seg {
        c.id = 0;
        c.link = Some(link);
    }
    if let Segment::Clip(c) = &mut audio_seg {
        c.id = 0;
        c.link = Some(link);
    }
    super::validate_paste_segment(project, track, &video_seg)?;
    super::validate_paste_segment(project, audio_track, &audio_seg)?;
    let video_kind = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?
        .kind;
    let audio_kind = project
        .timeline
        .track(audio_track)
        .ok_or(EditError::TrackNotFound(audio_track))?
        .kind;
    if video_kind != TrackKind::Video {
        return Err(EditError::InvalidSegment(
            "add-linked's first track must be video".to_string(),
        ));
    }
    if audio_kind != TrackKind::Audio {
        return Err(EditError::InvalidSegment(
            "add-linked's audio track must be audio".to_string(),
        ));
    }
    let mut video_doc = project.clone();
    let video_batch =
        edit::insert_segments_on(&video_doc, track, at, std::slice::from_ref(&video_seg))?;
    for op in &video_batch.ops {
        op.apply(&mut video_doc)?;
    }
    let audio_batch = edit::insert_segments_on(
        &video_doc,
        audio_track,
        at,
        std::slice::from_ref(&audio_seg),
    )?;
    video_doc.apply_batch_ops(&audio_batch.ops)?;
    let _ = video_doc;
    let mut ops = video_batch.ops;
    ops.extend(audio_batch.ops);
    let mut touched = HashSet::new();
    touched.insert(track);
    touched.insert(audio_track);
    let desc = format!(
        "linked clip #{} on {} and #{} on {} at {}",
        match &video_seg {
            Segment::Clip(c) => c.id,
            _ => 0,
        },
        super::track_label(project, track),
        match &audio_seg {
            Segment::Clip(c) => c.id,
            _ => 0,
        },
        super::track_label(project, audio_track),
        crate::time::format_seconds(&edit::snap_time(project, at)?)
    );
    // Rewrite the placeholder id in the message after planning: paste-style
    // inserts allocate fresh ids, so use the actual inserted clip ids.
    let desc = add_linked_desc(project, &ops, track, audio_track, desc);
    apply_plan(project, history, LinkedPlan { ops, touched, desc }, from)
}

fn add_linked_desc(
    project: &Project,
    ops: &[EditOp],
    video_track: usize,
    audio_track: usize,
    fallback: String,
) -> String {
    let inserted_id = |track: usize| {
        ops.iter().find_map(|op| match op {
            EditOp::Insert {
                track: t,
                segment: Segment::Clip(c),
                ..
            } if *t == track => Some(c.id),
            _ => None,
        })
    };
    match (inserted_id(video_track), inserted_id(audio_track)) {
        (Some(v), Some(a)) => format!(
            "inserted linked clips #{v} ({}) and #{a} ({})",
            super::track_label(project, video_track),
            super::track_label(project, audio_track)
        ),
        _ => fallback,
    }
}

/// Apply ops to a cloned project purely to advance allocators while a
/// multi-track linked insert is planned.
trait ApplyOpsForPlan {
    fn apply_batch_ops(&mut self, ops: &[EditOp]) -> Result<(), EditError>;
}

impl ApplyOpsForPlan for Project {
    fn apply_batch_ops(&mut self, ops: &[EditOp]) -> Result<(), EditError> {
        for op in ops {
            op.apply(self)?;
        }
        Ok(())
    }
}

/// `Action::Link`: group existing unlinked clips on distinct tracks.
pub(super) fn link(
    project: &mut Project,
    history: &mut History,
    clips: &[u32],
    from: f64,
) -> Result<Outcome, EditError> {
    if clips.len() < 2 {
        return Err(EditError::LinkNeedsTwo);
    }
    let mut seen_ids = HashSet::new();
    let mut seen_tracks = HashSet::new();
    let mut members = Vec::new();
    for id in clips {
        if !seen_ids.insert(*id) {
            return Err(EditError::LinkDuplicateClip(*id));
        }
        let member = find_clip(project, *id)?;
        if member.clip.link.is_some() {
            return Err(EditError::LinkAlreadyLinked(*id));
        }
        if let Some(other) = members.iter().find(|m: &&Member| m.track == member.track) {
            return Err(EditError::LinkSameTrack(other.clip.id, member.clip.id));
        }
        if !seen_tracks.insert(member.track) {
            return Err(EditError::LinkSameTrack(*id, *id));
        }
        members.push(member);
    }
    let link = project.next_link_id()?;
    let mut ops = Vec::new();
    let mut touched = HashSet::new();
    for m in members {
        let mut after = m.clip.clone();
        after.link = Some(link);
        ops.push(EditOp::Replace {
            track: m.track,
            index: m.index,
            before: Segment::Clip(m.clip),
            after: Segment::Clip(after),
        });
        touched.insert(m.track);
    }
    let desc = format!("linked {} clips as link #{}", clips.len(), link.get());
    apply_plan(project, history, LinkedPlan { ops, touched, desc }, from)
}

/// `Action::Unlink`: detach one member; a two-member group clears both,
/// a larger group keeps the rest together.
pub(super) fn unlink(
    project: &mut Project,
    history: &mut History,
    clip_id: u32,
    from: f64,
) -> Result<Outcome, EditError> {
    let member = find_clip(project, clip_id)?;
    let Some(link) = member.clip.link else {
        return Ok(Outcome {
            desc: format!("clip #{clip_id} is not linked"),
            changed: false,
            playhead: None,
        });
    };
    let members = members_of(project, link)?;
    let detach_all = members.len() == 2;
    let mut ops = Vec::new();
    let mut touched = HashSet::new();
    for m in members {
        if !detach_all && m.clip.id != clip_id {
            continue;
        }
        let mut after = m.clip.clone();
        after.link = None;
        ops.push(EditOp::Replace {
            track: m.track,
            index: m.index,
            before: Segment::Clip(m.clip.clone()),
            after: Segment::Clip(after),
        });
        touched.insert(m.track);
    }
    let desc = if detach_all {
        format!("unlinked link #{} (both clips detached)", link.get())
    } else {
        format!("unlinked clip #{clip_id} from link #{}", link.get())
    };
    apply_plan(project, history, LinkedPlan { ops, touched, desc }, from)
}

// ------------------------------------------------------------------- trims

/// Plan a trim on a linked clip (or on a gap edge that extends one). `None`
/// leaves unlinked, gap and transition trims on the ordinary local path.
pub(super) fn trim_plan(
    project: &Project,
    track: usize,
    at: f64,
    out: bool,
    ripple: bool,
    target: Option<TrimTarget>,
) -> Result<Option<LinkedPlan>, EditError> {
    enum Mode {
        Clip,
        GapNeighbour,
    }
    let (link, mode) = match target {
        Some(TrimTarget::Clip(id)) => {
            let m = match find_clip(project, id) {
                Ok(m) => m,
                Err(EditError::ClipNotFound(_)) => return Ok(None),
                Err(e) => return Err(e),
            };
            match m.clip.link {
                Some(link) => (link, Mode::Clip),
                None => return Ok(None),
            }
        }
        Some(TrimTarget::Segment(index)) => {
            let tr = project
                .timeline
                .track(track)
                .ok_or(EditError::TrackNotFound(track))?;
            let seg = tr
                .segments
                .get(index)
                .ok_or(EditError::SegmentNotFound(index))?;
            match segment_link(seg) {
                Some(link) => (link, Mode::Clip),
                None => return Ok(None),
            }
        }
        None => {
            let tr = project
                .timeline
                .track(track)
                .ok_or(EditError::TrackNotFound(track))?;
            let Some(si) = edit::raw_index_at(tr, at, out)? else {
                return Ok(None);
            };
            let seg = &tr.segments[si];
            if let Some(link) = segment_link(seg) {
                (link, Mode::Clip)
            } else if matches!(seg, Segment::Gap(_)) && !ripple {
                let Some(link) = gap_neighbour_link(project, track, si, at, out)? else {
                    return Ok(None);
                };
                (link, Mode::GapNeighbour)
            } else {
                return Ok(None);
            }
        }
    };
    let members = members_of(project, link)?;
    let mut ops = Vec::new();
    let mut touched = HashSet::new();
    let mut desc = String::new();
    for (i, m) in members.iter().enumerate() {
        let batch = match mode {
            Mode::Clip => edit::trim_segment_on(project, m.track, m.index, at, out, ripple)?,
            Mode::GapNeighbour => {
                if out {
                    edit::trim_out_on(project, m.track, at)?
                } else {
                    edit::trim_in_on(project, m.track, at)?
                }
            }
        };
        if i == 0 {
            desc = batch.desc;
        }
        ops.extend(batch.ops);
        touched.insert(m.track);
    }
    desc = format!("{} (linked {} clips)", desc, members.len());
    Ok(Some(LinkedPlan { ops, touched, desc }))
}

/// If trimming a gap edge extends a linked neighbour clip, return that link.
fn gap_neighbour_link(
    project: &Project,
    track: usize,
    si: usize,
    at: f64,
    out: bool,
) -> Result<Option<LinkId>, EditError> {
    let tr = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?;
    let raw = edit::exact_time(at)?;
    let mut first = si;
    while first > 0 && matches!(tr.segments[first - 1], Segment::Gap(_)) {
        first -= 1;
    }
    let mut last = si;
    while last + 1 < tr.segments.len() && matches!(tr.segments[last + 1], Segment::Gap(_)) {
        last += 1;
    }
    let start = tr.start_of(first);
    let end = tr.start_of(last) + tr.segments[last].duration();
    if raw <= start || raw >= end {
        return Ok(None);
    }
    let neighbour = if out {
        Some(last + 1)
    } else {
        first.checked_sub(1)
    };
    Ok(neighbour
        .and_then(|i| tr.segments.get(i))
        .and_then(segment_link))
}

// ------------------------------------------------------------------- deletes

/// Plan `Delete` when the addressed segment is a linked clip.
pub(super) fn delete_plan(
    project: &Project,
    track: usize,
    target: Target,
    ripple: bool,
) -> Result<Option<LinkedPlan>, EditError> {
    let member = match target {
        Target::Clip(id) => match find_clip(project, id) {
            Ok(member) => member,
            Err(EditError::ClipNotFound(_)) => return Ok(None),
            Err(e) => return Err(e),
        },
        Target::At(_) | Target::Segment(_) => {
            let (index, seg) = segment_index_at(project, track, target)?;
            match seg {
                Segment::Clip(c) => Member {
                    track,
                    index,
                    clip: c.clone(),
                },
                _ => return Ok(None),
            }
        }
    };
    let Some(link) = member.clip.link else {
        return Ok(None);
    };
    let members = members_of(project, link)?;
    let mut ops = Vec::new();
    let mut touched = HashSet::new();
    let mut desc = String::new();
    for (i, m) in members.iter().enumerate() {
        let batch = if ripple {
            edit::delete_clip_ripple_by_id_on(project, m.track, m.clip.id)?
        } else {
            edit::delete_clip_by_id_on(project, m.track, m.clip.id)?
        };
        if i == 0 {
            desc = batch.desc;
        }
        ops.extend(batch.ops);
        touched.insert(m.track);
    }
    desc = format!("{} (linked {} clips)", desc, members.len());
    Ok(Some(LinkedPlan { ops, touched, desc }))
}

// -------------------------------------------------------------------- speed

/// Plan `SetSpeed` when the addressed clip is linked.
pub(super) fn speed_plan(
    project: &Project,
    clip: u32,
    rate: Seconds,
) -> Result<Option<LinkedPlan>, EditError> {
    let member = match find_clip(project, clip) {
        Ok(member) => member,
        Err(EditError::ClipNotFound(_)) => return Ok(None),
        Err(e) => return Err(e),
    };
    let Some(link) = member.clip.link else {
        return Ok(None);
    };
    let members = members_of(project, link)?;
    let mut ops = Vec::new();
    let mut touched = HashSet::new();
    let mut desc = String::new();
    for (i, m) in members.iter().enumerate() {
        let batch = edit::set_speed_on(project, m.track, m.clip.id, rate)?;
        if i == 0 {
            desc = batch.desc;
        }
        ops.extend(batch.ops);
        touched.insert(m.track);
    }
    desc = format!("{} (linked {} clips)", desc, members.len());
    Ok(Some(LinkedPlan { ops, touched, desc }))
}

// ------------------------------------------------------------------- extend

/// Plan an `Extend` commit on a linked clip: every member moves its own
/// edge to the same timeline target, with each member's source handle and
/// rate applied independently. A member lacking source refuses the group.
pub(super) fn extend_plan(
    project: &Project,
    track: usize,
    target: Target,
    edge: Edge,
    to: f64,
    ripple: bool,
) -> Result<Option<LinkedPlan>, EditError> {
    let member = match target {
        Target::Clip(id) => match find_clip(project, id) {
            Ok(member) => member,
            Err(EditError::ClipNotFound(_)) => return Ok(None),
            Err(e) => return Err(e),
        },
        Target::At(_) | Target::Segment(_) => {
            let (index, seg) = segment_index_at(project, track, target)?;
            match seg {
                Segment::Clip(c) => Member {
                    track,
                    index,
                    clip: c.clone(),
                },
                _ => return Ok(None),
            }
        }
    };
    let Some(link) = member.clip.link else {
        return Ok(None);
    };
    let members = members_of(project, link)?;
    let head = edge == Edge::In;
    let mut ops = Vec::new();
    let mut touched = HashSet::new();
    let mut desc = String::new();
    for (i, m) in members.iter().enumerate() {
        let armed = Armed::Clip {
            id: m.clip.id,
            head,
        };
        let edge_pos =
            extend_ops::armed_edge(project, &armed, m.track).map_err(EditError::Extend)?;
        let kind = extend_ops::plan_commit(project, &armed, edge_pos, to, m.track)
            .map_err(EditError::Extend)?;
        let batch = extend_ops::commit_batch(project, to, &armed, kind, ripple, m.track)?;
        if i == 0 {
            desc = batch.desc.clone();
        }
        ops.extend(batch.ops);
        touched.insert(m.track);
    }
    desc = format!("{} (linked {} clips)", desc, members.len());
    Ok(Some(LinkedPlan { ops, touched, desc }))
}

// -------------------------------------------------------------------- split

/// Plan `Split` across a linked group: every member is cut at the same
/// timeline position; left halves keep the original link, right halves share
/// one fresh link id.
pub(super) fn split_plan(
    project: &Project,
    track: usize,
    at: f64,
    from: f64,
) -> Result<Option<LinkedPlan>, EditError> {
    let t = edit::snap_time(project, at)?;
    let tr = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?;
    let Some(si) = tr.index_at(t) else {
        return Ok(None);
    };
    let Some(link) = segment_link(&tr.segments[si]) else {
        return Ok(None);
    };
    let members = members_of(project, link)?;
    let _ = from;
    let new_link = project.next_link_id()?;
    let mut working = project.clone();
    let mut ops = Vec::new();
    let mut touched = HashSet::new();
    let mut desc = String::new();
    for (i, m) in members.iter().enumerate() {
        if working
            .timeline
            .tracks
            .get(m.track)
            .and_then(|tr| tr.index_at(t))
            .and_then(|idx| working.timeline.tracks[m.track].segments.get(idx))
            .and_then(|seg| match seg {
                Segment::Clip(c) if c.id == m.clip.id => Some(()),
                _ => None,
            })
            .is_none()
        {
            return Err(EditError::ClipNotFound(m.clip.id));
        }
        let mut batch = edit::split_on(&working, m.track, at)?;
        if i == 0 {
            desc = batch.desc.clone();
        }
        for op in &mut batch.ops {
            if let EditOp::Insert {
                segment: Segment::Clip(right),
                ..
            } = op
            {
                right.link = Some(new_link);
            }
        }
        for op in &batch.ops {
            op.apply(&mut working)?;
        }
        ops.extend(batch.ops);
        touched.insert(m.track);
    }
    desc = format!("{} (linked {} clips)", desc, members.len());
    Ok(Some(LinkedPlan { ops, touched, desc }))
}

/// Post-process `SplitAll` so right halves of a linked group share one fresh
/// link id instead of cloning the left half's id onto the same track.
pub(super) fn fix_split_all(
    project: &Project,
    mut batch: Batch,
) -> Result<Option<LinkedPlan>, EditError> {
    let mut old_links = BTreeSet::new();
    for op in &batch.ops {
        if let EditOp::Insert {
            segment: Segment::Clip(right),
            ..
        } = op
            && let Some(link) = right.link
        {
            old_links.insert(link);
        }
    }
    if old_links.is_empty() {
        return Ok(None);
    }
    let mut next_link = project.next_link_id().ok().map(LinkId::get);
    let mut replacements = BTreeMap::new();
    for old in old_links {
        replacements.insert(old, Project::take_link_id(&mut next_link)?);
    }
    for op in &mut batch.ops {
        if let EditOp::Insert {
            segment: Segment::Clip(right),
            ..
        } = op
            && let Some(link) = right.link
            && let Some(new) = replacements.get(&link)
        {
            right.link = Some(*new);
        }
    }
    let mut touched = HashSet::new();
    for op in &batch.ops {
        let t = match op {
            EditOp::Insert { track, .. }
            | EditOp::Remove { track, .. }
            | EditOp::Replace { track, .. } => *track,
        };
        touched.insert(t);
    }
    batch.desc.push_str(" (linked clips)");
    Ok(Some(LinkedPlan {
        ops: batch.ops,
        touched,
        desc: batch.desc,
    }))
}

// -------------------------------------------------------------------- range

/// Plan `DeleteRange` when the selected range includes linked clips. The
/// selected track keeps its range-delete result; every other member is cut at
/// the range boundaries and only the overlap with the range is lifted or
/// extracted. Left remainders keep the group; right remainders get one fresh
/// link id per group.
pub(super) fn delete_range_plan(
    project: &Project,
    track: usize,
    start: usize,
    end: usize,
    ripple: bool,
) -> Result<Option<LinkedPlan>, EditError> {
    let tr = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?;
    if let Some(index) = [end, start]
        .into_iter()
        .find(|index| *index >= tr.segments.len())
    {
        return Err(EditError::SegmentNotFound(index));
    }
    if start > end {
        return Err(EditError::SegmentNotFound(start));
    }
    let mut first = start;
    let mut last = end;
    if first > 0 && matches!(tr.segments[first - 1], Segment::Transition(_)) {
        first -= 1;
    }
    if last + 1 < tr.segments.len() && matches!(tr.segments[last + 1], Segment::Transition(_)) {
        last += 1;
    }
    let mut triggered = BTreeSet::new();
    for seg in &tr.segments[first..=last] {
        if let Some(link) = segment_link(seg) {
            triggered.insert(link);
        }
    }
    if triggered.is_empty() {
        return Ok(None);
    }
    let span_start = tr.start_of(first);
    let span_end = tr.start_of(last) + tr.segments[last].duration();
    let selected = edit::delete_range_on(project, track, start, end, ripple)?;
    let mut post = project.clone();
    for op in &selected.ops {
        op.apply(&mut post)?;
    }
    let mut next_id = project.next_clip_id().ok();
    let mut next_link = project.next_link_id().ok().map(LinkId::get);
    let mut right_links: BTreeMap<LinkId, LinkId> = BTreeMap::new();
    for link in &triggered {
        right_links.insert(*link, Project::take_link_id(&mut next_link)?);
    }
    let mut cuts_by_track: BTreeMap<usize, Vec<(Seconds, Seconds, LinkId)>> = BTreeMap::new();
    for link in &triggered {
        for m in members_of(project, *link)? {
            if m.track == track {
                continue;
            }
            let mtr = project
                .timeline
                .track(m.track)
                .ok_or(EditError::TrackNotFound(m.track))?;
            let idx = mtr
                .clip_index(m.clip.id)
                .ok_or(EditError::ClipNotFound(m.clip.id))?;
            let a = mtr.start_of(idx);
            let b = a + mtr.segments[idx].duration();
            let lo = if a > span_start { a } else { span_start };
            let hi = if b < span_end { b } else { span_end };
            if lo < hi {
                cuts_by_track
                    .entry(m.track)
                    .or_default()
                    .push((lo, hi, *link));
            }
        }
    }
    let mut touched = HashSet::new();
    touched.insert(track);
    for (ti, cuts) in &cuts_by_track {
        let before = &project.timeline.tracks[*ti].segments;
        let after = transform_track(before, cuts, ripple, &right_links, &mut next_id, project)?;
        if after != *before {
            if let Some(target) = post.timeline.track_mut(*ti) {
                target.segments = after;
            }
            touched.insert(*ti);
        }
    }
    // Clear links left with no distinct-track partner after splits/removals.
    for link in triggered {
        normalize_link(&mut post, link);
        if let Some(new) = right_links.get(&link) {
            normalize_link(&mut post, *new);
        }
    }
    let mut ops = Vec::new();
    for ti in &touched {
        let before = &project.timeline.tracks[*ti].segments;
        let after = &post.timeline.tracks[*ti].segments;
        if before != after {
            ops.extend(replace_track_ops(*ti, before, after));
        }
    }
    let desc = format!(
        "{} (linked {} clips affected)",
        selected.desc,
        triggered_count(project, start, end, track)
    );
    Ok(Some(LinkedPlan { ops, touched, desc }))
}

fn triggered_count(project: &Project, start: usize, end: usize, track: usize) -> usize {
    project
        .timeline
        .track(track)
        .map(|tr| {
            tr.segments[start.min(tr.segments.len().saturating_sub(1))
                ..=end.min(tr.segments.len().saturating_sub(1))]
                .iter()
                .filter(|s| segment_link(s).is_some())
                .count()
        })
        .unwrap_or(0)
}

fn transform_track(
    before: &[Segment],
    cuts: &[(Seconds, Seconds, LinkId)],
    ripple: bool,
    right_links: &BTreeMap<LinkId, LinkId>,
    next_id: &mut Option<u32>,
    _project: &Project,
) -> Result<Vec<Segment>, EditError> {
    let mut after = Vec::with_capacity(before.len());
    let mut cursor = Seconds::from_integer(0);
    for seg in before {
        let dur = seg.duration();
        let seg_end = cursor + dur;
        let overlaps: Vec<(Seconds, Seconds, LinkId)> = cuts
            .iter()
            .filter(|(lo, hi, _)| *lo < seg_end && *hi > cursor)
            .map(|(lo, hi, link)| {
                let lo = if *lo > cursor { *lo } else { cursor };
                let hi = if *hi < seg_end { *hi } else { seg_end };
                (lo - cursor, hi - cursor, *link)
            })
            .collect();
        if overlaps.is_empty() {
            after.push(seg.clone());
            cursor = seg_end;
            continue;
        }
        match seg {
            Segment::Clip(c) => {
                let mut at = Seconds::from_integer(0);
                for (lo, hi, link) in overlaps {
                    if lo > at {
                        let left = c.split_left_at(lo);
                        after.push(Segment::Clip(left));
                    }
                    if !ripple {
                        let gap = hi - lo;
                        if gap > Seconds::from_integer(0) {
                            push_gap(&mut after, gap);
                        }
                    }
                    if hi < dur {
                        let mut right = c.split_right_at(hi);
                        right.id = Project::take_clip_id(next_id)?;
                        right.link = right_links.get(&link).copied();
                        after.push(Segment::Clip(right));
                    }
                    at = hi;
                }
                if at < dur && at == Seconds::from_integer(0) {
                    after.push(seg.clone());
                }
            }
            _ => {
                after.push(seg.clone());
            }
        }
        cursor = seg_end;
    }
    let mut merged: Vec<Segment> = Vec::with_capacity(after.len());
    for seg in after {
        if let (Some(Segment::Gap(prev)), Segment::Gap(next)) = (merged.last_mut(), &seg) {
            prev.duration += next.duration;
        } else {
            merged.push(seg);
        }
    }
    Ok(merged)
}

fn push_gap(after: &mut Vec<Segment>, gap: Seconds) {
    if let Some(Segment::Gap(prev)) = after.last_mut() {
        prev.duration += gap;
    } else {
        after.push(Segment::Gap(Gap { duration: gap }));
    }
}

fn replace_track_ops(track: usize, before: &[Segment], after: &[Segment]) -> Vec<EditOp> {
    let mut ops = Vec::with_capacity(before.len() + after.len());
    for index in (0..before.len()).rev() {
        ops.push(EditOp::Remove {
            track,
            index,
            segment: before[index].clone(),
        });
    }
    for (index, segment) in after.iter().enumerate() {
        ops.push(EditOp::Insert {
            track,
            index,
            segment: segment.clone(),
        });
    }
    ops
}

fn normalize_link(project: &mut Project, link: LinkId) {
    let mut tracks = Vec::new();
    for (ti, tr) in project.timeline.tracks.iter().enumerate() {
        for seg in &tr.segments {
            if let Segment::Clip(c) = seg
                && c.link == Some(link)
            {
                tracks.push((ti, c.id));
            }
        }
    }
    let distinct: HashSet<usize> = tracks.iter().map(|(ti, _)| *ti).collect();
    if tracks.len() < 2 || distinct.len() != tracks.len() {
        for (ti, id) in tracks {
            if let Some(tr) = project.timeline.track_mut(ti)
                && let Some(index) = tr.clip_index(id)
                && let Segment::Clip(c) = &mut tr.segments[index]
            {
                c.link = None;
            }
        }
    }
}
