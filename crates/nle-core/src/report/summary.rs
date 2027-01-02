//! Human summary lines for `nile report`.

use std::path::Path;

use crate::time::format_seconds;

use super::{RenderReport, nested};

impl RenderReport {
    /// Number of output spans that came through a nested window.
    pub fn nested_span_count(&self) -> usize {
        nested::nested_span_count(&self.frame_map)
    }

    /// One line for `nile report`. Flat reports keep the exact old wording;
    /// nested reports append the count of spans with nested provenance.
    pub fn summary(&self, path: &Path) -> String {
        let nested = self.nested_span_count();
        let suffix = if nested == 0 {
            String::new()
        } else {
            format!(" ({nested} nested)")
        };
        format!(
            "✓ {} — {} frames @ {}/{} · {} s · {} span(s){suffix} · {}",
            path.display(),
            self.frame_count,
            self.fps.numer(),
            self.fps.denom(),
            format_seconds(&self.duration),
            self.frame_map.len(),
            self.output
        )
    }
}
