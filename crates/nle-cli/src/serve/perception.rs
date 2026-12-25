//! Bounded perception reads and the expectation catalog over the wire.
//!
//! `look.sheet` samples the timeline composite and writes a bounded PPM under
//! the project's disposable cache; the work is an owned job so it runs outside
//! the handler lock. `listen.*` and `expectation.*` are bounded reads of the
//! project and its analysis stores: no project revision, save, history or
//! event.

use nle_core::analysis::{is_product_hash, is_transcript_hash};
use nle_core::expect::{CATALOG_VERSION, CatalogCheck, catalog, evaluate_catalog};
use nle_core::perceive::{
    DEFAULT_LEVEL_WINDOWS, DEFAULT_SHEET_CELL_WIDTH, DEFAULT_TRANSCRIPT_WORDS, MAX_LEVEL_WINDOWS,
    MAX_SHEET_BYTES, MAX_SHEET_CELL_HEIGHT, MAX_SHEET_CELL_WIDTH, MAX_SHEET_COLUMNS,
    MAX_SLICE_SECONDS, MAX_TRANSCRIPT_WORDS, sheet_cells, slice_levels, slice_transcript,
};
use nle_core::time::{Seconds, checked_add, checked_sub};
use nle_core::{Project, VideoSettings};
use nle_protocol::{Call, ExpectationCatalogReply, LookSheetReply, Reply, RpcError};
use nle_store::AnalysisStores;
use nle_store::{ProductStore, TranscriptStore};
use std::path::PathBuf;

use crate::serve::analysis::{
    MAX_ANALYSIS_RECORD_BYTES, product_read_error, transcript_read_error,
};

use super::ServeHandler;

/// An owned contact-sheet render, resolved under the handler lock and run
/// without it.
pub(super) struct LookSheetJob {
    project: Project,
    sequence: u32,
    cells: Vec<nle_core::perceive::SheetCell>,
    columns: u32,
    cell_width: u32,
    cell_height: u32,
    image_path: PathBuf,
}

impl LookSheetJob {
    pub(super) fn run(self) -> Result<Reply, RpcError> {
        let total_width = self.columns * self.cell_width;
        let rows = (self.cells.len() as u32).div_ceil(self.columns);
        let total_height = rows * self.cell_height;
        let (temp_dir, temp_image) = crate::cmd::image_temp(&self.image_path)
            .map_err(|e| RpcError::internal(e.to_string()))?;
        let mut cell_pixels = Vec::with_capacity(self.cells.len());
        let labels: Vec<String> = self.cells.iter().map(|cell| cell.label.clone()).collect();
        for (index, cell) in self.cells.iter().enumerate() {
            let cell_path = temp_dir.path().join(format!("cell-{index}.ppm"));
            nle_ffmpeg::still_export_quiet(&self.project, cell.time, &cell_path).map_err(|e| {
                RpcError::internal(format!("look.sheet frame {} render: {e}", cell.frame))
            })?;
            let bytes = std::fs::read(&cell_path).map_err(|e| {
                RpcError::internal(format!("look.sheet frame {} read: {e}", cell.frame))
            })?;
            cell_pixels.push(parse_ppm(&bytes, self.cell_width, self.cell_height)?);
        }
        let ppm = crate::cmd::sheet::compose_cell_grid(
            &cell_pixels,
            self.columns,
            self.cell_width,
            self.cell_height,
            &labels,
        );
        let bytes = ppm.len() as u64;
        std::fs::write(&temp_image, &ppm)
            .map_err(|e| RpcError::internal(format!("look.sheet write: {e}")))?;
        std::fs::rename(&temp_image, &self.image_path)
            .map_err(|e| RpcError::internal(format!("look.sheet save: {e}")))?;
        Ok(Reply::LookSheet(LookSheetReply {
            sequence: self.sequence,
            image: self.image_path.display().to_string(),
            format: "ppm".into(),
            width: total_width,
            height: total_height,
            cell_width: self.cell_width,
            cell_height: self.cell_height,
            columns: self.columns,
            cells: self.cells,
            bytes,
        }))
    }
}

/// One perception call resolved under the handler lock and ready to run
/// without it.
pub(super) enum PerceptionJob {
    Sheet(LookSheetJob),
    Expectation(ExpectationCheckJob),
}

impl PerceptionJob {
    pub(super) fn run(self) -> Result<Reply, RpcError> {
        match self {
            Self::Sheet(job) => job.run(),
            Self::Expectation(job) => job.run(),
        }
    }
}

/// A deterministic expectation check over an owned project snapshot.
pub(super) struct ExpectationCheckJob {
    project: Project,
    sequence: Option<u32>,
    check: CatalogCheck,
    project_path: PathBuf,
}

impl ExpectationCheckJob {
    pub(super) fn run(self) -> Result<Reply, RpcError> {
        let analysis = AnalysisStores::at(&self.project_path);
        let verdict = evaluate_catalog(&self.project, self.sequence, &self.check, &analysis)
            .map_err(RpcError::invalid_params)?;
        Ok(Reply::ExpectationCheck(verdict))
    }
}

/// Parse the exact P6 PPM ffmpeg writes and return tightly packed RGB24.
fn parse_ppm(data: &[u8], width: u32, height: u32) -> Result<Vec<u8>, RpcError> {
    let mut index = 0usize;
    let mut tokens = Vec::new();
    while tokens.len() < 4 {
        while index < data.len() && data[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= data.len() {
            return Err(RpcError::internal("look.sheet cell: truncated PPM header"));
        }
        if data[index] == b'#' {
            while index < data.len() && data[index] != b'\n' {
                index += 1;
            }
            continue;
        }
        let start = index;
        while index < data.len() && !data[index].is_ascii_whitespace() {
            index += 1;
        }
        let token = std::str::from_utf8(&data[start..index])
            .map_err(|_| RpcError::internal("look.sheet cell: invalid PPM header"))?;
        tokens.push(token.to_string());
    }
    if tokens[0] != "P6" || tokens[3] != "255" {
        return Err(RpcError::internal(format!(
            "look.sheet cell: unexpected PPM header {tokens:?}"
        )));
    }
    let got_w: u32 = tokens[1]
        .parse()
        .map_err(|_| RpcError::internal("look.sheet cell: bad PPM width"))?;
    let got_h: u32 = tokens[2]
        .parse()
        .map_err(|_| RpcError::internal("look.sheet cell: bad PPM height"))?;
    if got_w != width || got_h != height {
        return Err(RpcError::internal(format!(
            "look.sheet cell is {got_w}×{got_h}, expected {width}×{height}"
        )));
    }
    if data
        .get(index)
        .is_some_and(|byte| byte.is_ascii_whitespace())
    {
        index += 1;
    }
    let expected = width as usize * height as usize * 3;
    if data.len().saturating_sub(index) != expected {
        return Err(RpcError::internal(format!(
            "look.sheet cell has {} bytes, expected {expected}",
            data.len().saturating_sub(index)
        )));
    }
    Ok(data[index..].to_vec())
}

impl ServeHandler {
    /// Dispatch perception/catalog calls (stdio path; socket mode intercepts
    /// the owned jobs earlier to drop the lock before rendering/reading).
    pub(super) fn perception_call(&mut self, call: &Call) -> Result<Reply, RpcError> {
        if let Some(job) = self.prepare_perception(call)? {
            return job.run();
        }
        match call {
            Call::ListenTranscript {
                asset,
                transcript,
                start,
                duration,
                silence_min,
                max_words,
            } => self.listen_transcript(
                *asset,
                transcript.as_deref(),
                *start,
                *duration,
                *silence_min,
                *max_words,
            ),
            Call::ListenLevels {
                product,
                start,
                duration,
                max_windows,
            } => self.listen_levels(product, *start, *duration, *max_windows),
            Call::ExpectationCatalog => Ok(self.expectation_catalog()),
            _ => unreachable!("perception_call only sees perception calls"),
        }
    }

    /// Resolve owned perception jobs under the handler lock.
    pub(super) fn prepare_perception(
        &self,
        call: &Call,
    ) -> Result<Option<PerceptionJob>, RpcError> {
        match call {
            Call::ExpectationCheck { check, sequence } => {
                check.validate().map_err(RpcError::invalid_params)?;
                if let Some(id) = sequence
                    && self.session.project().sequence(*id).is_none()
                {
                    return Err(RpcError::invalid_params(format!(
                        "sequence #{id} not found"
                    )));
                }
                Ok(Some(PerceptionJob::Expectation(ExpectationCheckJob {
                    project: self.session.project().clone(),
                    sequence: *sequence,
                    check: check.clone(),
                    project_path: self.session.path().to_path_buf(),
                })))
            }
            Call::LookSheet {
                sequence,
                times,
                cuts,
                columns,
                width,
                height,
            } => self.prepare_look_sheet(*sequence, times, *cuts, *columns, *width, *height),
            _ => Ok(None),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare_look_sheet(
        &self,
        sequence: Option<u32>,
        times: &[nle_core::Seconds],
        cuts: bool,
        columns: Option<u32>,
        width: Option<u32>,
        height: Option<u32>,
    ) -> Result<Option<PerceptionJob>, RpcError> {
        let project = self.session.project();
        let cells =
            sheet_cells(project, sequence, times, cuts).map_err(RpcError::invalid_params)?;
        if cells.is_empty() {
            return Err(RpcError::invalid_params("no contact-sheet cells"));
        }
        let default_columns = (cells.len() as f64).sqrt().ceil().max(1.0) as u32;
        let columns = columns.unwrap_or(default_columns);
        if columns == 0 || columns > MAX_SHEET_COLUMNS || columns > cells.len() as u32 {
            return Err(RpcError::invalid_params(format!(
                "columns must be between 1 and {MAX_SHEET_COLUMNS} and at most the {} cell(s)",
                cells.len()
            )));
        }
        let cell_width = width.unwrap_or(DEFAULT_SHEET_CELL_WIDTH);
        if !(16..=MAX_SHEET_CELL_WIDTH).contains(&cell_width) {
            return Err(RpcError::invalid_params(format!(
                "width must be between 16 and {MAX_SHEET_CELL_WIDTH}"
            )));
        }
        let cell_height = height.unwrap_or_else(|| {
            let derived = (cell_width * 9 / 16).clamp(16, MAX_SHEET_CELL_HEIGHT) & !1;
            derived.max(16)
        });
        if !(16..=MAX_SHEET_CELL_HEIGHT).contains(&cell_height) {
            return Err(RpcError::invalid_params(format!(
                "height must be between 16 and {MAX_SHEET_CELL_HEIGHT}"
            )));
        }
        let rows = (cells.len() as u32).div_ceil(columns);
        let raw_bytes = u64::from(columns)
            .checked_mul(u64::from(cell_width))
            .and_then(|w| w.checked_mul(u64::from(rows)))
            .and_then(|wh| wh.checked_mul(u64::from(cell_height)))
            .and_then(|n| n.checked_mul(3))
            .ok_or_else(|| RpcError::invalid_params("contact sheet dimensions overflow"))?;
        if raw_bytes > MAX_SHEET_BYTES {
            return Err(RpcError::invalid_params(format!(
                "contact sheet is {raw_bytes} raw bytes; the limit is {MAX_SHEET_BYTES}"
            )));
        }
        let sequence_id = sequence.unwrap_or_else(|| project.active_id());
        let mut scoped = project.clone();
        scoped
            .select_sequence(sequence_id)
            .map_err(|e| RpcError::invalid_params(e.to_string()))?;
        scoped.active_sequence_mut().video = Some(VideoSettings {
            width: cell_width,
            height: cell_height,
        });
        let key = sheet_key(
            &scoped,
            sequence_id,
            &cells,
            columns,
            cell_width,
            cell_height,
        );
        let image_path = nle_store::state::cache_dir(self.session.path())
            .join("perception")
            .join(format!("{key:016x}.ppm"));
        Ok(Some(PerceptionJob::Sheet(LookSheetJob {
            project: scoped,
            sequence: sequence_id,
            cells,
            columns,
            cell_width,
            cell_height,
            image_path,
        })))
    }

    pub(super) fn listen_transcript(
        &self,
        asset: u32,
        transcript: Option<&str>,
        start: Option<Seconds>,
        duration: Option<Seconds>,
        silence_min: Option<Seconds>,
        max_words: Option<u32>,
    ) -> Result<Reply, RpcError> {
        let project = self.session.project();
        let media = project.asset(asset).ok_or_else(|| {
            RpcError::invalid_params(format!("asset #{asset} is not in the media pool"))
        })?;
        let store = TranscriptStore::at(self.session.path());
        let limit = MAX_ANALYSIS_RECORD_BYTES as u64;
        let (hash, loaded) = match transcript {
            Some(hash) => {
                if !is_transcript_hash(hash) {
                    return Err(RpcError::invalid_params(format!(
                        "not a transcript hash: {hash:?}"
                    )));
                }
                let loaded = store
                    .get_with_limit(hash, limit)
                    .map_err(transcript_read_error)?;
                if loaded.asset != asset {
                    return Err(RpcError::invalid_params(format!(
                        "transcript {hash} is for asset #{}, not #{asset}",
                        loaded.asset
                    )));
                }
                (hash.to_string(), loaded)
            }
            None => {
                let matches: Vec<_> = store
                    .list_with_limit(limit)
                    .map_err(transcript_read_error)?
                    .into_iter()
                    .filter(|summary| summary.asset == asset)
                    .collect();
                match matches.len() {
                    0 => {
                        return Err(RpcError::invalid_params(format!(
                            "asset #{asset} has no stored transcript; call analysis.add or transcribe"
                        )));
                    }
                    1 => {
                        let summary = matches.into_iter().next().expect("one match");
                        let loaded = store
                            .get_with_limit(&summary.hash, limit)
                            .map_err(transcript_read_error)?;
                        (summary.hash, loaded)
                    }
                    count => {
                        let hashes: Vec<&str> = matches
                            .iter()
                            .map(|summary| summary.hash.as_str())
                            .collect();
                        return Err(RpcError::invalid_params(format!(
                            "asset #{asset} has {count} transcripts; pass a transcript hash: {}",
                            hashes.join(", ")
                        )));
                    }
                }
            }
        };
        let zero = Seconds::from_integer(0);
        let start = start.unwrap_or(zero);
        let end = match duration {
            Some(duration) => checked_add(&start, &duration)
                .ok_or_else(|| RpcError::invalid_params("window end overflows"))?,
            None => match media.duration() {
                Some(duration) => duration,
                None => loaded
                    .words
                    .iter()
                    .map(|word| word.end)
                    .max()
                    .unwrap_or(start),
            },
        };
        if end <= start {
            return Err(RpcError::invalid_params("window end must be after start"));
        }
        let length = checked_sub(&end, &start)
            .ok_or_else(|| RpcError::invalid_params("window length overflows"))?;
        if length > Seconds::from_integer(MAX_SLICE_SECONDS) {
            return Err(RpcError::invalid_params(format!(
                "window is {}s; the limit is {MAX_SLICE_SECONDS}s",
                nle_core::format_seconds(&length)
            )));
        }
        if let Some(asset_end) = media.duration()
            && end > asset_end
        {
            return Err(RpcError::invalid_params(format!(
                "window ends at {}s, past asset #{asset} at {}s",
                nle_core::format_seconds(&end),
                nle_core::format_seconds(&asset_end)
            )));
        }
        let silence_min = silence_min.unwrap_or_else(|| Seconds::new(1, 2));
        let max_words = max_words.unwrap_or(DEFAULT_TRANSCRIPT_WORDS as u32);
        let max_words = usize::try_from(max_words)
            .ok()
            .filter(|n| (1..=MAX_TRANSCRIPT_WORDS).contains(n))
            .ok_or_else(|| {
                RpcError::invalid_params(format!(
                    "max_words must be between 1 and {MAX_TRANSCRIPT_WORDS}"
                ))
            })?;
        let slice = slice_transcript(&loaded, &hash, start, end, silence_min, max_words)
            .map_err(RpcError::invalid_params)?;
        Ok(Reply::Transcript(slice))
    }

    pub(super) fn listen_levels(
        &self,
        product: &str,
        start: Option<Seconds>,
        duration: Option<Seconds>,
        max_windows: Option<u32>,
    ) -> Result<Reply, RpcError> {
        if !is_product_hash(product) {
            return Err(RpcError::invalid_params(format!(
                "not a product hash: {product:?}"
            )));
        }
        let limit = MAX_ANALYSIS_RECORD_BYTES as u64;
        let loaded = ProductStore::at(self.session.path())
            .get_with_limit(product, limit)
            .map_err(product_read_error)?;
        let max_windows = max_windows.unwrap_or(DEFAULT_LEVEL_WINDOWS as u32);
        let max_windows = usize::try_from(max_windows)
            .ok()
            .filter(|n| (1..=MAX_LEVEL_WINDOWS).contains(n))
            .ok_or_else(|| {
                RpcError::invalid_params(format!(
                    "max_windows must be between 1 and {MAX_LEVEL_WINDOWS}"
                ))
            })?;
        let slice = slice_levels(product, &loaded, start, duration, max_windows)
            .map_err(RpcError::invalid_params)?;
        Ok(Reply::Levels(slice))
    }

    pub(super) fn expectation_catalog(&self) -> Reply {
        Reply::Catalog(ExpectationCatalogReply {
            version: CATALOG_VERSION,
            entries: catalog(),
        })
    }
}

fn sheet_key(
    project: &Project,
    sequence: u32,
    cells: &[nle_core::perceive::SheetCell],
    columns: u32,
    width: u32,
    height: u32,
) -> u64 {
    let mut bytes = format!(
        "{}|{}|{}|{columns}|{width}|{height}|",
        project.revision,
        sequence,
        project.timeline.end()
    );
    for cell in cells {
        bytes.push_str(&format!("{}:{};", cell.frame, cell.label));
    }
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in bytes.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}
