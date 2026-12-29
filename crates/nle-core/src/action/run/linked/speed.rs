//! Speed planning for linked clips and for unlinked clips beside a transition
//! touching a linked side: reconcile linked audio compensation and multi-cam
//! peer transitions on a clone before one post-diff plan.

use std::collections::HashSet;

use crate::edit::{self, EditError};
use crate::project::{LinkId, Project};
use crate::time::{Seconds, secs_f64};
use crate::timeline::Segment;

use super::{
    LinkedPlan, Member, delete, find_clip, members_of, peer_transitions, segment_link, speed_audio,
};

// -------------------------------------------------------------------- speed

struct PeerTarget {
    addressed: u32,
    track: usize,
    id: u32,
    link: LinkId,
}

fn transition_info(
    project: &Project,
    track: usize,
    id: u32,
    link: LinkId,
) -> Result<(Seconds, crate::timeline::Transition), EditError> {
    let tr = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?;
    let index = tr
        .segments
        .iter()
        .position(|seg| matches!(seg, Segment::Transition(t) if t.id == id))
        .ok_or_else(|| {
            EditError::LinkGroup(link.get(), format!("linked transition #{id} vanished"))
        })?;
    let Segment::Transition(t) = &tr.segments[index] else {
        unreachable!("located a transition segment")
    };
    Ok((tr.start_of(index), t.clone()))
}

/// Collect transitions adjacent to `member` that participate on its side and
/// touch a linked side, validating peer transitions for linked video members.
fn adjacent_affected_transitions(
    project: &Project,
    member: &Member,
    affected: &mut std::collections::BTreeSet<u32>,
    peers: &mut Vec<PeerTarget>,
) -> Result<(), EditError> {
    let Some(tr) = project.timeline.track(member.track) else {
        return Ok(());
    };
    if tr.kind != crate::timeline::TrackKind::Video {
        return Ok(());
    }
    let Some(si) = tr.clip_index(member.clip.id) else {
        return Ok(());
    };
    for ti in [si.checked_sub(1), Some(si + 1)].into_iter().flatten() {
        let Some(Segment::Transition(t)) = tr.segments.get(ti) else {
            continue;
        };
        let outgoing = ti > si;
        let side = if outgoing { &t.a } else { &t.b };
        let participates = match side {
            crate::timeline::TransitionSource::Clip {
                asset,
                src_in,
                owner: None,
                ..
            } if outgoing => *asset == member.clip.asset && *src_in == member.clip.asset_out,
            crate::timeline::TransitionSource::Clip {
                asset,
                src_out,
                owner: None,
                ..
            } => !outgoing && *asset == member.clip.asset && *src_out == member.clip.asset_in,
            _ => false,
        };
        if !participates {
            continue;
        }
        let left_link = ti
            .checked_sub(1)
            .and_then(|i| tr.segments.get(i))
            .and_then(segment_link);
        let right_link = tr.segments.get(ti + 1).and_then(segment_link);
        if member.clip.link.is_none() && left_link.is_none() && right_link.is_none() {
            continue;
        }
        affected.insert(t.id);
        let link = left_link
            .or(right_link)
            .expect("transition touches a linked side");
        for (peer_track, peer_id) in peer_transitions(project, member.track, ti)? {
            affected.insert(peer_id);
            peers.push(PeerTarget {
                addressed: t.id,
                track: peer_track,
                id: peer_id,
                link,
            });
        }
    }
    Ok(())
}

/// Plan `SetSpeed` when the addressed clip is linked, or when it is unlinked
/// but beside a transition touching a linked side.
pub(crate) fn speed_plan(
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
        let mut affected = std::collections::BTreeSet::new();
        let mut peers = Vec::new();
        adjacent_affected_transitions(project, &member, &mut affected, &mut peers)?;
        if affected.is_empty() {
            return Ok(None);
        }
        let mut post = project.clone();
        let batch = edit::set_speed_on(&post, member.track, member.clip.id, rate)?;
        let desc = batch.desc;
        for op in &batch.ops {
            op.apply(&mut post)?;
        }
        // Multi-cam linked video peers keep their own transition segments; retime
        // them to the addressed transition's new duration so their linked video
        // handles and audio reconciliation stay aligned.
        for target in &peers {
            let (_, addressed) =
                transition_info(&post, member.track, target.addressed, target.link)?;
            let (peer_start, peer) = transition_info(&post, target.track, target.id, target.link)?;
            if peer.dur == addressed.dur {
                continue;
            }
            let Some(batch) = edit::edit_transition_on(
                &post,
                target.track,
                secs_f64(&peer_start),
                None,
                Some(addressed.dur),
            )?
            else {
                continue;
            };
            for op in &batch.ops {
                op.apply(&mut post)?;
            }
        }
        let _reconciled = speed_audio::reconcile_after_speed(project, &mut post, &affected)?;
        let mut tracks = HashSet::new();
        tracks.insert(member.track);
        let desc = format!("{desc} (linked transition)");
        return Ok(Some(delete::plan_from_post(project, &post, tracks, desc)));
    };
    let members = members_of(project, link)?;
    let mut affected = std::collections::BTreeSet::new();
    for m in &members {
        adjacent_affected_transitions(project, m, &mut affected, &mut Vec::new())?;
    }
    let mut post = project.clone();
    let mut desc = String::new();
    let mut member_tracks = HashSet::new();
    for (i, m) in members.iter().enumerate() {
        let batch = edit::set_speed_on(&post, m.track, m.clip.id, rate)?;
        if i == 0 {
            desc = batch.desc;
        }
        for op in &batch.ops {
            op.apply(&mut post)?;
        }
        member_tracks.insert(m.track);
    }
    let _reconciled = speed_audio::reconcile_after_speed(project, &mut post, &affected)?;
    desc = format!("{} (linked {} clips)", desc, members.len());
    Ok(Some(delete::plan_from_post(
        project,
        &post,
        member_tracks,
        desc,
    )))
}
