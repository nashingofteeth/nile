//! Typed `intent.*` calls on [`Client`].
//!
//! Like the analysis helpers, these are ordinary inherent methods on the
//! same blocking client. Propose takes the proposal fields one-for-one with
//! the wire call; the lifecycle helpers take only the id and the trust claim.

use std::io::{BufRead, Write};

use nle_core::{
    Action, Actor, ArtifactRef, Intent, IntentExpectation, IntentScope, IntentSequence,
};

use crate::call::{Call, Reply};
use crate::error::ClientError;
use crate::intent_summary::IntentListReply;
use crate::replies::IntentApplied;
use crate::replies::Preview;
use crate::transport::Client;

impl<R: BufRead, W: Write> Client<R, W> {
    /// List stored intents, optionally filtered to one target sequence.
    pub fn intents(&mut self, sequence: Option<u32>) -> Result<IntentListReply, ClientError> {
        match self.call(Call::IntentList { sequence })? {
            Reply::Intents(list) => Ok(list),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Read one intent by id.
    pub fn intent(&mut self, id: u64) -> Result<Intent, ClientError> {
        match self.call(Call::IntentGet { id })? {
            Reply::Intent(intent) => Ok(intent),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Store an expert proposal (`intent.propose`). Not a project write.
    #[allow(clippy::too_many_arguments)]
    pub fn propose_intent(
        &mut self,
        expert: impl Into<String>,
        expert_version: impl Into<String>,
        sequence: u32,
        title: impl Into<String>,
        brief: impl Into<String>,
        scope: IntentScope,
        sequence_plan: Option<IntentSequence>,
        payload: serde_json::Value,
        actions: Vec<Action>,
        expectations: Vec<IntentExpectation>,
        alternate: Option<nle_core::IntentWork>,
        artifacts: Vec<ArtifactRef>,
        base_revision: u64,
    ) -> Result<Intent, ClientError> {
        match self.call(Call::IntentPropose {
            expert: expert.into(),
            expert_version: expert_version.into(),
            sequence,
            title: title.into(),
            brief: brief.into(),
            scope,
            sequence_plan,
            payload,
            actions,
            expectations,
            alternate: alternate.map(Box::new),
            artifacts,
            base_revision,
        })? {
            Reply::Intent(intent) => Ok(intent),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Simulate an intent against the live project (`intent.preview`).
    pub fn preview_intent(&mut self, id: u64) -> Result<Preview, ClientError> {
        match self.call(Call::IntentPreview { id })? {
            Reply::Preview(preview) => Ok(preview),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Approve an intent (`intent.approve`). The server refuses an `Agent`.
    pub fn approve_intent(&mut self, id: u64, by: Actor) -> Result<Intent, ClientError> {
        match self.call(Call::IntentApprove { id, by })? {
            Reply::Intent(intent) => Ok(intent),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Skip approval (`intent.skip`); the server checks the actor/policy.
    pub fn skip_intent(
        &mut self,
        id: u64,
        by: Actor,
        policy: Option<String>,
        reason: impl Into<String>,
    ) -> Result<Intent, ClientError> {
        match self.call(Call::IntentSkip {
            id,
            by,
            policy,
            reason: reason.into(),
        })? {
            Reply::Intent(intent) => Ok(intent),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Reject an intent (`intent.reject`). The server refuses an `Agent`.
    pub fn reject_intent(
        &mut self,
        id: u64,
        by: Actor,
        reason: impl Into<String>,
    ) -> Result<Intent, ClientError> {
        match self.call(Call::IntentReject {
            id,
            by,
            reason: reason.into(),
        })? {
            Reply::Intent(intent) => Ok(intent),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Attach or clear a human reviewer note (`intent.annotate`).
    pub fn annotate_intent(
        &mut self,
        id: u64,
        by: Actor,
        note: impl Into<String>,
    ) -> Result<Intent, ClientError> {
        match self.call(Call::IntentAnnotate {
            id,
            by,
            note: note.into(),
        })? {
            Reply::Intent(intent) => Ok(intent),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Apply a proposed, approved or skipped intent (`intent.apply`) under CAS.
    pub fn apply_intent(
        &mut self,
        id: u64,
        base_revision: u64,
    ) -> Result<IntentApplied, ClientError> {
        match self.call(Call::IntentApply { id, base_revision })? {
            Reply::IntentApply(applied) => Ok(*applied),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }
}
