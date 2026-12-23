//! Typed bounded perception and expectation-catalog calls on [`Client`].

use std::io::{BufRead, Write};

use nle_core::Seconds;
use nle_core::expect::{CatalogCheck, CatalogVerdict};
use nle_core::perceive::{AudioLevelSlice, TranscriptSlice};

use crate::call::{Call, Reply};
use crate::error::ClientError;
use crate::perception::{ExpectationCatalogReply, LookSheetReply};
use crate::transport::Client;

impl<R: BufRead, W: Write> Client<R, W> {
    /// Render a bounded contact sheet at exact times and/or cut points.
    #[allow(clippy::too_many_arguments)]
    pub fn look_sheet(
        &mut self,
        sequence: Option<u32>,
        times: Vec<Seconds>,
        cuts: bool,
        columns: Option<u32>,
        width: Option<u32>,
        height: Option<u32>,
    ) -> Result<LookSheetReply, ClientError> {
        match self.call(Call::LookSheet {
            sequence,
            times,
            cuts,
            columns,
            width,
            height,
        })? {
            Reply::LookSheet(reply) => Ok(reply),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Read a bounded transcript/silence slice for one asset window.
    #[allow(clippy::too_many_arguments)]
    pub fn listen_transcript(
        &mut self,
        asset: u32,
        transcript: Option<String>,
        start: Option<Seconds>,
        duration: Option<Seconds>,
        silence_min: Option<Seconds>,
        max_words: Option<u32>,
    ) -> Result<TranscriptSlice, ClientError> {
        match self.call(Call::ListenTranscript {
            asset,
            transcript,
            start,
            duration,
            silence_min,
            max_words,
        })? {
            Reply::Transcript(slice) => Ok(slice),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Read a bounded loudness/silence slice from one stored audio product.
    pub fn listen_levels(
        &mut self,
        product: impl Into<String>,
        start: Option<Seconds>,
        duration: Option<Seconds>,
        max_windows: Option<u32>,
    ) -> Result<AudioLevelSlice, ClientError> {
        match self.call(Call::ListenLevels {
            product: product.into(),
            start,
            duration,
            max_windows,
        })? {
            Reply::Levels(slice) => Ok(slice),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// List the named expectation catalog.
    pub fn expectation_catalog(&mut self) -> Result<ExpectationCatalogReply, ClientError> {
        match self.call(Call::ExpectationCatalog)? {
            Reply::Catalog(reply) => Ok(reply),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Evaluate one standalone catalog expectation.
    pub fn expectation_check(
        &mut self,
        check: CatalogCheck,
        sequence: Option<u32>,
    ) -> Result<CatalogVerdict, ClientError> {
        match self.call(Call::ExpectationCheck { check, sequence })? {
            Reply::ExpectationCheck(verdict) => Ok(verdict),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }
}
