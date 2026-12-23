//! `nile intent`: the human side of the expert hand-off.
//!
//! List/show are reads. Approve/skip/reject write only the intent store;
//! apply is the one project write, through `Session::apply_intent` so the CAS,
//! one-undo-batch and save rules match `nile serve`.

use std::path::Path;

use anyhow::Result;

use nle_core::{
    Actor, AnnotationStatus, CheckResult, EvidenceBundle, EvidenceRefs, Intent, IntentState,
    PlayheadAnchor, PreviewOutcome, Seconds, format_seconds,
};
use nle_protocol::{Outcome as WireOutcome, Preview as WirePreview};

use crate::session::Session;
use crate::{say, say_err};

use crate::IntentCmd;

pub(crate) fn cmd_intent(project_path: &Path, action: &IntentCmd) -> Result<()> {
    // List/show are reads: load without the legacy sidecar copy-in so a read
    // cannot create `.nile/`.
    let mut session = match action {
        IntentCmd::Ls { .. } | IntentCmd::Show { .. } | IntentCmd::Preview { .. } => {
            Session::load_readonly(project_path)?
        }
        _ => Session::load(project_path)?,
    };
    match action {
        IntentCmd::Ls { json, sequence } => {
            let summaries = session.list_intents(*sequence)?;
            if *json {
                let intents: Result<Vec<Intent>> = summaries
                    .iter()
                    .map(|summary| session.get_intent(summary.id).map_err(Into::into))
                    .collect();
                say!("{}", serde_json::to_string_pretty(&intents?)?);
                return Ok(());
            }
            if summaries.is_empty() {
                say!("no intents");
                return Ok(());
            }
            for intent in summaries {
                let alternate = intent
                    .alternate
                    .as_ref()
                    .map(|work| {
                        let target = if work.sequence == 0 {
                            "new".to_string()
                        } else {
                            format!("seq {}", work.sequence)
                        };
                        let plan = if work.sequence_plan {
                            " · sequence step"
                        } else {
                            ""
                        };
                        format!(
                            " · alt {target}: {} action(s), {} expectation(s){plan}",
                            work.actions, work.expectations
                        )
                    })
                    .unwrap_or_default();
                say!(
                    "#{} {:<9} {}/{} seq {:<3} {} · {} action(s) · {} expectation(s){} · {}",
                    intent.id,
                    state_label(intent.state),
                    intent.expert,
                    intent.expert_version,
                    intent.sequence,
                    intent.title,
                    intent.actions,
                    intent.expectations,
                    alternate,
                    approval_label(&intent.approval, intent.state)
                );
            }
            Ok(())
        }
        IntentCmd::Show { id, json } => {
            let intent = session.get_intent(*id)?;
            if *json {
                say!("{}", serde_json::to_string_pretty(&intent)?);
                return Ok(());
            }
            print_intent(&intent);
            Ok(())
        }
        IntentCmd::Preview { id, json } => preview_intent_command(&mut session, *id, *json),
        IntentCmd::Approve { id } => {
            let intent = session.approve_intent(*id, Actor::Human)?;
            say!("✓ intent #{} approved by human", intent.id);
            Ok(())
        }
        IntentCmd::Skip { id, policy, reason } => {
            let actor = match policy {
                Some(id) => Actor::Policy(id.clone()),
                None => Actor::Human,
            };
            let intent = session.skip_intent(*id, actor, policy.clone(), reason)?;
            say!(
                "✓ intent #{} skipped by {} — {}",
                intent.id,
                actor_label(&intent.approval.by),
                intent.approval.reason
            );
            Ok(())
        }
        IntentCmd::Reject { id, reason } => {
            let intent = session.reject_intent(*id, Actor::Human, reason)?;
            say!("✓ intent #{} rejected", intent.id);
            Ok(())
        }
        IntentCmd::Apply { id, base_revision } => {
            let revision = (*base_revision).unwrap_or_else(|| session.revision());
            let applied = session.apply_intent(*id, revision)?;
            for warning in &applied.warnings {
                say_err!("{warning}");
            }
            if applied.outcome.changed {
                say!(
                    "✓ intent #{} applied — {}",
                    applied.intent.id,
                    applied.outcome.desc
                );
            } else {
                say!(
                    "✓ intent #{} applied — no project change",
                    applied.intent.id
                );
            }
            Ok(())
        }
    }
}

fn print_intent(intent: &Intent) {
    say!(
        "intent #{} [{}] {}/{} → sequence {}",
        intent.id,
        state_label(intent.state),
        intent.expert,
        intent.expert_version,
        intent.sequence
    );
    if !intent.title.is_empty() {
        say!("  {}", intent.title);
    }
    if !intent.brief.is_empty() {
        say!("  {}", intent.brief);
    }
    if !intent.review_note.is_empty() {
        say!("  note: {}", intent.review_note);
    }
    if let Some(plan) = &intent.sequence_plan {
        say!(
            "  plan: {}",
            serde_json::to_string(plan).unwrap_or_default()
        );
    }
    if !intent.actions.is_empty() {
        say!("  actions:");
        for action in &intent.actions {
            say!(
                "    - {}",
                serde_json::to_string(action).unwrap_or_else(|_| "?".into())
            );
        }
    }
    if !intent.expectations.is_empty() {
        say!("  expectations: {}", intent.expectations.len());
    }
    if let Some(work) = &intent.alternate {
        let target = if work.sequence == 0 {
            "new sequence".to_string()
        } else {
            format!("sequence {}", work.sequence)
        };
        say!("  alternate ({target}):");
        if let Some(plan) = &work.sequence_plan {
            say!(
                "    plan: {}",
                serde_json::to_string(plan).unwrap_or_default()
            );
        }
        if !work.actions.is_empty() {
            say!("    actions:");
            for action in &work.actions {
                say!(
                    "      - {}",
                    serde_json::to_string(action).unwrap_or_else(|_| "?".into())
                );
            }
        }
        if !work.expectations.is_empty() {
            say!("    expectations: {}", work.expectations.len());
        }
        if !work.payload.is_null() {
            say!(
                "    payload: {}",
                serde_json::to_string(&work.payload).unwrap_or_default()
            );
        }
    }
    if !intent.artifacts.is_empty() {
        say!("  artifacts:");
        for artifact in &intent.artifacts {
            say!(
                "    - {} · {} bytes · {}",
                artifact.name,
                artifact.bytes,
                artifact.path
            );
        }
    }
    if !intent.payload.is_null() {
        say!(
            "  payload: {}",
            serde_json::to_string(&intent.payload).unwrap_or_default()
        );
    }
    say!(
        "  approval: {} · base revision {}",
        approval_label(&intent.approval, intent.state),
        intent.base_revision
    );
}

fn state_label(state: IntentState) -> &'static str {
    match state {
        IntentState::Draft => "draft",
        IntentState::Proposed => "proposed",
        IntentState::Approved => "approved",
        IntentState::Applied => "applied",
        IntentState::Rejected => "rejected",
        IntentState::Superseded => "superseded",
    }
}

fn approval_label(approval: &nle_core::Approval, state: IntentState) -> String {
    if approval.skipped {
        format!(
            "skipped by {}{}",
            actor_label(&approval.by),
            approval
                .policy
                .as_deref()
                .map(|policy| format!(" ({policy})"))
                .unwrap_or_default()
        )
    } else if state == IntentState::Approved || state == IntentState::Applied {
        format!("approved by {}", actor_label(&approval.by))
    } else if !approval.required {
        "not required".to_string()
    } else {
        "needs approval".to_string()
    }
}

fn actor_label(actor: &Actor) -> String {
    match actor {
        Actor::Human => "human".to_string(),
        Actor::Agent(name) => format!("agent:{name}"),
        Actor::Analysis(name) => format!("analysis:{name}"),
        Actor::Policy(name) => format!("policy:{name}"),
    }
}

fn preview_intent_command(session: &mut Session, id: u64, json: bool) -> Result<()> {
    let preview = session.preview_intent(id)?;
    if json {
        print_preview_json(session, &preview)?;
    } else {
        print_preview(&preview);
    }
    Ok(())
}

/// The `intent.preview` reply shape, so `--json` and a protocol client agree.
fn print_preview_json(session: &Session, preview: &PreviewOutcome) -> Result<()> {
    let playhead = match preview
        .evidence
        .as_ref()
        .and_then(|evidence| evidence.diff.playhead.explicit)
    {
        Some(at) => Some(at),
        None => preview
            .outcome
            .playhead
            .map(|frame| frame_seconds(session, frame))
            .transpose()?,
    };
    let value = WirePreview {
        outcome: WireOutcome {
            revision: session.revision(),
            depth: session.depth() as u64,
            desc: preview.outcome.desc.clone(),
            changed: preview.outcome.changed,
            playhead,
            diff: Some(preview.diff.clone()),
            warnings: preview.warnings.clone(),
            created: Vec::new(),
            anchor: Some(session.project().playhead),
        },
        evidence: preview.evidence.clone(),
    };
    say!("{}", serde_json::to_string_pretty(&value)?);
    Ok(())
}

fn frame_seconds(session: &Session, frame: i64) -> Result<Seconds> {
    match session.project().fps.as_ref() {
        Some(fps) => nle_core::frames_to_seconds(frame, *fps).ok_or_else(|| {
            anyhow::anyhow!("playhead frame {frame} is not representable at the project frame rate")
        }),
        None => Ok(Seconds::from_integer(frame)),
    }
}

fn print_preview(preview: &PreviewOutcome) {
    let status = if preview.outcome.changed {
        "changed"
    } else {
        "no change"
    };
    say!("intent preview — {} ({status})", preview.outcome.desc);
    for warning in &preview.warnings {
        say!("  warning: {warning}");
    }
    let Some(evidence) = &preview.evidence else {
        say!("  evidence: unavailable");
        return;
    };
    print_provenance(evidence);
    print_evidence_diff(evidence);
    print_expectations(evidence);
    print_refs(&evidence.refs);
}

fn print_provenance(evidence: &EvidenceBundle) {
    let p = &evidence.provenance;
    say!(
        "  provenance: intent #{} by {}/{} · {} · base revision {} · created {}",
        p.intent,
        p.expert,
        p.expert_version,
        actor_label(&p.actor),
        p.base_revision,
        p.created
    );
}

fn print_evidence_diff(evidence: &EvidenceBundle) {
    let diff = &evidence.diff;
    if diff.sequences.is_empty() {
        say!("  diff: no sequence changes");
    } else {
        say!("  diff:");
    }
    for sequence in &diff.sequences {
        let before = sequence
            .before_duration
            .as_ref()
            .map(format_seconds)
            .unwrap_or_else(|| "—".into());
        let after = sequence
            .after_duration
            .as_ref()
            .map(format_seconds)
            .unwrap_or_else(|| "—".into());
        let delta = format_seconds(&sequence.duration_delta);
        let sign = if sequence.duration_delta > Seconds::from_integer(0) {
            "+"
        } else {
            ""
        };
        let settings = if sequence.settings_changed {
            " · settings"
        } else {
            ""
        };
        say!(
            "    sequence #{}: {}s → {}s (Δ {sign}{delta}s){settings}",
            sequence.sequence,
            before,
            after
        );
        for track in &sequence.tracks {
            let mut parts = Vec::new();
            if let (Some(before), Some(after)) = (track.before_segments, track.after_segments) {
                parts.push(format!("{before} → {after} segments"));
            } else if track.before_segments.is_none() {
                parts.push(format!(
                    "added ({} segments)",
                    track.after_segments.unwrap_or(0)
                ));
            } else {
                parts.push(format!(
                    "removed ({} segments)",
                    track.before_segments.unwrap_or(0)
                ));
            }
            if track.kind_changed {
                parts.push("kind changed".into());
            }
            if track.muted_changed {
                parts.push("muted changed".into());
            }
            if track.sync_changed {
                parts.push("sync changed".into());
            }
            if !track.added_clips.is_empty() {
                parts.push(format!("+clips {:?}", track.added_clips));
            }
            if !track.removed_clips.is_empty() {
                parts.push(format!("-clips {:?}", track.removed_clips));
            }
            if !track.changed_clips.is_empty() {
                parts.push(format!("~clips {:?}", track.changed_clips));
            }
            say!("      track {}: {}", track.track, parts.join(", "));
        }
    }
    print_playhead(&diff.playhead);
}

fn print_playhead(playhead: &nle_core::PlayheadEvidence) {
    let anchor = playhead
        .anchor
        .as_ref()
        .map(anchor_label)
        .unwrap_or_else(|| "none".into());
    let explicit = playhead
        .explicit
        .as_ref()
        .map(|at| format!(" · explicit {}", format_seconds(at)))
        .unwrap_or_default();
    let moved = if playhead.moved { " · moves" } else { "" };
    say!(
        "    playhead: seq #{} {}s → seq #{} {}s · anchor {anchor}{explicit}{moved}",
        playhead.sequence_before,
        format_seconds(&playhead.before),
        playhead.sequence_after,
        format_seconds(&playhead.after)
    );
}

fn anchor_label(anchor: &PlayheadAnchor) -> String {
    match anchor {
        PlayheadAnchor::Clip { clip, source } => {
            format!("clip #{clip} @ {}s", format_seconds(source))
        }
        PlayheadAnchor::Gap => "gap".into(),
        PlayheadAnchor::Text { id } => format!("text #{id}"),
        PlayheadAnchor::Adjustment { id } => format!("adjustment #{id}"),
        PlayheadAnchor::Transition { id } => format!("transition #{id}"),
    }
}

fn print_expectations(evidence: &EvidenceBundle) {
    if evidence.expectations.is_empty() {
        say!("  expectations: none");
        return;
    }
    say!("  expectations:");
    for verdict in &evidence.expectations {
        let check = &verdict.outcome;
        let glyph = match check.result {
            CheckResult::Pass => "✓",
            CheckResult::Fail => "✗",
            CheckResult::Unverifiable => "?",
        };
        let result = match check.result {
            CheckResult::Pass => "pass",
            CheckResult::Fail => "fail",
            CheckResult::Unverifiable => "unverifiable",
        };
        let mut line = format!(
            "    {glyph} {result} #{} {} on sequence #{}",
            check.id, check.check, verdict.sequence
        );
        if let Some((from, to)) = check.frames {
            line.push_str(&format!(" f{from}..{to}"));
        }
        if let Some(detail) = &check.detail {
            line.push_str(&format!(" — {detail}"));
        }
        if check.status == AnnotationStatus::Resolved {
            line.push_str(" [resolved]");
        }
        say!("{line}");
    }
}

fn print_refs(refs: &EvidenceRefs) {
    say!("  evidence refs:");
    say!("    stills: {}", refs.stills.len());
    for still in &refs.stills {
        let clip = still
            .clip
            .map(|clip| format!(" · clip #{clip}"))
            .unwrap_or_default();
        say!(
            "      seq #{} @ {}s (frame {}){clip}",
            still.sequence,
            format_seconds(&still.at),
            still.frame
        );
    }
    if let Some(sheet) = &refs.contact_sheet {
        say!(
            "    contact sheet: seq #{} {}s–{}s · {} columns · timestamps {}",
            sheet.sequence,
            format_seconds(&sheet.start),
            format_seconds(&sheet.end),
            sheet.columns,
            sheet.timestamps
        );
    }
    if !refs.audio_summary.is_empty() {
        say!("    audio summaries:");
        for summary in &refs.audio_summary {
            let before = summary
                .before
                .as_ref()
                .map(audio_label)
                .unwrap_or_else(|| "—".into());
            let after = summary
                .after
                .as_ref()
                .map(audio_label)
                .unwrap_or_else(|| "—".into());
            say!("      seq #{}: {before} → {after}", summary.sequence);
        }
    }
    if !refs.reports.is_empty() {
        say!("    projected reports:");
        for report in &refs.reports {
            say!(
                "      seq #{} @ revision {} · {} frame(s) · {} expectation(s)",
                report.sequence,
                report.revision,
                report.frame_count,
                report.expectations
            );
        }
    }
}

fn audio_label(audio: &nle_core::AudioSnapshot) -> String {
    format!(
        "{}s, audio {}, source {}, normalize {}, fades {}/{}s, {} track(s)/{} clip(s)",
        format_seconds(&audio.duration),
        audio.has_audio,
        audio.audio_source.label(),
        audio.normalize,
        format_seconds(&audio.fade_in),
        format_seconds(&audio.fade_out),
        audio.audio_tracks,
        audio.audio_clips
    )
}
