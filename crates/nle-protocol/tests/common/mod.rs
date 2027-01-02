//! Shared fixtures for the `wire_*` integration targets: a fake handler that
//! answers every `Call`, plus the encode/serve/decode helpers. Each target is
//! its own binary, so this module is compiled once per topic; `dead_code` is
//! allowed because a topic only touches the pieces it needs.

#![allow(dead_code, unused_imports)]

use std::io::Cursor;
use std::path::{Path, PathBuf};

use nle_core::analysis::{AnalyzerInfo, ProductKind, Transcript, Word};
use nle_core::expect::{
    CATALOG_VERSION, CatalogCheck, CatalogVerdict, CheckOutcome, CheckReport, CheckSummary,
    ReportRef, catalog,
};
use nle_core::jobs::{BatchId, ExportPreset, JobExport, JobProgress, JobRecord, JobState};
use nle_core::perceive::{AudioLevelSlice, LevelSummary, SheetCell, TranscriptSlice};
use nle_core::{
    Action, Actor, AnnotationStatus, ArtifactRef, AudioSettings, CheckResult, Intent,
    IntentExpectation, IntentScope, IntentSequence, Project, ProjectDiff, Seconds,
};
use nle_protocol::{
    AnalysisHash, AnalysisKind, AnalysisListReply, AnalysisRecord, AnalysisSummary, AnnotationList,
    Call, Client, ClientError, Event, ExpectationCatalogReply, Handler, HistoryList, Id,
    IntentApplied, IntentListReply, IntentSummary, JobList, JobPruneReply, LookSheetReply,
    MediaAsset, MediaList, MediaUsage, Outcome, PlayheadReply, Preview, Reply, Request, Response,
    RpcError, SequenceList, SequenceOriginSummary, SequenceReply, SequenceSummary, Server,
    TranscribeReply,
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
                        diff: Some(ProjectDiff::default()),
                        ..outcome(
                            self.revision,
                            0,
                            format!("preview {}", actions.first().map_or(0, Action::slot)),
                            None,
                        )
                    },
                    evidence: None,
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
                Ok(Reply::Outcome(outcome(
                    self.revision,
                    0,
                    format!("applied {}", actions.first().map_or(0, Action::slot)),
                    Some(playhead),
                )))
            }
            Call::Undo { base_revision } => {
                self.check(*base_revision)?;
                self.revision = self.revision.saturating_sub(1);
                Ok(Reply::Outcome(outcome(self.revision, 0, "undo", None)))
            }
            Call::Redo { base_revision } => {
                self.check(*base_revision)?;
                self.revision += 1;
                Ok(Reply::Outcome(outcome(self.revision, 0, "redo", None)))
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
                batch,
            } => {
                self.check(*base_revision)?;
                let mut job = record(1, JobState::Queued, output, *sequence);
                job.batch = batch.clone();
                Ok(Reply::Job(job))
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
                    diff: Some(ProjectDiff::default()),
                    ..outcome(self.revision, 0, format!("preview intent #{id}"), None)
                },
                evidence: None,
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
            Call::IntentAnnotate { id, by, note } => {
                let mut intent = sample_intent(*id);
                intent
                    .annotate(by, note)
                    .map_err(|e| RpcError::invalid_params(e.to_string()))?;
                Ok(Reply::Intent(intent))
            }
            Call::LookSheet {
                sequence,
                columns,
                width,
                height,
                ..
            } => {
                let columns = columns.unwrap_or(1);
                let cell_width = width.unwrap_or(160);
                let cell_height = height.unwrap_or(90);
                let bytes = u64::from(columns) * u64::from(cell_width) * u64::from(cell_height) * 3;
                Ok(Reply::LookSheet(LookSheetReply {
                    sequence: sequence.unwrap_or(1),
                    image: "/tmp/fake-sheet.ppm".into(),
                    format: "ppm".into(),
                    width: columns * cell_width,
                    height: cell_height,
                    cell_width,
                    cell_height,
                    columns,
                    cells: vec![SheetCell {
                        time: Seconds::from_integer(0),
                        frame: 0,
                        label: "0s".into(),
                    }],
                    bytes,
                }))
            }
            Call::ListenTranscript {
                asset, transcript, ..
            } => Ok(Reply::Transcript(TranscriptSlice {
                asset: *asset,
                transcript: transcript
                    .clone()
                    .unwrap_or_else(|| "t1-0000000000000000".into()),
                start: Seconds::from_integer(0),
                end: Seconds::from_integer(1),
                words: vec![Word {
                    text: "hello".into(),
                    start: Seconds::from_integer(0),
                    end: Seconds::new(1, 2),
                }],
                silences: Vec::new(),
                total_words: 1,
                truncated: false,
            })),
            Call::ListenLevels { product, .. } => Ok(Reply::Levels(AudioLevelSlice {
                product: product.clone(),
                start: Seconds::from_integer(0),
                end: Seconds::from_integer(1),
                sample_rate: 48_000,
                channels: 1,
                window_samples: 4_800,
                windows: Vec::new(),
                summary: LevelSummary::default(),
                total_windows: 0,
                truncated: false,
            })),
            Call::ExpectationCatalog => Ok(Reply::Catalog(ExpectationCatalogReply {
                version: CATALOG_VERSION,
                entries: catalog(),
            })),
            Call::ExpectationCheck { check, .. } => Ok(Reply::ExpectationCheck(CatalogVerdict {
                name: check.name().into(),
                result: CheckResult::Pass,
                detail: Some("ok".into()),
            })),
            Call::IntentApply { id, base_revision } => {
                self.check(*base_revision)?;
                self.revision += 1;
                let mut intent = sample_intent(*id);
                intent.approve(&Actor::Human).expect("approved");
                intent.mark_applied().expect("applied");
                self.events.push(Event::ProjectChanged {
                    revision: self.revision,
                });
                Ok(Reply::IntentApply(Box::new(IntentApplied {
                    intent,
                    sequences: Vec::new(),
                    outcome: outcome(self.revision, 1, "apply intent", Some(Seconds::new(1, 2))),
                })))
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
        batch: None,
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

/// A reply outcome with the fields the protocol tests care about; the
/// apply-only extras stay at their defaults.
fn outcome(
    revision: u64,
    depth: u64,
    desc: impl Into<String>,
    playhead: Option<Seconds>,
) -> Outcome {
    Outcome {
        revision,
        depth,
        desc: desc.into(),
        changed: true,
        playhead,
        ..Default::default()
    }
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
        nested: 0,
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

mod calls;
pub use calls::all_calls;
