//! The intent store and approval-policy sidecar under
//! `.nile/<project-id>/`.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use nle_core::intent::{ApprovalPolicy, Intent, IntentError};

use crate::state::state_dir;

/// The intent store under `.nile/<project-id>/intents/`.
pub struct IntentStore {
    dir: PathBuf,
}

impl IntentStore {
    /// The store beside `project_path`.
    pub fn at(project_path: &Path) -> Self {
        Self {
            dir: state_dir(project_path).join("intents"),
        }
    }

    /// The store directory (created on first write).
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Load every `*.json` intent, ascending by id. Foreign/corrupt files are
    /// an error: this is state, not a cache.
    pub fn list(&self) -> Result<Vec<Intent>, IntentError> {
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(IntentError::Io(error.to_string())),
        };
        let mut intents = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| IntentError::Io(e.to_string()))?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Some(id) = name.strip_suffix(".json").and_then(|s| s.parse().ok()) else {
                continue;
            };
            intents.push(self.get(id)?);
        }
        intents.sort_by_key(|intent| intent.id);
        Ok(intents)
    }

    /// Load one intent by id.
    pub fn get(&self, id: u64) -> Result<Intent, IntentError> {
        let path = self.dir.join(format!("{id}.json"));
        let text = std::fs::read_to_string(&path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                IntentError::NotFound(id)
            } else {
                IntentError::Io(error.to_string())
            }
        })?;
        let intent: Intent = serde_json::from_str(&text)
            .map_err(|error| IntentError::Json(id, error.to_string()))?;
        intent.validate()?;
        if intent.id != id {
            return Err(IntentError::Json(
                id,
                format!("file names #{id} but the body has #{}", intent.id),
            ));
        }
        Ok(intent)
    }

    /// Store a newly proposed intent, assigning its id.
    pub fn create(&self, mut intent: Intent) -> Result<Intent, IntentError> {
        if intent.id != 0 {
            return Err(IntentError::Invalid(
                "a new intent must not carry an id".into(),
            ));
        }
        let id = self.allocate()?;
        intent.id = id;
        intent.created = now_ms();
        intent.updated = intent.created;
        intent.validate()?;
        self.save(&intent)?;
        Ok(intent)
    }

    /// Atomically write an existing intent.
    pub fn save(&self, intent: &Intent) -> Result<(), IntentError> {
        intent.validate()?;
        if intent.id == 0 {
            return Err(IntentError::Invalid("intent has no id".into()));
        }
        std::fs::create_dir_all(&self.dir).map_err(|e| IntentError::Io(e.to_string()))?;
        let bytes = serde_json::to_vec_pretty(intent)
            .map_err(|e| IntentError::Invalid(format!("intent: {e}")))?;
        write_atomic(&self.dir.join(format!("{}.json", intent.id)), &bytes)
    }

    /// Allocate the next id from `.next-id`, never recycling.
    fn allocate(&self) -> Result<u64, IntentError> {
        std::fs::create_dir_all(&self.dir).map_err(|e| IntentError::Io(e.to_string()))?;
        let path = self.dir.join(".next-id");
        let floor = self
            .highest_existing()?
            .checked_add(1)
            .ok_or_else(|| IntentError::Invalid("intent id space exhausted".into()))?;
        let current = match std::fs::read_to_string(&path) {
            Ok(text) => text.trim().parse::<u64>().map_err(|error| {
                IntentError::Io(format!(
                    "invalid intent id counter {}: {error}",
                    path.display()
                ))
            })?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => floor,
            Err(error) => return Err(IntentError::Io(error.to_string())),
        }
        .max(floor);
        let next = current
            .checked_add(1)
            .ok_or_else(|| IntentError::Invalid("intent id space exhausted".into()))?;
        write_atomic(&path, next.to_string().as_bytes())?;
        Ok(current)
    }

    fn highest_existing(&self) -> Result<u64, IntentError> {
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(IntentError::Io(error.to_string())),
        };
        let mut max = 0;
        for entry in entries.flatten() {
            let name = entry.file_name();
            if let Some(id) = name
                .to_str()
                .and_then(|name| name.strip_suffix(".json"))
                .and_then(|s| s.parse::<u64>().ok())
            {
                max = max.max(id);
            }
        }
        Ok(max)
    }
}

/// Read and write the project's approval policy sidecar.
pub trait ApprovalPolicyStore: Sized {
    /// Read the policy beside a project, or the default when absent.
    fn load(project_path: &Path) -> Result<Self, IntentError>;

    /// Write the policy atomically.
    fn save(&self, project_path: &Path) -> Result<(), IntentError>;
}

impl ApprovalPolicyStore for ApprovalPolicy {
    fn load(project_path: &Path) -> Result<Self, IntentError> {
        let path = approval_path(project_path);
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let policy: Self = serde_json::from_str(&text)
                    .map_err(|error| IntentError::Json(0, format!("approval: {error}")))?;
                policy.validate()?;
                Ok(policy)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(IntentError::Io(error.to_string())),
        }
    }

    fn save(&self, project_path: &Path) -> Result<(), IntentError> {
        self.validate()?;
        let path = approval_path(project_path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| IntentError::Io(e.to_string()))?;
        }
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|e| IntentError::Invalid(format!("approval: {e}")))?;
        write_atomic(&path, &bytes)
    }
}

fn approval_path(project_path: &Path) -> PathBuf {
    state_dir(project_path).join("approval.json")
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), IntentError> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| IntentError::Io(e.to_string()))?;
    let tmp = dir.join(format!(
        ".{}.tmp-{}",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("intent"),
        std::process::id()
    ));
    std::fs::write(&tmp, bytes).map_err(|e| IntentError::Io(e.to_string()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        IntentError::Io(e.to_string())
    })
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
