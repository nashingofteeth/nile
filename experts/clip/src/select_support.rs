//! Miner/reviewer construction for `clipgen select`.

use std::time::Duration;

use clip_expert::{
    FixtureMiner, FixtureReviewer, Miner, OpencodeMiner, OpencodeReviewer, Reviewer,
};

use crate::cli_args::SelectCommand;

pub(crate) fn build_miner(
    command: &SelectCommand,
) -> Result<Box<dyn Miner>, Box<dyn std::error::Error>> {
    match command.miner.as_str() {
        "opencode" => Ok(Box::new(OpencodeMiner::new(
            command.model.clone(),
            Duration::from_secs(command.miner_timeout),
        ))),
        "fixture" => {
            let path = command.miner_fixture.as_ref().ok_or_else(|| {
                clip_expert::Error::Invalid("--miner fixture needs --miner-fixture FILE".into())
            })?;
            Ok(Box::new(FixtureMiner::load(path)?))
        }
        other => Err(clip_expert::Error::Invalid(format!(
            "--miner must be opencode or fixture (got {other:?})"
        ))
        .into()),
    }
}

pub(crate) enum ReviewerChoice {
    Opencode(OpencodeReviewer),
    Fixture(FixtureReviewer),
}

impl Reviewer for ReviewerChoice {
    fn review(
        &mut self,
        request: &clip_expert::ReviewRequest,
    ) -> Result<clip_expert::ReviewReply, clip_expert::Error> {
        match self {
            Self::Opencode(reviewer) => reviewer.review(request),
            Self::Fixture(reviewer) => reviewer.review(request),
        }
    }
}

pub(crate) fn build_reviewer(
    command: &SelectCommand,
) -> Result<Option<ReviewerChoice>, Box<dyn std::error::Error>> {
    match command.reviewer.as_str() {
        "off" => Ok(None),
        "auto" if command.miner == "fixture" => Ok(None),
        "auto" | "opencode" => Ok(Some(ReviewerChoice::Opencode(OpencodeReviewer::new(
            command
                .reviewer_model
                .clone()
                .or_else(|| command.model.clone()),
            Duration::from_secs(command.reviewer_timeout),
        )))),
        "fixture" => {
            let path = command.reviewer_fixture.as_ref().ok_or_else(|| {
                clip_expert::Error::Invalid(
                    "--reviewer fixture needs --reviewer-fixture FILE".into(),
                )
            })?;
            Ok(Some(ReviewerChoice::Fixture(FixtureReviewer::load(path)?)))
        }
        other => Err(clip_expert::Error::Invalid(format!(
            "--reviewer must be opencode, fixture or off (got {other:?})"
        ))
        .into()),
    }
}

pub(crate) fn reviewer_label(command: &SelectCommand) -> String {
    match command.reviewer.as_str() {
        "off" => "off".into(),
        "auto" if command.miner == "fixture" => "off".into(),
        "fixture" => format!(
            "fixture:{}",
            command
                .reviewer_fixture
                .as_deref()
                .map(|path| path.display().to_string())
                .unwrap_or_default()
        ),
        _ => format!(
            "opencode:{}",
            command
                .reviewer_model
                .as_deref()
                .or(command.model.as_deref())
                .unwrap_or("configured")
        ),
    }
}

pub(crate) fn miner_label(command: &SelectCommand) -> String {
    match command.miner.as_str() {
        "fixture" => format!(
            "fixture:{}",
            command
                .miner_fixture
                .as_deref()
                .map(|path| path.display().to_string())
                .unwrap_or_default()
        ),
        _ => format!(
            "opencode:{}",
            command.model.as_deref().unwrap_or("configured")
        ),
    }
}
