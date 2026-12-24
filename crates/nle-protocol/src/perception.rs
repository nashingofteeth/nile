//! Wire replies for bounded perception reads and the expectation catalog.

use nle_core::expect::CatalogEntry;
use nle_core::perceive::SheetCell;
use serde::{Deserialize, Serialize};

/// `look.sheet` result: the cached PPM sheet and its exact cell map.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LookSheetReply {
    /// Sequence the sheet sampled.
    pub sequence: u32,
    /// Absolute path to the cached P6 PPM image.
    pub image: String,
    /// Image format (`ppm`).
    pub format: String,
    /// Full sheet width in pixels.
    pub width: u32,
    /// Full sheet height in pixels.
    pub height: u32,
    /// One cell's width in pixels.
    pub cell_width: u32,
    /// One cell's height in pixels.
    pub cell_height: u32,
    /// Columns in the grid.
    pub columns: u32,
    /// Cells in time order with exact timecodes/frames.
    pub cells: Vec<SheetCell>,
    /// Size of the PPM image in bytes.
    pub bytes: u64,
}

/// `expectation.catalog` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpectationCatalogReply {
    /// Catalog schema version.
    pub version: u32,
    /// Named checks in deterministic order.
    pub entries: Vec<CatalogEntry>,
}
