//! Loading and atomic saving of render-report sidecars.

use std::io::Write as _;
use std::path::Path;

use nle_core::report::{REPORT_VERSION, RenderReport, ReportError};
use tempfile::NamedTempFile;

/// Persist and load a [`RenderReport`] sidecar.
pub trait RenderReportStore: Sized {
    /// Atomically write the report as JSON.
    fn save(&self, path: &Path) -> Result<(), ReportError>;

    /// Read and validate a report, refusing a version mismatch.
    fn load(path: &Path) -> Result<Self, ReportError>;
}

impl RenderReportStore for RenderReport {
    fn save(&self, path: &Path) -> Result<(), ReportError> {
        let mut json = serde_json::to_string_pretty(self)?;
        json.push('\n');
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let tmp = NamedTempFile::new_in(dir)?;
        tmp.as_file().write_all(json.as_bytes())?;
        tmp.persist(path).map_err(|e| e.error)?;
        Ok(())
    }

    fn load(path: &Path) -> Result<Self, ReportError> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(ReportError::NotFound(path.to_path_buf()));
            }
            Err(e) => return Err(e.into()),
        };
        let report: Self = serde_json::from_str(&text)?;
        if report.version != REPORT_VERSION {
            return Err(ReportError::Version(report.version));
        }
        report.validate()?;
        Ok(report)
    }
}
