//! `expert.json`: the expert's identity and the nile capabilities it needs.
//!
//! The schema is deliberately data-only: nile never reads this file, and the
//! kit validates it before starting the expert. Capability patterns are exact
//! method names or a `<prefix>.*` wildcard (`action.*` matches `action.apply`
//! and `action.preview`).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use nle_protocol::Hello;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The only manifest schema this kit understands.
pub const MANIFEST_SCHEMA: &str = "nile.expert/1";

/// One expert's `expert.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// Schema tag, [`MANIFEST_SCHEMA`].
    pub schema: String,
    /// Expert name (`clip`, `course`, …). It names the state directory.
    pub name: String,
    /// Expert version, recorded in provenance as `Agent("<name>/<version>")`.
    pub version: String,
    /// One-line description.
    #[serde(default)]
    pub description: String,
    /// How a human/agent starts the expert.
    pub entrypoints: Entrypoints,
    /// The nile protocol this expert needs.
    pub protocol: Protocol,
    /// What the expert may do; advisory, enforced by the expert and nile's
    /// own actor rules.
    #[serde(default)]
    pub permissions: Permissions,
    /// Human-facing inputs.
    #[serde(default)]
    pub inputs: Vec<String>,
    /// Things the expert produces.
    #[serde(default)]
    pub outputs: Vec<String>,
    /// Model roles and how they are configured (never a secret).
    #[serde(default)]
    pub models: serde_json::Value,
    /// Approval defaults this expert requests.
    #[serde(default)]
    pub approval: ApprovalDefaults,
    /// Acceptance fixtures/cases.
    #[serde(default)]
    pub acceptance: Vec<String>,
    /// Commands the expert's tests run.
    #[serde(default)]
    pub tests: Vec<String>,
}

/// The two ways to start an expert.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entrypoints {
    /// CLI binary name (e.g. `clipgen`).
    pub cli: String,
    /// Skill document, relative to the expert directory.
    pub skill: String,
}

/// Wire-level requirements.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Protocol {
    /// Minimum nile `PROTOCOL_VERSION`.
    pub min: u32,
    /// Methods or `prefix.*` patterns the expert requires.
    #[serde(default)]
    pub requires: Vec<String>,
}

/// Advisory permissions recorded in the manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Permissions {
    /// `read-only` or `read-write`.
    #[serde(default = "read_only")]
    pub project: String,
    /// `read-only` or `read-write`.
    #[serde(default = "read_only")]
    pub analysis: String,
    /// May submit render jobs.
    #[serde(default)]
    pub render: bool,
    /// Named external model transports (e.g. `opencode`); empty means no
    /// network-capable backend.
    #[serde(default)]
    pub network: Vec<String>,
    /// State directory, relative to the project root.
    #[serde(default)]
    pub state: Option<String>,
}

fn read_only() -> String {
    "read-only".to_string()
}

impl Default for Permissions {
    fn default() -> Self {
        Self {
            project: read_only(),
            analysis: read_only(),
            render: false,
            network: Vec::new(),
            state: None,
        }
    }
}

/// Defaults the expert asks nile to enforce.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalDefaults {
    /// `required` or `skippable`.
    #[serde(default = "required")]
    pub default: String,
    /// Whether a human/policy may skip.
    #[serde(default)]
    pub skippable: bool,
    /// Who may skip; `human` and/or `policy`.
    #[serde(default)]
    pub skip_by: Vec<String>,
}

fn required() -> String {
    "required".to_string()
}

impl Default for ApprovalDefaults {
    fn default() -> Self {
        Self {
            default: required(),
            skippable: false,
            skip_by: Vec::new(),
        }
    }
}

/// Why a manifest is invalid.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ManifestError {
    /// The file could not be read.
    #[error("reading {path}: {detail}")]
    Io {
        /// Path attempted.
        path: PathBuf,
        /// Underlying error.
        detail: String,
    },
    /// The file is not valid JSON.
    #[error("parsing {path}: {detail}")]
    Json {
        /// Path attempted.
        path: PathBuf,
        /// Underlying error.
        detail: String,
    },
    /// A field is missing or unacceptable.
    #[error("{0}")]
    Invalid(String),
}

/// The required capability is not served.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum CapabilityError {
    /// The server protocol is too old.
    #[error("expert {name} needs protocol {needed}, server speaks {found}")]
    Protocol {
        /// Expert name.
        name: String,
        /// Required minimum.
        needed: u32,
        /// Server protocol.
        found: u32,
    },
    /// A required method/pattern is absent.
    #[error(
        "expert {name} needs {method}, which the server does not serve; the nile binary is probably old — install the current nile or set NILE_BIN to it"
    )]
    Missing {
        /// Expert name.
        name: String,
        /// Missing method or pattern.
        method: String,
    },
}

impl Manifest {
    /// Read, parse and validate `expert.json`.
    pub fn load(path: &Path) -> Result<Self, ManifestError> {
        let text = std::fs::read_to_string(path).map_err(|error| ManifestError::Io {
            path: path.to_path_buf(),
            detail: error.to_string(),
        })?;
        let manifest: Manifest =
            serde_json::from_str(&text).map_err(|error| ManifestError::Json {
                path: path.to_path_buf(),
                detail: error.to_string(),
            })?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Validate identity, entrypoints, state path and approval defaults.
    pub fn validate(&self) -> Result<(), ManifestError> {
        if self.schema != MANIFEST_SCHEMA {
            return Err(ManifestError::Invalid(format!(
                "schema must be {MANIFEST_SCHEMA}, found {:?}",
                self.schema
            )));
        }
        if !valid_name(&self.name) {
            return Err(ManifestError::Invalid(format!(
                "name must be lowercase letters, digits or '-', found {:?}",
                self.name
            )));
        }
        if self.version.trim().is_empty() {
            return Err(ManifestError::Invalid("version is empty".into()));
        }
        if self.entrypoints.cli.trim().is_empty() {
            return Err(ManifestError::Invalid("entrypoints.cli is empty".into()));
        }
        let skill = Path::new(&self.entrypoints.skill);
        if self.entrypoints.skill.trim().is_empty()
            || skill.is_absolute()
            || skill
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(ManifestError::Invalid(
                "entrypoints.skill must be a relative path without '..'".into(),
            ));
        }
        if let Some(state) = &self.permissions.state {
            let expected = format!("experts/{}", self.name);
            let path = Path::new(state);
            if path.is_absolute()
                || path
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
                || !(state == &expected || state.starts_with(&format!("{expected}/")))
            {
                return Err(ManifestError::Invalid(format!(
                    "permissions.state must start with {expected:?} and stay relative"
                )));
            }
        }
        for (what, level) in [
            ("permissions.project", &self.permissions.project),
            ("permissions.analysis", &self.permissions.analysis),
        ] {
            if level != "read-only" && level != "read-write" {
                return Err(ManifestError::Invalid(format!(
                    "{what} must be read-only or read-write, found {level:?}"
                )));
            }
        }
        if self.approval.default != "required" && self.approval.default != "skippable" {
            return Err(ManifestError::Invalid(
                "approval.default must be required or skippable".into(),
            ));
        }
        for who in &self.approval.skip_by {
            if who != "human" && who != "policy" {
                return Err(ManifestError::Invalid(format!(
                    "approval.skip_by has unknown actor {who:?}"
                )));
            }
        }
        if self.approval.default == "skippable"
            && (!self.approval.skippable || self.approval.skip_by.is_empty())
        {
            return Err(ManifestError::Invalid(
                "approval.default=skippable needs skippable=true and a skip_by actor".into(),
            ));
        }
        Ok(())
    }

    /// Refuse to start unless the server serves every required method.
    pub fn check(&self, hello: &Hello) -> Result<(), CapabilityError> {
        if hello.protocol < self.protocol.min {
            return Err(CapabilityError::Protocol {
                name: self.name.clone(),
                needed: self.protocol.min,
                found: hello.protocol,
            });
        }
        let served: BTreeSet<&str> = hello.methods.iter().map(String::as_str).collect();
        for pattern in &self.protocol.requires {
            if !matches_any(pattern, &served) {
                return Err(CapabilityError::Missing {
                    name: self.name.clone(),
                    method: pattern.clone(),
                });
            }
        }
        Ok(())
    }

    /// The expert-owned state directory under a project root.
    pub fn state_dir(&self, project_root: &Path) -> PathBuf {
        project_root.join(
            self.permissions
                .state
                .clone()
                .unwrap_or_else(|| format!("experts/{}", self.name)),
        )
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn matches_any(pattern: &str, served: &BTreeSet<&str>) -> bool {
    match pattern.strip_suffix(".*") {
        Some(prefix) if !prefix.is_empty() => {
            let family = format!("{prefix}.");
            served.iter().any(|method| method.starts_with(&family))
        }
        Some(_) => false,
        None => served.contains(pattern),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hello(protocol: u32, methods: &[&str]) -> Hello {
        Hello {
            protocol,
            project_version: nle_core::project::PROJECT_VERSION,
            revision: 1,
            depth: 0,
            active: 1,
            methods: methods.iter().map(|m| (*m).to_string()).collect(),
            client: None,
            register_owner: None,
            anchor_owner: None,
            read_only: None,
        }
    }

    fn manifest() -> Manifest {
        Manifest {
            schema: MANIFEST_SCHEMA.into(),
            name: "clip".into(),
            version: "0.1.0".into(),
            description: "test".into(),
            entrypoints: Entrypoints {
                cli: "clipgen".into(),
                skill: "skill/SKILL.md".into(),
            },
            protocol: Protocol {
                min: 5,
                requires: vec!["action.*".into(), "job.submit".into()],
            },
            permissions: Permissions {
                state: Some("experts/clip".into()),
                ..Default::default()
            },
            inputs: vec![],
            outputs: vec![],
            models: serde_json::Value::Null,
            approval: ApprovalDefaults::default(),
            acceptance: vec![],
            tests: vec![],
        }
    }

    #[test]
    fn a_valid_manifest_matches_served_methods() {
        let manifest = manifest();
        manifest.validate().unwrap();
        manifest
            .check(&hello(5, &["action.apply", "job.submit"]))
            .unwrap();
        assert_eq!(
            manifest.state_dir(Path::new("/show")),
            PathBuf::from("/show/experts/clip")
        );
    }

    #[test]
    fn a_missing_wildcard_member_is_refused() {
        let error = manifest().check(&hello(5, &["job.submit"])).unwrap_err();
        assert!(
            matches!(error, CapabilityError::Missing { .. }),
            "{error:?}"
        );
    }

    #[test]
    fn a_missing_method_names_the_binary_guidance() {
        let mut manifest = manifest();
        manifest.protocol.requires = vec!["projects.ls".into()];
        let error = manifest.check(&hello(5, &["job.submit"])).unwrap_err();
        let text = error.to_string();
        assert!(
            text.contains("projects.ls"),
            "names the missing method: {text}"
        );
        assert!(
            text.contains("old") && text.contains("NILE_BIN"),
            "points at an old binary and the override: {text}"
        );
        assert!(
            text.contains("install the current nile"),
            "says how to fix it: {text}"
        );
    }

    #[test]
    fn an_old_protocol_is_refused() {
        let error = manifest()
            .check(&hello(4, &["action.apply", "job.submit"]))
            .unwrap_err();
        assert!(
            matches!(error, CapabilityError::Protocol { .. }),
            "{error:?}"
        );
    }

    #[test]
    fn state_and_skill_paths_cannot_escape() {
        for state in ["../outside", "experts/clip-tools", "experts/clip_other"] {
            let mut bad = manifest();
            bad.permissions.state = Some(state.into());
            assert!(bad.validate().is_err(), "{state:?} was accepted");
        }
        let mut bad = manifest();
        bad.entrypoints.skill = "../SKILL.md".into();
        assert!(bad.validate().is_err());
    }

    #[test]
    fn wildcards_require_the_dot_separator() {
        let mut m = manifest();
        m.protocol.requires = vec!["job.*".into()];
        assert!(m.check(&hello(5, &["jobs.list"])).is_err());
        m.protocol.requires = vec![".*".into()];
        assert!(m.check(&hello(5, &["hello"])).is_err());
    }

    #[test]
    fn permission_levels_and_approval_pairs_are_checked() {
        let mut bad = manifest();
        bad.permissions.project = "root".into();
        assert!(bad.validate().is_err());
        let mut bad = manifest();
        bad.permissions.analysis = "none".into();
        assert!(bad.validate().is_err());
        let mut bad = manifest();
        bad.approval.default = "skippable".into();
        bad.approval.skippable = false;
        assert!(bad.validate().is_err());
    }

    #[test]
    fn unknown_fields_are_refused() {
        let text = r#"{
            "schema":"nile.expert/1","name":"clip","version":"0.1",
            "entrypoints":{"cli":"clipgen","skill":"skill/SKILL.md"},
            "protocol":{"min":5,"require":["action.apply"]}
        }"#;
        assert!(serde_json::from_str::<Manifest>(text).is_err());
    }

    #[test]
    fn schema_name_and_approval_are_checked() {
        let mut bad = manifest();
        bad.schema = "nile.expert/2".into();
        assert!(bad.validate().is_err());
        let mut bad = manifest();
        bad.name = "Clip Expert".into();
        assert!(bad.validate().is_err());
        let mut bad = manifest();
        bad.approval.skip_by = vec!["agent".into()];
        assert!(bad.validate().is_err());
    }
}
