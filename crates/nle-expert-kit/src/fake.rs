//! An in-process `Handler` fake for the kit tests.
//!
//! This is a seam, not a second server: it keeps only the intent store and a
//! revision, and it enforces the same two-token CAS the real handler does and applies
//! proposed intents directly. Tests can still exercise approval through
//! [`FakeNile::approve`] when checking legacy review states.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use nle_core::expect::{CATALOG_VERSION, CatalogVerdict, CheckResult, catalog};
use nle_core::perceive::{AudioLevelSlice, LevelSummary, SheetCell, TranscriptSlice};
use nle_core::{Actor, Intent, IntentError, ProjectDiff, Seconds};
use nle_protocol::{
    Call, Event, ExpectationCatalogReply, Handler, Hello, IntentApplied, IntentListReply,
    IntentSummary, LookSheetReply, Outcome, Preview, Reply, RpcError,
};

/// A fake nile server over a small in-memory intent store.
///
/// Clones share the same state, so a test can keep one handle to advance the
/// revision or approve while another is moved into [`ExpertContext`].
///
/// [`ExpertContext`]: crate::ExpertContext
#[derive(Debug, Clone)]
pub struct FakeNile {
    state: Arc<Mutex<State>>,
}

#[derive(Debug, Clone)]
struct State {
    revision: u64,
    next_id: u64,
    intents: BTreeMap<u64, Intent>,
    events: Vec<Event>,
}

impl FakeNile {
    /// Start at `revision` with no stored intents.
    pub fn new(revision: u64) -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                revision,
                next_id: 1,
                intents: BTreeMap::new(),
                events: Vec::new(),
            })),
        }
    }

    /// The live revision a client CASes against.
    pub fn revision(&self) -> u64 {
        self.lock().revision
    }

    /// Simulate another writer advancing the project.
    pub fn bump(&self) -> u64 {
        let mut state = self.lock();
        state.revision += 1;
        state.revision
    }

    /// Legacy approval helper, for tests only. The expert-facing context deliberately
    /// has no equivalent method.
    pub fn approve(&self, id: u64) -> Result<(), IntentError> {
        let mut state = self.lock();
        let intent = state
            .intents
            .get_mut(&id)
            .ok_or(IntentError::NotFound(id))?;
        intent.approve(&Actor::Human)
    }

    /// Read a stored intent, including its state.
    pub fn stored(&self, id: u64) -> Option<Intent> {
        self.lock().intents.get(&id).cloned()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn find(state: &State, id: u64) -> Result<&Intent, RpcError> {
        state
            .intents
            .get(&id)
            .ok_or_else(|| RpcError::invalid_params(format!("intent #{id} not found")))
    }
}

impl Handler for FakeNile {
    fn handle(&mut self, call: &Call) -> Result<Reply, RpcError> {
        let mut state = self.lock();
        match call {
            Call::Hello => Ok(Reply::Hello(Hello::new(state.revision, 0, 1))),
            Call::IntentPropose {
                expert,
                expert_version,
                sequence,
                title,
                brief,
                scope,
                sequence_plan,
                payload,
                actions,
                expectations,
                alternate,
                artifacts,
                base_revision,
            } => {
                let id = state.next_id;
                state.next_id += 1;
                let mut intent = Intent::proposed(
                    expert.clone(),
                    expert_version.clone(),
                    Actor::Agent(format!("{expert}/{expert_version}")),
                    *sequence,
                    title.clone(),
                    *base_revision,
                );
                intent.id = id;
                intent.brief = brief.clone();
                intent.scope = scope.clone();
                intent.sequence_plan = sequence_plan.clone();
                intent.payload = payload.clone();
                intent.actions = actions.clone();
                intent.expectations = expectations.clone();
                intent.alternate = alternate.as_deref().cloned();
                intent.artifacts = artifacts.clone();
                intent
                    .validate()
                    .map_err(|error| RpcError::invalid_params(error.to_string()))?;
                state.intents.insert(id, intent.clone());
                Ok(Reply::Intent(intent))
            }
            Call::IntentList { sequence } => {
                let intents = state
                    .intents
                    .values()
                    .filter(|intent| sequence.is_none_or(|id| id == intent.sequence))
                    .map(IntentSummary::from)
                    .collect();
                Ok(Reply::Intents(IntentListReply { intents }))
            }
            Call::IntentGet { id } => Ok(Reply::Intent(Self::find(&state, *id)?.clone())),
            Call::IntentPreview { id } => {
                let baseline = Self::find(&state, *id)?.base_revision;
                if baseline != state.revision {
                    return Err(RpcError::revision_conflict_for(
                        *id,
                        baseline,
                        state.revision,
                    ));
                }
                Ok(Reply::Preview(Preview {
                    outcome: Outcome {
                        revision: state.revision,
                        depth: 0,
                        desc: format!("preview intent #{id}"),
                        changed: true,
                        playhead: None,
                        diff: Some(ProjectDiff::default()),
                        ..Default::default()
                    },
                    evidence: None,
                }))
            }
            Call::IntentApply { id, base_revision } => {
                if *base_revision != state.revision {
                    return Err(RpcError::revision_conflict(*base_revision, state.revision));
                }
                let mut intent = Self::find(&state, *id)?.clone();
                if intent.base_revision != state.revision {
                    return Err(RpcError::revision_conflict_for(
                        intent.id,
                        intent.base_revision,
                        state.revision,
                    ));
                }
                intent
                    .mark_applied()
                    .map_err(|error| RpcError::invalid_params(error.to_string()))?;
                state.revision += 1;
                state.intents.insert(*id, intent.clone());
                let revision = state.revision;
                state.events.push(Event::ProjectChanged { revision });
                Ok(Reply::IntentApply(Box::new(IntentApplied {
                    intent,
                    sequences: Vec::new(),
                    outcome: Outcome {
                        revision: state.revision,
                        depth: 1,
                        desc: "apply intent".into(),
                        changed: true,
                        playhead: Some(Seconds::new(1, 2)),
                        ..Default::default()
                    },
                })))
            }
            _ => match perception_reply(call) {
                Some(reply) => Ok(reply),
                None => Err(RpcError::method_not_found(call.method())),
            },
        }
    }

    fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.lock().events)
    }
}

fn perception_reply(call: &Call) -> Option<Reply> {
    Some(match call {
        Call::LookSheet { sequence, .. } => Reply::LookSheet(LookSheetReply {
            sequence: sequence.unwrap_or(1),
            image: "/tmp/fake-kit-sheet.ppm".into(),
            format: "ppm".into(),
            width: 160,
            height: 90,
            cell_width: 160,
            cell_height: 90,
            columns: 1,
            cells: vec![SheetCell {
                time: Seconds::from_integer(0),
                frame: 0,
                label: "0s".into(),
            }],
            bytes: 160 * 90 * 3,
        }),
        Call::ListenTranscript { asset, .. } => Reply::Transcript(TranscriptSlice {
            asset: *asset,
            transcript: "t1-0000000000000000".into(),
            start: Seconds::from_integer(0),
            end: Seconds::from_integer(1),
            words: Vec::new(),
            silences: Vec::new(),
            total_words: 0,
            truncated: false,
        }),
        Call::ListenLevels { product, .. } => Reply::Levels(AudioLevelSlice {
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
        }),
        Call::ExpectationCatalog => Reply::Catalog(ExpectationCatalogReply {
            version: CATALOG_VERSION,
            entries: catalog(),
        }),
        Call::ExpectationCheck { check, .. } => Reply::ExpectationCheck(CatalogVerdict {
            name: check.name().into(),
            result: CheckResult::Pass,
            detail: Some("fake pass".into()),
        }),
        _ => return None,
    })
}
