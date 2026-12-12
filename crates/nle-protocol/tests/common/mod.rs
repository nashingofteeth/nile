//! Shared fixtures for the `wire_*` integration targets: a fake handler that
//! answers every `Call`, plus the encode/serve/decode helpers. Each target is
//! its own binary, so this module is compiled once per topic; `dead_code` is
//! allowed because a topic only touches the pieces it needs.

#![allow(dead_code)]

use std::io::Cursor;
use std::path::{Path, PathBuf};

use nle_core::analysis::{AnalyzerInfo, ProductKind, Transcript, Word};
use nle_core::expect::{CheckOutcome, CheckReport, CheckSummary, ReportRef};
use nle_core::jobs::{ExportPreset, JobExport, JobProgress, JobRecord, JobState};
use nle_core::{
    Action, Actor, AnnotationStatus, ArtifactRef, AudioSettings, CheckResult, Intent,
    IntentExpectation, IntentScope, IntentSequence, Project, ProjectDiff, Seconds,
};
use nle_protocol::{
    AnalysisHash, AnalysisKind, AnalysisListReply, AnalysisRecord, AnalysisSummary, AnnotationList,
    Call, Client, ClientError, Event, Handler, HistoryList, Id, IntentApplied, IntentListReply,
    IntentSummary, JobList, JobPruneReply, MediaAsset, MediaList, MediaUsage, Outcome,
    PlayheadReply, Preview, Reply, Request, Response, RpcError, SequenceList,
    SequenceOriginSummary, SequenceReply, SequenceSummary, Server, TranscribeReply,
};

pub struct Fake {
    pub revision: u64,
    pub events: Vec<Event>,
    pub last_from: Option<Seconds>,
}

impl Fake {
    pub fn new(revision: u64) -> Self {
        Self {
            revision,
            events: Vec::new(),
            last_from: None,
        }
    }

    fn check(&self, base_revision: u64) -> Result<(), RpcError> {
        if base_revision == self.revision {
            Ok(())
        } else {
            Err(RpcError::revision_conflict(base_revision, self.revision))
        }
    }
}

impl Handler for Fake {
    fn handle(&mut self, call: &Call) -> Result<Reply, RpcError> {
        match call {
            Call::ProjectShow => {
                let mut project = Project::new();
                project.revision = self.revision;
                Ok(Reply::Project(project))
            }
            Call::Hello => Ok(Reply::Hello(nle_protocol::Hello::new(self.revision, 0, 1))),
            Call::TimelineEdl { track } => Ok(Reply::Edl(format!("TITLE: fake {track:?}"))),
            Call::ActionPreview {
                base_revision,
                actions,
                from,
            } => {
                self.check(*base_revision)?;
                self.last_from = *from;
                Ok(Reply::Preview(Preview {
                    outcome: Outcome {
                        revision: self.revision,
                        depth: 0,
                        desc: format!("preview {}", actions.first().map_or(0, Action::slot)),
                        changed: true,
                        playhead: None,
                    },
                    diff: ProjectDiff::default(),
                    warnings: Vec::new(),
                }))
            }
            Call::ActionApply {
                base_revision,
                actions,
                from,
            } => {
                self.check(*base_revision)?;
                self.last_from = *from;
                self.revision += 1;
                // The real handler computes this from nle_core::Outcome
                // frames (a blend midpoint, the trimmed edge); it must not
                // echo the request anchor.
                let playhead = Seconds::new(5, 2);
                self.events.push(Event::ProjectChanged {
                    revision: self.revision,
                });
                self.events.push(Event::Playhead { at: playhead });
                Ok(Reply::Outcome(Outcome {
                    revision: self.revision,
                    depth: 0,
                    desc: format!("applied {}", actions.first().map_or(0, Action::slot)),
                    changed: true,
                    playhead: Some(playhead),
                }))
            }
            Call::Undo { base_revision } => {
                self.check(*base_revision)?;
                self.revision = self.revision.saturating_sub(1);
                Ok(Reply::Outcome(Outcome {
                    revision: self.revision,
                    depth: 0,
                    desc: "undo".to_string(),
                    changed: true,
                    playhead: None,
                }))
            }
            Call::Redo { base_revision } => {
                self.check(*base_revision)?;
                self.revision += 1;
                Ok(Reply::Outcome(Outcome {
                    revision: self.revision,
                    depth: 0,
                    desc: "redo".to_string(),
                    changed: true,
                    playhead: None,
                }))
            }
            Call::SequenceList => Ok(Reply::Sequences(SequenceList {
                revision: self.revision,
                active: 1,
                sequences: vec![summary(1, "Sequence 1")],
            })),
            Call::SequenceUse { id } => Ok(Reply::Sequence(SequenceReply {
                revision: self.revision,
                active: *id,
                sequence: summary(*id, "Sequence 2"),
            })),
            Call::SequenceAdd {
                base_revision,
                name,
                ..
            } => {
                self.check(*base_revision)?;
                self.revision += 1;
                Ok(Reply::Sequence(SequenceReply {
                    revision: self.revision,
                    active: 1,
                    sequence: summary(2, name),
                }))
            }
            Call::SequenceDerive {
                base_revision,
                name,
                ..
            } => {
                self.check(*base_revision)?;
                self.revision += 1;
                Ok(Reply::Sequence(SequenceReply {
                    revision: self.revision,
                    active: 1,
                    sequence: summary(3, name),
                }))
            }
            Call::SequenceFit {
                base_revision, id, ..
            } => {
                self.check(*base_revision)?;
                self.revision += 1;
                Ok(Reply::Sequence(SequenceReply {
                    revision: self.revision,
                    active: 1,
                    sequence: summary(*id, "Sequence 2"),
                }))
            }
            Call::SequenceAudioSource {
                base_revision,
                id,
                source,
            } => {
                self.check(*base_revision)?;
                self.revision += 1;
                let mut sequence = summary(*id, "Sequence 2");
                sequence.audio_source = *source;
                self.events.push(Event::SequenceChanged {
                    active: 1,
                    revision: self.revision,
                });
                Ok(Reply::Sequence(SequenceReply {
                    revision: self.revision,
                    active: 1,
                    sequence,
                }))
            }
            Call::SequenceRegenerate {
                base_revision,
                id,
                force,
                ..
            } => {
                self.check(*base_revision)?;
                self.revision += 1;
                let name = if *force {
                    "Regenerated (forced)"
                } else {
                    "Regenerated"
                };
                Ok(Reply::Sequence(SequenceReply {
                    revision: self.revision,
                    active: 1,
                    sequence: summary(*id, name),
                }))
            }
            Call::SequenceAudio {
                base_revision,
                audio,
            } => {
                self.check(*base_revision)?;
                self.revision += 1;
                let mut sequence = summary(1, "Sequence 1");
                sequence.audio = *audio;
                self.events.push(Event::SequenceChanged {
                    active: 1,
                    revision: self.revision,
                });
                Ok(Reply::Sequence(SequenceReply {
                    revision: self.revision,
                    active: 1,
                    sequence,
                }))
            }
            Call::SequencePreset {
                base_revision,
                id,
                preset,
                ..
            } => {
                self.check(*base_revision)?;
                self.revision += 1;
                let mut sequence = summary(*id, "Sequence 1");
                sequence.preset = preset.unwrap_or_default();
                self.events.push(Event::SequenceChanged {
                    active: 1,
                    revision: self.revision,
                });
                Ok(Reply::Sequence(SequenceReply {
                    revision: self.revision,
                    active: 1,
                    sequence,
                }))
            }
            Call::MediaList => Ok(Reply::Media(MediaList {
                revision: self.revision,
                assets: vec![media(1, "/media/red.mp4")],
            })),
            Call::MediaAdd {
                base_revision,
                paths,
            } => {
                self.check(*base_revision)?;
                self.revision += 1;
                Ok(Reply::Media(MediaList {
                    revision: self.revision,
                    assets: paths
                        .iter()
                        .enumerate()
                        .map(|(i, path)| media(i as u32 + 2, &path.display().to_string()))
                        .collect(),
                }))
            }
            Call::HistoryList { sequence } => Ok(Reply::History(HistoryList {
                sequence: sequence.unwrap_or(1),
                depth: 1,
                entries: vec![nle_core::HistoryEntry {
                    position: 1,
                    state: nle_core::HistoryEntryState::Done,
                    desc: "split".to_string(),
                    provenance: nle_core::Provenance {
                        actor: nle_core::Actor::Human,
                        at: 1_700_000_000_000,
                    },
                    playhead: 30,
                }],
            })),
            Call::PlayheadSet { at } => Ok(Reply::Playhead(PlayheadReply {
                revision: self.revision,
                depth: 0,
                at: *at,
            })),
            Call::AnnotationList { sequence } => Ok(Reply::Annotations(AnnotationList {
                sequence: sequence.unwrap_or(1),
                annotations: Vec::new(),
            })),
            Call::AnnotationCheck {
                report,
                sequence,
                id,
            } => Ok(Reply::Checks(CheckReport {
                report: ReportRef {
                    output: report.display().to_string(),
                    sequence: sequence.unwrap_or(1),
                    revision: self.revision,
                    frame_count: 60,
                },
                checks: id
                    .iter()
                    .map(|id| CheckOutcome {
                        id: *id,
                        check: "cam".to_string(),
                        status: AnnotationStatus::Open,
                        result: CheckResult::Pass,
                        span: None,
                        frames: Some((0, 60)),
                        detail: None,
                    })
                    .collect(),
                summary: CheckSummary {
                    pass: id.len(),
                    ..CheckSummary::default()
                },
            })),
            Call::AnalysisAdd { asset, words } => Ok(Reply::Analysis(AnalysisHash {
                hash: format!("t1-{:016x}", u64::from(*asset) + words.len() as u64),
            })),
            Call::AnalysisDetect { asset, .. } | Call::AnalysisAudio { asset, .. } => {
                Ok(Reply::Analysis(AnalysisHash {
                    hash: format!("a1-{:016x}", u64::from(*asset)),
                }))
            }
            Call::AnalysisRun { asset, .. } => Ok(Reply::Analysis(AnalysisHash {
                hash: format!("a1-{:016x}", u64::from(*asset) + 1),
            })),
            Call::AnalysisList { kind } => {
                let items = match kind {
                    Some(AnalysisKind::Transcript) => vec![transcript_summary()],
                    Some(AnalysisKind::Product) => vec![product_summary()],
                    None => vec![transcript_summary(), product_summary()],
                };
                Ok(Reply::AnalysisList(AnalysisListReply { items }))
            }
            Call::AnalysisGet { hash } => Ok(Reply::AnalysisRecord(AnalysisRecord::Transcript {
                hash: hash.clone(),
                transcript: Transcript::new(1, Vec::new()),
            })),
            Call::Transcribe { .. } => Ok(Reply::Transcribe(TranscribeReply {
                transcript: "t1-0000000000000000".to_string(),
                turns: None,
            })),
            Call::JobSubmit {
                base_revision,
                output,
                sequence,
                export: _,
            } => {
                self.check(*base_revision)?;
                Ok(Reply::Job(record(1, JobState::Queued, output, *sequence)))
            }
            Call::JobList => Ok(Reply::Jobs(JobList::new(
                self.revision,
                vec![record(
                    1,
                    JobState::Running,
                    &PathBuf::from("/media/job.mp4"),
                    1,
                )],
            ))),
            Call::JobGet { id } => Ok(Reply::Job(record(
                *id,
                JobState::Queued,
                &PathBuf::from("/media/job.mp4"),
                1,
            ))),
            Call::JobCancel { id } => {
                self.events.push(Event::JobChanged {
                    id: *id,
                    state: JobState::Cancelled,
                    report: None,
                });
                Ok(Reply::Job(record(
                    *id,
                    JobState::Cancelled,
                    &PathBuf::from("/media/job.mp4"),
                    1,
                )))
            }
            Call::JobRemove { id } => Ok(Reply::Job(record(
                *id,
                JobState::Done,
                &PathBuf::from("/media/job.mp4"),
                1,
            ))),
            Call::JobPrune { keep, .. } => Ok(Reply::Pruned(JobPruneReply {
                removed: vec![*keep, *keep + 1],
                failed: Vec::new(),
            })),
            Call::IntentList { sequence } => {
                let intents = [sample_intent(1)]
                    .into_iter()
                    .filter(|intent| sequence.is_none_or(|id| id == intent.sequence))
                    .map(|intent| IntentSummary::from(&intent))
                    .collect();
                Ok(Reply::Intents(IntentListReply { intents }))
            }
            Call::IntentGet { id } => Ok(Reply::Intent(sample_intent(*id))),
            Call::IntentPropose { base_revision, .. } => {
                let mut intent = sample_intent(2);
                intent.base_revision = *base_revision;
                Ok(Reply::Intent(intent))
            }
            Call::IntentPreview { id } => Ok(Reply::Preview(Preview {
                outcome: Outcome {
                    revision: self.revision,
                    depth: 0,
                    desc: format!("preview intent #{id}"),
                    changed: true,
                    playhead: None,
                },
                diff: ProjectDiff::default(),
                warnings: Vec::new(),
            })),
            Call::IntentApprove { id, by } => {
                let mut intent = sample_intent(*id);
                if matches!(by, Actor::Agent(_)) {
                    return Err(RpcError::invalid_params("actor Agent(..) may not approve"));
                }
                intent
                    .approve(by)
                    .map_err(|e| RpcError::invalid_params(e.to_string()))?;
                Ok(Reply::Intent(intent))
            }
            Call::IntentSkip { id, by, policy, .. } => {
                let mut intent = sample_intent(*id);
                intent
                    .skip(
                        by,
                        &nle_core::ApprovalPolicy::default(),
                        policy.as_deref(),
                        "",
                    )
                    .map_err(|e| RpcError::invalid_params(e.to_string()))?;
                Ok(Reply::Intent(intent))
            }
            Call::IntentReject { id, by, .. } => {
                let mut intent = sample_intent(*id);
                intent
                    .reject(by, "")
                    .map_err(|e| RpcError::invalid_params(e.to_string()))?;
                Ok(Reply::Intent(intent))
            }
            Call::IntentApply { id, base_revision } => {
                self.check(*base_revision)?;
                self.revision += 1;
                let mut intent = sample_intent(*id);
                intent.approve(&Actor::Human).expect("approved");
                intent.mark_applied().expect("applied");
                self.events.push(Event::ProjectChanged {
                    revision: self.revision,
                });
                Ok(Reply::IntentApply(IntentApplied {
                    intent,
                    sequences: Vec::new(),
                    outcome: Outcome {
                        revision: self.revision,
                        depth: 1,
                        desc: "apply intent".to_string(),
                        changed: true,
                        playhead: Some(Seconds::new(1, 2)),
                    },
                }))
            }
        }
    }

    fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }
}

/// Send `call` to a server, then feed its output to a client. Returns the
/// client's reply plus the raw server output (response + any events), so a
/// test can assert ordering or replay the events.
pub fn exchange(handler: &mut impl Handler, call: Call) -> (Result<Reply, ClientError>, Vec<u8>) {
    let request = Request::new(
        Id::from(1u64),
        call.method(),
        call.params().expect("encode params"),
    );
    let line = serde_json::to_string(&request).expect("encode request");
    let mut server = Server::new(Cursor::new(format!("{line}\n")), Vec::new(), handler);
    server.serve().expect("serve");
    let (_, output, _) = server.into_inner();
    let mut client = Client::new(Cursor::new(output.clone()), Vec::new());
    (client.call(call), output)
}

pub fn responses(input: &str, handler: &mut impl Handler) -> Vec<Response> {
    let mut server = Server::new(Cursor::new(input.to_string()), Vec::new(), handler);
    server.serve().expect("serve");
    let (_, output, _) = server.into_inner();
    String::from_utf8(output)
        .expect("utf-8")
        .lines()
        .map(|line| serde_json::from_str(line).expect("a response envelope"))
        .collect()
}

pub fn media(id: u32, path: &str) -> MediaAsset {
    MediaAsset {
        id,
        path: PathBuf::from(path),
        duration: Some(Seconds::from_integer(6)),
        width: Some(320),
        height: Some(240),
        fps: Some(Seconds::from_integer(30)),
        audio: true,
        used_by: vec![MediaUsage {
            sequence: 1,
            segment: 1,
        }],
    }
}

pub fn record(id: u64, state: JobState, output: &Path, sequence: u32) -> JobRecord {
    JobRecord {
        version: nle_core::jobs::JOB_VERSION,
        id,
        state,
        revision: 7,
        sequence,
        output: output.to_path_buf(),
        export: JobExport::default(),
        created_at: 1,
        started_at: None,
        finished_at: None,
        progress: JobProgress {
            done: 10,
            total: 100,
        },
        report: None,
        error: None,
        snapshot: PathBuf::from("project.json"),
    }
}

pub fn sample_intent(id: u64) -> Intent {
    let mut intent = Intent::proposed(
        "clip".to_string(),
        "0.1".to_string(),
        Actor::Agent("clip/0.1".to_string()),
        1,
        "Cut the opener".to_string(),
        7,
        true,
    );
    intent.id = id;
    intent.brief = "keep the best take".to_string();
    intent.scope = IntentScope::default();
    intent.expectations = vec![IntentExpectation {
        anchor: nle_core::Anchor::Source {
            source: nle_core::SourceRef::Asset { id: 1 },
            time: Seconds::from_integer(0),
        },
        expect: nle_core::Expectation::Cam {
            asset: Some(1),
            group: None,
            tolerance_frames: 0,
        },
    }];
    intent
}

pub fn summary(id: u32, name: &str) -> SequenceSummary {
    SequenceSummary {
        id,
        name: name.to_string(),
        origin: SequenceOriginSummary::Root,
        manual_edits: 0,
        fps: Some(Seconds::from_integer(30)),
        video: None,
        audio: AudioSettings::default(),
        preset: ExportPreset::Balanced,
        fit: nle_core::Fit::Stretch,
        audio_source: nle_core::AudioSource::Mix,
        playhead: Seconds::new(3, 2),
        clips: 2,
    }
}

fn transcript_summary() -> AnalysisSummary {
    AnalysisSummary::Transcript {
        hash: "t1-0000000000000000".to_string(),
        asset: 1,
        words: 2,
    }
}

fn product_summary() -> AnalysisSummary {
    AnalysisSummary::Product {
        hash: "a1-0000000000000000".to_string(),
        analyzer: AnalyzerInfo {
            name: "mean-luma".to_string(),
            version: 1,
        },
        version: 1,
        sample_version: 2,
        result: ProductKind::MeanLuma,
        schema: None,
        frames: Some(2),
        windows: None,
    }
}

pub fn all_calls() -> Vec<Call> {
    let action = Action::Undo;
    vec![
        Call::ProjectShow,
        Call::Hello,
        Call::TimelineEdl { track: None },
        Call::ActionPreview {
            base_revision: 0,
            actions: vec![action.clone()],
            from: None,
        },
        Call::ActionApply {
            base_revision: 0,
            actions: vec![action],
            from: None,
        },
        Call::Undo { base_revision: 0 },
        Call::Redo { base_revision: 0 },
        Call::HistoryList { sequence: Some(1) },
        Call::SequenceList,
        Call::SequenceUse { id: 2 },
        Call::SequenceAdd {
            base_revision: 0,
            name: "Vertical".into(),
            fps: Some(Seconds::from_integer(30)),
            video: None,
            canvas: None,
            fit: None,
            preset: Some(ExportPreset::Max),
        },
        Call::SequenceDerive {
            base_revision: 0,
            from: 1,
            name: "Vertical copy".into(),
            fps: Some(Seconds::from_integer(30)),
            video: None,
            canvas: None,
            fit: None,
            preset: Some(ExportPreset::Preview),
        },
        Call::SequenceRegenerate {
            base_revision: 0,
            id: 3,
            force: true,
            preset: Some(ExportPreset::Preview),
            inherit: false,
        },
        Call::SequenceAudio {
            base_revision: 0,
            audio: AudioSettings {
                normalize: true,
                fade_in: Seconds::new(1, 2),
                fade_out: Seconds::from_integer(1),
            },
        },
        Call::SequencePreset {
            base_revision: 0,
            id: 2,
            preset: Some(ExportPreset::Max),
            inherit: false,
        },
        Call::SequenceFit {
            base_revision: 0,
            id: 2,
            fit: nle_core::Fit::Contain,
        },
        Call::SequenceAudioSource {
            base_revision: 0,
            id: 2,
            source: nle_core::AudioSource::Tracks,
        },
        Call::MediaList,
        Call::MediaAdd {
            base_revision: 0,
            paths: vec![PathBuf::from("/media/red.mp4")],
        },
        Call::PlayheadSet {
            at: Seconds::new(3, 2),
        },
        Call::AnnotationList { sequence: Some(1) },
        Call::AnnotationCheck {
            report: PathBuf::from("/media/out.mp4"),
            sequence: Some(1),
            id: vec![2],
        },
        Call::AnalysisAdd {
            asset: 1,
            words: vec![Word {
                text: "take".to_string(),
                start: Seconds::from_integer(0),
                end: Seconds::from_integer(1),
            }],
        },
        Call::AnalysisDetect {
            asset: 1,
            start: Some(Seconds::new(1, 2)),
            duration: Some(Seconds::from_integer(1)),
            fps: Some(Seconds::from_integer(5)),
            width: Some(8),
            height: Some(6),
            labels: vec!["red".to_string()],
            min_confidence: Some(0.5),
            analyzer: Some("bundled".to_string()),
        },
        Call::AnalysisAudio {
            asset: 1,
            start: None,
            duration: Some(Seconds::from_integer(1)),
            window: Some(Seconds::new(1, 4)),
            sample_rate: Some(8000),
            channels: Some(1),
            analyzer: None,
        },
        Call::AnalysisRun {
            asset: 1,
            input: "frames".to_string(),
            start: None,
            duration: Some(Seconds::from_integer(1)),
            fps: Some(Seconds::from_integer(5)),
            width: Some(8),
            height: Some(6),
            sample_rate: None,
            channels: None,
            window: None,
            task: "clip.frame_stats".to_string(),
            params: Some(serde_json::json!({"min": 1})),
            analyzer: Some("expert".to_string()),
        },
        Call::AnalysisList {
            kind: Some(AnalysisKind::Product),
        },
        Call::AnalysisGet {
            hash: "t1-0000000000000000".to_string(),
        },
        Call::Transcribe {
            asset: 1,
            audio: None,
            audio_group: Some(2),
            ranges: Vec::new(),
            model: Some("mlx-community/whisper-large-v3-turbo".to_string()),
            glossary: Some("DMC".to_string()),
            language: Some("en".to_string()),
            diarize: true,
            diarization_out: None,
            force: false,
        },
        Call::JobSubmit {
            base_revision: 0,
            output: PathBuf::from("/media/out.mp4"),
            sequence: 1,
            export: JobExport {
                preset: ExportPreset::Max,
                crf: Some(20),
                encoder_preset: None,
            },
        },
        Call::JobList,
        Call::JobGet { id: 3 },
        Call::JobCancel { id: 4 },
        Call::JobRemove { id: 5 },
        Call::JobPrune {
            keep: 2,
            older_than_days: Some(7),
        },
        Call::IntentList { sequence: Some(1) },
        Call::IntentGet { id: 2 },
        Call::IntentPropose {
            expert: "clip".into(),
            expert_version: "0.1".into(),
            sequence: 1,
            title: "Cut the opener".into(),
            brief: "keep the best take".into(),
            scope: IntentScope::default(),
            sequence_plan: Some(IntentSequence::Create {
                name: "Vertical".into(),
                fps: Some(Seconds::from_integer(30)),
                video: None,
                canvas: None,
                fit: None,
                preset: None,
                audio_source: None,
            }),
            payload: serde_json::json!({"candidate": 2}),
            actions: vec![Action::Undo],
            expectations: Vec::new(),
            alternate: None,
            artifacts: vec![ArtifactRef {
                name: "report".into(),
                path: "reports/one.json".into(),
                bytes: 12,
                hash: "0000000000000000".into(),
            }],
            base_revision: 7,
        },
        Call::IntentPreview { id: 2 },
        Call::IntentApprove {
            id: 2,
            by: Actor::Human,
        },
        Call::IntentSkip {
            id: 3,
            by: Actor::Human,
            policy: None,
            reason: "reviewed".into(),
        },
        Call::IntentReject {
            id: 4,
            by: Actor::Human,
            reason: "not this take".into(),
        },
        Call::IntentApply {
            id: 5,
            base_revision: 7,
        },
    ]
}
