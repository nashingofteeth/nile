//! Unit tests for the analysis module, split by family.
//!
//! Shared fixtures live here; each child reaches them and the module under
//! test through `use super::*`.

use super::*;
use crate::time::Seconds;
use std::path::Path;

mod audio;
mod product;
mod subject;
mod transcript;

fn s(n: i64) -> Seconds {
    Seconds::from_integer(n)
}

fn product(source: &Path, size: u64, mtime_secs: u64, mtime_nanos: u32) -> AnalysisProduct {
    AnalysisProduct {
        version: PRODUCT_VERSION,
        analyzer: AnalyzerInfo {
            name: "mean-luma".to_string(),
            version: 1,
        },
        sample: ProductSample {
            version: 1,
            key: "0123456789abcdef".to_string(),
            params: "fedcba9876543210".to_string(),
            source: SourceSignature {
                source: source.display().to_string(),
                source_arg: source.display().to_string(),
                source_size: size,
                source_mtime_secs: mtime_secs,
                source_mtime_nanos: mtime_nanos,
            },
        },
        result: ProductResult::MeanLuma {
            luma_milli: vec![53_000, 52_750],
        },
    }
}

fn product_in(dir: &Path) -> AnalysisProduct {
    product(&dir.join("red.mp4"), 1234, 1_700_000_000, 42)
}
