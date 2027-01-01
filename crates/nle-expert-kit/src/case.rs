//! Expert-owned case records under `experts/<name>/cases/`.
//!
//! The kit owns only the envelope (id, title, state, timestamps, opaque
//! data); the expert owns the meaning of `data`. One JSON file per case keeps
//! updates atomic and makes the registry easy to inspect by hand.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::store::{StoreError, atomic_write, normalize_relative, now_ms, safe_target};

/// Where a case is in the expert's review loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaseState {
    /// Freshly opened and not yet addressed.
    #[default]
    Open,
    /// A fix/check is in place, waiting for acknowledgement.
    Addressed,
    /// Still unresolved after review.
    Unresolved,
    /// Deliberately dismissed.
    Dismissed,
}

/// One expert-owned case record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Case {
    /// Stable id, also the file stem. Letters, digits, `-` and `_` only.
    pub id: String,
    /// Human title.
    pub title: String,
    /// Review state.
    #[serde(default)]
    pub state: CaseState,
    /// Opaque expert JSON.
    #[serde(default)]
    pub data: Value,
    /// Creation time (unix milliseconds; the store assigns it).
    #[serde(default)]
    pub created: u64,
    /// Last update time (unix milliseconds; the store assigns it).
    #[serde(default)]
    pub updated: u64,
}

impl Case {
    /// A new case with zero timestamps; [`CaseStore::add`] fills them in.
    pub fn new(id: impl Into<String>, title: impl Into<String>, state: CaseState) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            state,
            data: Value::Null,
            created: 0,
            updated: 0,
        }
    }

    /// Attach the opaque expert payload.
    pub fn with_data(mut self, data: Value) -> Self {
        self.data = data;
        self
    }
}

/// A directory of case JSON files, rooted at `<workspace>/cases`.
#[derive(Debug, Clone)]
pub struct CaseStore {
    root: PathBuf,
}

impl CaseStore {
    /// Open (creating if needed) the case registry under `workspace`.
    pub fn open(workspace: impl AsRef<Path>) -> Result<Self, StoreError> {
        let workspace =
            std::fs::canonicalize(workspace.as_ref()).map_err(|error| StoreError::Io {
                path: workspace.as_ref().to_path_buf(),
                detail: error.to_string(),
            })?;
        Ok(Self {
            root: crate::store::ensure_dir_inside(&workspace, &workspace.join("cases"))?,
        })
    }

    /// The canonical `cases/` directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Every case, sorted by id. A malformed or non-regular entry is an
    /// error, not a skip.
    pub fn list(&self) -> Result<Vec<Case>, StoreError> {
        let mut cases = Vec::new();
        let entries = std::fs::read_dir(&self.root).map_err(|error| StoreError::Io {
            path: self.root.clone(),
            detail: error.to_string(),
        })?;
        for entry in entries {
            let entry = entry.map_err(|error| StoreError::Io {
                path: self.root.clone(),
                detail: error.to_string(),
            })?;
            let path = entry.path();
            let metadata = entry.file_type().map_err(|error| StoreError::Io {
                path: path.clone(),
                detail: error.to_string(),
            })?;
            if !metadata.is_file() {
                return Err(StoreError::Invalid(format!(
                    "case entry {} is not a regular file",
                    path.display()
                )));
            }
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            let Some(id) = name.strip_suffix(".json") else {
                continue;
            };
            if id.starts_with('.') {
                continue;
            }
            cases.push(self.get(id)?);
        }
        cases.sort_by(|left, right| left.id.cmp(&right.id));
        Ok(cases)
    }

    /// Read one case by id.
    pub fn get(&self, id: &str) -> Result<Case, StoreError> {
        let relative = case_path(id)?;
        let target = safe_target(&self.root, &relative, false)?;
        let bytes = match std::fs::read(&target) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Err(StoreError::NotFound(id.to_string()));
            }
            Err(error) => {
                return Err(StoreError::Io {
                    path: target,
                    detail: error.to_string(),
                });
            }
        };
        let case: Case = serde_json::from_slice(&bytes).map_err(|error| StoreError::Json {
            path: self.root.join(&relative),
            detail: error.to_string(),
        })?;
        if case.id != id {
            return Err(StoreError::Invalid(format!(
                "case file {id:?}.json holds id {:?}",
                case.id
            )));
        }
        Ok(case)
    }

    /// Register a new case. Fails if the id is taken.
    pub fn add(&self, mut case: Case) -> Result<Case, StoreError> {
        let relative = case_path(&case.id)?;
        let target = safe_target(&self.root, &relative, true)?;
        if target.exists() {
            return Err(StoreError::Exists(case.id));
        }
        let now = now_ms();
        case.created = now;
        case.updated = now;
        self.write(&relative, &case)?;
        Ok(case)
    }

    /// Replace an existing case, preserving its creation time. Fails if the
    /// id is not registered.
    pub fn update(&self, mut case: Case) -> Result<Case, StoreError> {
        let existing = self.get(&case.id)?;
        let relative = case_path(&case.id)?;
        case.created = existing.created;
        case.updated = now_ms();
        self.write(&relative, &case)?;
        Ok(case)
    }

    fn write(&self, relative: &Path, case: &Case) -> Result<(), StoreError> {
        let bytes = serde_json::to_vec_pretty(case).map_err(|error| StoreError::Json {
            path: self.root.join(relative),
            detail: error.to_string(),
        })?;
        atomic_write(&self.root, relative, &bytes)?;
        Ok(())
    }
}

fn case_path(id: &str) -> Result<PathBuf, StoreError> {
    if id.is_empty()
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return Err(StoreError::Invalid(format!(
            "case id {id:?} must be letters, digits, '-' or '_'"
        )));
    }
    normalize_relative(Path::new(&format!("{id}.json")))
}
