//! The intent-review panel: proposal rows, selected brief, preview evidence
//! and the note/reject composer.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use nle_core::{
    CheckResult, EvidenceBundle, EvidenceDiff, EvidenceRefs, IntentState, PlayheadAnchor, Seconds,
    format_seconds,
};
use nle_protocol::IntentSummary;

use super::super::intent::{intents_sel, is_reviewable};
use super::super::state::{IntentComposer, IntentReview, IntentsState};
use super::super::{App, Mode};

pub(crate) fn render_intents(f: &mut Frame, area: Rect, app: &App) {
    let block = Block::bordered().title(" intents ");
    let inner = block.inner(area);
    f.render_widget(block, area);
    let Some(state) = (match &app.mode {
        Mode::Intents(state) => Some(state),
        _ => None,
    }) else {
        return;
    };
    if state.items.is_empty() {
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "no intents — experts propose through intent.propose",
                Style::default().fg(Color::DarkGray),
            ))),
            inner,
        );
        return;
    }
    let sel = intents_sel(app).unwrap_or(0);
    let mut rows: Vec<Line> = Vec::new();
    for (index, intent) in state.items.iter().enumerate() {
        let alternates = state
            .items
            .iter()
            .filter(|other| {
                other.id != intent.id
                    && other.base_revision == intent.base_revision
                    && is_reviewable(other.state)
            })
            .count();
        let alt = if alternates > 0 { " ~alt" } else { "" };
        let text = format!(
            " #{:<3} {:<9} {:<12} seq {:<3} {}{alt}",
            intent.id,
            state_label(intent.state),
            format!("{}/{}", intent.expert, intent.expert_version),
            intent.sequence,
            shorten(&intent.title, 34)
        );
        let style = if index == sel {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };
        rows.push(Line::from(Span::styled(text, style)));
        if index == sel {
            push_details(&mut rows, state, intent);
        }
    }
    let height = inner.height as usize;
    let details = rows.len().saturating_sub(state.items.len());
    let selected_end = sel + 1 + details;
    let scroll = if height == 0 {
        0
    } else {
        // Show the selected row and as much of its details as fits; when the
        // details are taller than the panel, keep the selected row on top.
        selected_end.saturating_sub(height).min(sel)
    };
    f.render_widget(
        Paragraph::new(rows).scroll((scroll.min(u16::MAX as usize) as u16, 0)),
        inner,
    );
}

fn push_details(rows: &mut Vec<Line>, state: &IntentsState, intent: &IntentSummary) {
    rows.push(Line::from(""));
    if !intent.brief.is_empty() {
        rows.push(Line::from(Span::styled(
            format!("  {}", shorten(&intent.brief, 96)),
            Style::default().fg(Color::Yellow),
        )));
    }
    rows.push(Line::from(Span::styled(
        format!(
            "  {} action(s) · {} expectation(s) · {} · base rev {}",
            intent.actions,
            intent.expectations,
            approval_label(intent),
            intent.base_revision
        ),
        Style::default().fg(Color::DarkGray),
    )));
    if !intent.review_note.is_empty() {
        rows.push(Line::from(Span::styled(
            format!("  note: {}", shorten(&intent.review_note, 92)),
            Style::default().fg(Color::Magenta),
        )));
    }
    if let Some(alternate) = &intent.alternate {
        let target = if alternate.sequence == 0 {
            "new sequence".to_string()
        } else {
            format!("seq {}", alternate.sequence)
        };
        let plan = if alternate.sequence_plan {
            " · sequence step"
        } else {
            ""
        };
        rows.push(Line::from(Span::styled(
            format!(
                "  alternate: {target} · {} action(s) · {} expectation(s){plan}",
                alternate.actions, alternate.expectations
            ),
            Style::default().fg(Color::DarkGray),
        )));
    }
    push_alternates(rows, state, intent);
    push_review(rows, state, intent);
    if let Some(composer) = &state.composer {
        push_composer(rows, composer);
    }
}

fn push_alternates(rows: &mut Vec<Line>, state: &IntentsState, intent: &IntentSummary) {
    let alternates: Vec<String> = state
        .items
        .iter()
        .filter(|other| {
            other.id != intent.id
                && other.base_revision == intent.base_revision
                && is_reviewable(other.state)
        })
        .map(|other| format!("#{} {}", other.id, shorten(&other.title, 24)))
        .collect();
    if alternates.is_empty() {
        return;
    }
    rows.push(Line::from(Span::styled(
        format!(
            "  alternates on base r{}: {}",
            intent.base_revision,
            alternates.join(" · ")
        ),
        Style::default().fg(Color::Blue),
    )));
}

fn push_review(rows: &mut Vec<Line>, state: &IntentsState, intent: &IntentSummary) {
    match &state.review {
        IntentReview::None => {
            if !is_reviewable(intent.state) {
                rows.push(Line::from(Span::styled(
                    format!(
                        "  preview: {} — no pending preview",
                        state_label(intent.state)
                    ),
                    Style::default().fg(Color::DarkGray),
                )));
            }
        }
        IntentReview::Refused(message) => {
            rows.push(Line::from(Span::styled(
                "  preview refused:",
                Style::default().fg(Color::Red),
            )));
            push_wrapped(rows, "    ", message, Style::default().fg(Color::Red), 72);
        }
        IntentReview::Ready(preview) => {
            for warning in &preview.warnings {
                rows.push(Line::from(Span::styled(
                    format!("  warning: {}", shorten(warning, 92)),
                    Style::default().fg(Color::Yellow),
                )));
            }
            if let Some(evidence) = &preview.evidence {
                push_evidence(rows, evidence);
            } else {
                rows.push(Line::from(Span::styled(
                    "  preview: no evidence bundle",
                    Style::default().fg(Color::DarkGray),
                )));
            }
        }
    }
}

fn push_wrapped(rows: &mut Vec<Line>, indent: &str, text: &str, style: Style, width: usize) {
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && line.len() + 1 + word.len() > width {
            rows.push(Line::from(Span::styled(format!("{indent}{line}"), style)));
            line.clear();
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        rows.push(Line::from(Span::styled(format!("{indent}{line}"), style)));
    }
}

fn push_evidence(rows: &mut Vec<Line>, evidence: &EvidenceBundle) {
    rows.push(Line::from(Span::styled(
        format!(
            "  preview — {}/{} by {}",
            evidence.provenance.expert,
            evidence.provenance.expert_version,
            shorten(&evidence.provenance.actor.actor_label(), 32)
        ),
        Style::default().fg(Color::Cyan),
    )));
    push_diff(rows, &evidence.diff);
    push_verdicts(rows, evidence);
    push_refs(rows, &evidence.refs);
}

trait ActorLabel {
    fn actor_label(&self) -> String;
}

impl ActorLabel for nle_core::Actor {
    fn actor_label(&self) -> String {
        match self {
            nle_core::Actor::Human => "human".into(),
            nle_core::Actor::Agent(name) => format!("agent:{name}"),
            nle_core::Actor::Analysis(name) => format!("analysis:{name}"),
            nle_core::Actor::Policy(name) => format!("policy:{name}"),
        }
    }
}

fn push_diff(rows: &mut Vec<Line>, diff: &EvidenceDiff) {
    if diff.sequences.is_empty() {
        rows.push(Line::from("  diff: no sequence changes"));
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
        rows.push(Line::from(format!(
            "  diff seq #{}: {before}s → {after}s (Δ {sign}{delta}s){settings}",
            sequence.sequence
        )));
        for track in &sequence.tracks {
            let mut parts = Vec::new();
            if let (Some(before), Some(after)) = (track.before_segments, track.after_segments) {
                parts.push(format!("{before}→{after} segments"));
            } else if track.before_segments.is_none() {
                parts.push(format!(
                    "added {} segments",
                    track.after_segments.unwrap_or(0)
                ));
            } else {
                parts.push(format!(
                    "removed {} segments",
                    track.before_segments.unwrap_or(0)
                ));
            }
            if track.kind_changed {
                parts.push("kind".into());
            }
            if track.muted_changed {
                parts.push("muted".into());
            }
            if track.sync_changed {
                parts.push("sync".into());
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
            rows.push(Line::from(format!(
                "    track {}: {}",
                track.track,
                parts.join(", ")
            )));
        }
    }
    let playhead = &diff.playhead;
    let anchor = playhead
        .anchor
        .as_ref()
        .map(anchor_label)
        .unwrap_or_else(|| "none".into());
    let explicit = playhead
        .explicit
        .as_ref()
        .map(|at| format!(" · explicit {}s", format_seconds(at)))
        .unwrap_or_default();
    let moved = if playhead.moved { " · moves" } else { "" };
    rows.push(Line::from(format!(
        "  playhead: seq #{} {}s → seq #{} {}s · anchor {anchor}{explicit}{moved}",
        playhead.sequence_before,
        format_seconds(&playhead.before),
        playhead.sequence_after,
        format_seconds(&playhead.after)
    )));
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

fn push_verdicts(rows: &mut Vec<Line>, evidence: &EvidenceBundle) {
    if evidence.expectations.is_empty() {
        rows.push(Line::from("  verdicts: none"));
        return;
    }
    for verdict in &evidence.expectations {
        let outcome = &verdict.outcome;
        let (glyph, result, color) = match outcome.result {
            CheckResult::Pass => ("✓", "pass", Color::Green),
            CheckResult::Fail => ("✗", "fail", Color::Red),
            CheckResult::Unverifiable => ("?", "unverifiable", Color::Yellow),
        };
        let mut text = format!(
            "  {glyph} {result} #{} {} seq #{}",
            outcome.id, outcome.check, verdict.sequence
        );
        if let Some((from, to)) = outcome.frames {
            text.push_str(&format!(" f{from}..{to}"));
        }
        if let Some(detail) = &outcome.detail {
            text.push_str(&format!(" — {}", shorten(detail, 54)));
        }
        rows.push(Line::from(Span::styled(text, Style::default().fg(color))));
    }
}

fn push_refs(rows: &mut Vec<Line>, refs: &EvidenceRefs) {
    if refs.stills.is_empty() {
        rows.push(Line::from("  stills: none"));
    } else {
        for still in &refs.stills {
            let clip = still
                .clip
                .map(|clip| format!(" · clip #{clip}"))
                .unwrap_or_default();
            rows.push(Line::from(format!(
                "  still seq #{} @ {}s f{}{clip}",
                still.sequence,
                format_seconds(&still.at),
                still.frame
            )));
        }
    }
    if let Some(sheet) = &refs.contact_sheet {
        rows.push(Line::from(format!(
            "  sheet seq #{} {}s–{}s · {} cols",
            sheet.sequence,
            format_seconds(&sheet.start),
            format_seconds(&sheet.end),
            sheet.columns
        )));
    }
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
        rows.push(Line::from(format!(
            "  audio seq #{}: {before} → {after}",
            summary.sequence
        )));
    }
    for report in &refs.reports {
        rows.push(Line::from(format!(
            "  report seq #{} r{} {}f · {} check(s)",
            report.sequence, report.revision, report.frame_count, report.expectations
        )));
    }
}

fn audio_label(audio: &nle_core::AudioSnapshot) -> String {
    format!(
        "{}s audio {}",
        format_seconds(&audio.duration),
        if audio.has_audio { "yes" } else { "no" }
    )
}

fn push_composer(rows: &mut Vec<Line>, composer: &IntentComposer) {
    rows.push(Line::from(Span::styled(
        format!("  {}> {}", composer.kind.label(), composer.text),
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD),
    )));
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

fn approval_label(intent: &IntentSummary) -> String {
    if intent.approval.skipped {
        "skipped".to_string()
    } else if matches!(intent.state, IntentState::Approved | IntentState::Applied) {
        "approved".to_string()
    } else if !intent.approval.required {
        "approval not required".to_string()
    } else {
        "needs approval".to_string()
    }
}

fn shorten(text: &str, max: usize) -> String {
    let mut s: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        s.push('…');
    }
    s
}
