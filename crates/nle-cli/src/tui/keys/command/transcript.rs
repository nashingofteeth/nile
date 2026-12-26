//! `:transcript [HASH]` — open the text-based transcript selection panel.
//!
//! With no hash the active-track clip under the playhead names the asset; its
//! stored transcript is used when unique (the same rule as `listen.transcript`).
//! The edit itself happens in the panel through the shared core planner and
//! catalog range actions, never a parallel write path.

use nle_core::action;

use crate::mpv::Mpv;
use nle_store::TranscriptStore;

use super::super::super::actions::clip_under;
use super::super::super::keys::pool::leave_pool_command;
use super::super::super::{App, Mode, TranscriptState};

pub(super) fn transcript_command(
    app: &mut App,
    player: &dyn Mpv,
    f: &mut action::Flags,
) -> Option<String> {
    const USAGE: &str = "usage: :transcript [HASH]";
    let requested = f.positional();
    if let Err(e) = f.finish(USAGE) {
        return Some(e.to_string());
    }
    let (hash, transcript) = match load_transcript(app, requested.as_deref()) {
        Ok(loaded) => loaded,
        Err(message) => return Some(message),
    };
    let words = transcript.words.len();
    leave_pool_command(app, player);
    let track = app.active();
    app.mode = Mode::Transcript(TranscriptState {
        hash: hash.clone(),
        transcript,
        cursor: 0,
        anchor: None,
        track,
    });
    Some(format!("transcript {hash} · {words} word(s)"))
}

fn load_transcript(
    app: &App,
    requested: Option<&str>,
) -> Result<(String, nle_core::Transcript), String> {
    let store = TranscriptStore::at(app.project.path());
    match requested {
        Some(hash) => store
            .get(hash)
            .map(|transcript| (hash.to_string(), transcript))
            .map_err(|error| error.to_string()),
        None => {
            let clip = clip_under(&app.project, app.playhead, app.active()).ok_or_else(|| {
                "move the playhead onto a clip whose asset has a transcript".to_string()
            })?;
            let matches: Vec<_> = store
                .list()
                .map_err(|error| error.to_string())?
                .into_iter()
                .filter(|summary| summary.asset == clip.asset)
                .collect();
            match matches.as_slice() {
                [] => Err(format!(
                    "asset #{} has no stored transcript; run `nile transcribe` or `nile analysis import`",
                    clip.asset
                )),
                [one] => store
                    .get(&one.hash)
                    .map(|transcript| (one.hash.clone(), transcript))
                    .map_err(|error| error.to_string()),
                many => Err(format!(
                    "asset #{} has {} transcripts; pass :transcript HASH ({})",
                    clip.asset,
                    many.len(),
                    many.iter()
                        .map(|summary| summary.hash.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )),
            }
        }
    }
}
