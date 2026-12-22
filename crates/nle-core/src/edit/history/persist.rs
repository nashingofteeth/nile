use super::*;

impl History {
    /// Serializable snapshot of this stack's undo entries. Both stacks are
    /// stored: `nile redo` runs in its own process, so a session-only redo
    /// stack would make it permanently empty.
    pub fn state(&self) -> HistoryState {
        HistoryState {
            done: self.done.clone(),
            undone: self.undone.clone(),
        }
    }

    /// Rebuild a [`History`] from a snapshot, honouring the depth cap.
    pub fn restore(state: HistoryState) -> Self {
        let mut done = state.done;
        if done.len() > MAX_HISTORY {
            let excess = done.len() - MAX_HISTORY;
            done.drain(0..excess);
        }
        let mut undone = state.undone;
        if undone.len() > MAX_HISTORY {
            let excess = undone.len() - MAX_HISTORY;
            undone.drain(0..excess);
        }
        Self {
            done,
            undone,
            actor: Actor::Human,
            defer_cap: false,
            warnings: Vec::new(),
            defer_annotations: false,
            batch_added: 0,
        }
    }
}

fn old_layout_error(path: &Path) -> std::io::Error {
    std::io::Error::other(format!(
        "history at {} uses the old .nile/<stem>/ layout; run `nile project migrate` \
         to back it up and reset it",
        path.display()
    ))
}

impl Histories {
    /// Drop every stack and remove the sidecar (a rebuild re-baselines).
    pub fn remove_sidecar(project_path: &Path) {
        let _ = std::fs::remove_file(Self::sidecar_path(project_path));
        let _ = std::fs::remove_file(crate::state::legacy_history_path(project_path));
        let _ = std::fs::remove_file(crate::state::legacy_stem_history_path(project_path));
    }

    /// Sidecar path for a project file (`nile.json` →
    /// `.nile/project-nile.json/history.json`). The histories live in the project's state
    /// directory so the whole set moves together.
    pub fn sidecar_path(project_path: &Path) -> PathBuf {
        crate::state::history_path(project_path)
    }

    /// Load a project's histories, copying an old adjacent sidecar into the
    /// state directory once if the new one does not exist yet.
    ///
    /// The adjacent copy is best-effort: `<stem>.history.json` predates the
    /// state key, so same-stem projects (`a.json` / `a.bak`) share one legacy
    /// source; each copies it into its own state directory on first load and
    /// the source is left in place.
    pub fn load_project(project_path: &Path) -> Result<Self, std::io::Error> {
        let path = Self::sidecar_path(project_path);
        match Self::load(&path) {
            Ok(histories) => Ok(histories),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let legacy = crate::state::legacy_history_path(project_path);
                let old_stem = crate::state::legacy_stem_history_path(project_path);
                if old_stem.exists() {
                    return Err(old_layout_error(&old_stem));
                }
                if !legacy.exists() {
                    return Err(e);
                }
                let histories = Self::load(&legacy)?;
                let _ = histories.save(&path);
                Ok(histories)
            }
            Err(e) => Err(e),
        }
    }

    /// Load only the current sidecar, with no legacy copy-in: a read-only
    /// command that does not need the stack must not create `.nile/`. A
    /// missing file is an empty stack; a corrupt or older-version one is
    /// refused.
    pub fn load_current_or_empty(project_path: &Path) -> Result<Self, std::io::Error> {
        match Self::load(&Self::sidecar_path(project_path)) {
            Ok(histories) => Ok(histories),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let old_stem = crate::state::legacy_stem_history_path(project_path);
                if old_stem.exists() {
                    return Err(old_layout_error(&old_stem));
                }
                Ok(Self::default())
            }
            Err(e) => Err(e),
        }
    }

    /// Read the stack a write would see without migrating: the current
    /// sidecar, else an adjacent legacy sidecar, else empty. No `.nile/`
    /// write happens, so preview can agree with apply on legacy layouts.
    pub fn load_without_migration(project_path: &Path) -> Result<Self, std::io::Error> {
        match Self::load(&Self::sidecar_path(project_path)) {
            Ok(histories) => Ok(histories),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let old_stem = crate::state::legacy_stem_history_path(project_path);
                if old_stem.exists() {
                    return Err(old_layout_error(&old_stem));
                }
                let legacy = crate::state::legacy_history_path(project_path);
                match Self::load(&legacy) {
                    Ok(histories) => Ok(histories),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
                    Err(e) => Err(e),
                }
            }
            Err(e) => Err(e),
        }
    }

    /// Load a sidecar on a path that may be written after the command
    /// succeeds: the current sidecar, else an adjacent legacy sidecar, else an
    /// empty stack. No load-time copy happens, so a refused command never
    /// creates `.nile/`; a successful history save lands the current sidecar.
    /// A corrupt or older-version sidecar is refused rather than silently
    /// reset.
    pub fn load_project_or_empty(project_path: &Path) -> Result<Self, std::io::Error> {
        Self::load_without_migration(project_path)
    }

    /// Atomic save to the sidecar file (crash can't corrupt it).
    pub fn save(&self, path: &Path) -> Result<(), std::io::Error> {
        let mut json = serde_json::to_string_pretty(&self.state())?;
        json.push('\n');
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        crate::state::create_private_dir(dir)?;
        let tmp = NamedTempFile::new_in(dir)?;
        tmp.as_file().write_all(json.as_bytes())?;
        tmp.persist(path).map_err(|e| e.error)?;
        Ok(())
    }

    /// Load a sidecar. Missing, corrupt or old-version file → error; use
    /// `Histories::default()` at the call site to start fresh.
    pub fn load(path: &Path) -> Result<Self, std::io::Error> {
        let text = std::fs::read_to_string(path)?;
        // Read the version before the body: a pre-v28 sidecar has no
        // `stacks`, and the refusal must name the version rather than fail
        // as a missing field.
        let probe: VersionProbe = serde_json::from_str(&text)
            .map_err(|e| std::io::Error::other(format!("corrupt history file: {e}")))?;
        if probe.version != HISTORY_VERSION {
            return Err(std::io::Error::other(format!(
                "history version {} unsupported (this build reads v{HISTORY_VERSION}); \
                 back up the sidecar and run `nile project migrate` to reset it",
                probe.version
            )));
        }
        let state: HistoriesState = serde_json::from_str(&text)
            .map_err(|e| std::io::Error::other(format!("corrupt history file: {e}")))?;
        Ok(Self::restore(state))
    }

    /// Serializable snapshot of every sequence's stacks, stamped with
    /// [`HISTORY_VERSION`].
    pub fn state(&self) -> HistoriesState {
        HistoriesState {
            version: HISTORY_VERSION,
            stacks: self
                .stacks
                .iter()
                .map(|(sequence, history)| (*sequence, history.state()))
                .collect(),
        }
    }

    /// Rebuild the set from a snapshot, restoring each sequence's cap.
    pub fn restore(state: HistoriesState) -> Self {
        let mut restored = Self::default();
        for (sequence, history) in state.stacks {
            restored.stacks.insert(sequence, History::restore(history));
        }
        restored
    }
}
