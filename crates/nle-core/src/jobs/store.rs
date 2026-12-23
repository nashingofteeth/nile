//! The per-project job store: id allocation, atomic record writes, recovery,
//! snapshots, temp sweeping and the shared temp path spellings.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use super::{
    BatchId, JOB_FILE, JOB_VERSION, JobError, JobExport, JobProgress, JobRecord, JobState,
    NEXT_ID_FILE, Recovery, SNAPSHOT_FILE,
};
use crate::project::Project;
use crate::state;

/// The per-project job directory. One store instance is cheap; it is just the
/// path.
#[derive(Debug, Clone)]
pub struct JobStore {
    dir: PathBuf,
}

impl JobStore {
    /// A store rooted at the project's job directory.
    pub fn at(project_path: &Path) -> Self {
        Self {
            dir: state::jobs_dir(project_path),
        }
    }

    /// The job directory itself.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The directory of job `id`.
    pub fn job_dir(&self, id: u64) -> PathBuf {
        self.dir.join(id.to_string())
    }

    /// The snapshot file of job `id`.
    pub fn snapshot_path(&self, id: u64) -> PathBuf {
        self.job_dir(id).join(SNAPSHOT_FILE)
    }

    /// The next unused id: one past the highest directory **and** one past the
    /// persisted high-water mark, whichever is greater. Ids are never reused:
    /// a stale client's `job.get 3` must not find a newer job. The directory
    /// scan alone is not enough, because `remove`/`prune` can delete the
    /// highest id.
    pub(super) fn next_id(&self) -> Result<u64, JobError> {
        let mut next = self.stored_next_id()?.unwrap_or(1);
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(next),
            Err(e) => return Err(JobError::io(&self.dir, e)),
        };
        for entry in entries {
            let entry = entry.map_err(|e| JobError::io(&self.dir, e))?;
            if let Some(id) = entry
                .file_name()
                .to_str()
                .and_then(|n| n.parse::<u64>().ok())
            {
                next = next.max(id + 1);
            }
        }
        Ok(next)
    }

    /// Read the persisted high-water mark. A missing file is normal (a project
    /// that predates the marker); an unreadable or non-positive one is an
    /// error, because silently falling back to the directory scan could
    /// recycle an id deleted before the marker was written.
    fn stored_next_id(&self) -> Result<Option<u64>, JobError> {
        let path = self.dir.join(NEXT_ID_FILE);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(JobError::io(&path, e)),
        };
        match text.trim().parse::<u64>().ok().filter(|id| *id > 0) {
            Some(id) => Ok(Some(id)),
            None => Err(JobError::NextId { path }),
        }
    }

    /// Persist the high-water mark before the record is written: a crash
    /// between the two skips an id (harmless) instead of recycling one.
    fn write_next_id(&self, next: u64) -> Result<(), JobError> {
        std::fs::create_dir_all(&self.dir).map_err(|e| JobError::io(&self.dir, e))?;
        let path = self.dir.join(NEXT_ID_FILE);
        let mut tmp =
            tempfile::NamedTempFile::new_in(&self.dir).map_err(|e| JobError::io(&self.dir, e))?;
        writeln!(tmp, "{next}").map_err(|e| JobError::io(&path, e))?;
        tmp.persist(&path)
            .map_err(|e| JobError::io(&path, e.error))?;
        Ok(())
    }

    /// Capture the project and queue a new job. The snapshot is written before
    /// the record: a crash between them leaves an ignored directory, never a
    /// record that points at a missing snapshot.
    pub fn create(
        &self,
        project: &Project,
        sequence: u32,
        output: PathBuf,
        export: JobExport,
    ) -> Result<JobRecord, JobError> {
        self.create_in_batch(project, sequence, output, export, None)
    }

    /// [`JobStore::create`] with an optional batch id/group recorded on the
    /// job.
    pub fn create_in_batch(
        &self,
        project: &Project,
        sequence: u32,
        output: PathBuf,
        export: JobExport,
        batch: Option<BatchId>,
    ) -> Result<JobRecord, JobError> {
        if project.sequence(sequence).is_none() {
            return Err(JobError::Sequence(sequence));
        }
        // A raw write would bypass `Project::save`'s validate and
        // `Document::save`'s clamp, queuing a snapshot `load_snapshot`
        // rejects. Repair the same copy the save path repairs and refuse
        // anything still invalid *before* allocating an id or a directory.
        project.validate()?;
        let mut snapshot = project.clone();
        crate::edit::clamp_project_all(&mut snapshot);
        snapshot.validate()?;
        let id = self.next_id()?;
        self.write_next_id(id + 1)?;
        let dir = self.job_dir(id);
        std::fs::create_dir_all(&dir).map_err(|e| JobError::io(&dir, e))?;
        let snapshot_path = PathBuf::from(SNAPSHOT_FILE);
        write_json(&dir.join(&snapshot_path), &snapshot)?;
        let record = JobRecord {
            version: JOB_VERSION,
            id,
            batch,
            state: JobState::Queued,
            revision: project.revision,
            sequence,
            output,
            export,
            created_at: now_secs(),
            started_at: None,
            finished_at: None,
            progress: JobProgress::default(),
            report: None,
            error: None,
            snapshot: snapshot_path,
        };
        self.update(&record)?;
        Ok(record)
    }

    /// Load one record; `Ok(None)` when the id has no record.
    pub fn get(&self, id: u64) -> Result<Option<JobRecord>, JobError> {
        let path = self.job_dir(id).join(JOB_FILE);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(JobError::io(path, e)),
        };
        let probe: VersionProbe =
            serde_json::from_str(&text).map_err(|e| JobError::json(&path, e))?;
        if probe.version != JOB_VERSION {
            return Err(JobError::Version {
                path,
                found: probe.version,
                supported: JOB_VERSION,
            });
        }
        let record: JobRecord =
            serde_json::from_str(&text).map_err(|e| JobError::json(&path, e))?;
        Ok(Some(record))
    }

    /// Every complete record, oldest id first. A directory without a
    /// `job.json` (a crash between mkdir and snapshot, or a hand-made dir) is
    /// skipped, as is a corrupt or newer record: one bad job must not hide the
    /// rest of the queue. IO failures still surface.
    pub fn list(&self) -> Result<Vec<JobRecord>, JobError> {
        Ok(self.list_inner()?.0)
    }

    /// `(records, skipped)`: a corrupt/newer `job.json` is reported for logging
    /// at startup and otherwise ignored; the directory stays on disk.
    fn list_inner(&self) -> Result<(Vec<JobRecord>, Vec<JobError>), JobError> {
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok((Vec::new(), Vec::new()));
            }
            Err(e) => return Err(JobError::io(&self.dir, e)),
        };
        let mut ids: Vec<u64> = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| JobError::io(&self.dir, e))?;
            if let Some(id) = entry
                .file_name()
                .to_str()
                .and_then(|n| n.parse::<u64>().ok())
            {
                ids.push(id);
            }
        }
        ids.sort_unstable();
        let mut jobs = Vec::with_capacity(ids.len());
        let mut skipped = Vec::new();
        for id in ids {
            match self.get(id) {
                Ok(Some(record)) => jobs.push(record),
                Ok(None) => {}
                Err(e @ (JobError::Json { .. } | JobError::Version { .. })) => skipped.push(e),
                Err(e) => return Err(e),
            }
        }
        Ok((jobs, skipped))
    }

    /// Rewrite one record atomically. The record's id names its directory.
    pub fn update(&self, record: &JobRecord) -> Result<(), JobError> {
        let dir = self.job_dir(record.id);
        std::fs::create_dir_all(&dir).map_err(|e| JobError::io(&dir, e))?;
        write_json(&dir.join(JOB_FILE), record)
    }

    /// Delete a job directory (record + snapshot). The caller decides whether
    /// the state allows it; an unknown id is [`JobError::NotFound`].
    ///
    /// The high-water mark is advanced *before* the directory disappears. A
    /// project written before `.next-id` existed has no marker, so removing its
    /// highest id would otherwise make `next_id` scan back over it and recycle
    /// the id on the next submit.
    pub fn remove(&self, id: u64) -> Result<(), JobError> {
        let dir = self.job_dir(id);
        if !dir.join(JOB_FILE).is_file() {
            return Err(JobError::NotFound(id));
        }
        let next = self.next_id()?.max(id.saturating_add(1));
        self.write_next_id(next)?;
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(JobError::NotFound(id)),
            Err(e) => Err(JobError::io(dir, e)),
        }
    }

    /// Startup recovery: a `running` job has no live ffmpeg child any more.
    /// Mark it `interrupted` (never silently resume). `interrupted` holds only
    /// the records flipped by **this** call, so a client is not sent events
    /// for historical interruptions; `skipped` carries corrupt/newer records
    /// the caller should log (their directories are left alone).
    pub fn recover(&self) -> Result<Recovery, JobError> {
        let (mut jobs, skipped) = self.list_inner()?;
        let now = now_secs();
        let mut interrupted = Vec::new();
        for job in &mut jobs {
            if job.state == JobState::Running {
                job.state = JobState::Interrupted;
                job.finished_at = Some(now);
                job.error = Some("server stopped while the job was running".to_string());
                self.update(job)?;
                interrupted.push(job.clone());
            }
        }
        Ok(Recovery {
            jobs,
            interrupted,
            skipped,
        })
    }

    /// The snapshot project a worker should render. The snapshot path is
    /// relative to the job directory (local state, but a hand-crafted
    /// `job.json` should not be able to point outside it).
    pub fn load_snapshot(&self, record: &JobRecord) -> Result<Project, JobError> {
        if record.snapshot.is_absolute()
            || record
                .snapshot
                .components()
                .any(|part| matches!(part, std::path::Component::ParentDir))
        {
            return Err(JobError::Io {
                path: self.job_dir(record.id).join(&record.snapshot),
                source: std::io::Error::other("snapshot path must stay inside the job directory"),
            });
        }
        let path = self.job_dir(record.id).join(&record.snapshot);
        Project::load(&path).map_err(|e| JobError::Io {
            path: path.clone(),
            source: std::io::Error::other(e.to_string()),
        })
    }

    /// Startup sweep: delete hidden render temps a crash left behind.
    ///
    /// A temp is only deleted when it is exactly [`partial_path`] (the render
    /// temp) or [`copy_path`] (the link-less publish staging file) of a
    /// **terminal** record. The renderer publishes or removes either path
    /// before the terminal record is written, so one still on disk cannot
    /// belong to a live export; a queued/running record is never considered.
    /// The path set comes from the records, not a glob, so no unexplained file
    /// is removed (a temp whose record was already deleted stays for a human).
    /// A path that is also some record's deliverable is skipped even if the
    /// names collide.
    pub fn sweep_temps(&self, jobs: &[JobRecord]) -> TempSweep {
        let mut sweep = TempSweep::default();
        let outputs: Vec<PathBuf> = jobs
            .iter()
            .map(|job| output_identity(&job.output))
            .collect();
        for job in jobs.iter().filter(|job| job.state.is_terminal()) {
            for temp in [
                partial_path(&job.output, job.id),
                copy_path(&job.output, job.id),
            ] {
                if outputs.contains(&output_identity(&temp)) {
                    continue;
                }
                match std::fs::remove_file(&temp) {
                    Ok(()) => sweep.removed.push(temp),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => sweep.failed.push((temp, e)),
                }
            }
        }
        sweep
    }
}

/// Only the on-disk schema version, read before the full record so a newer
/// schema is reported as [`JobError::Version`] even if its shape changed.
#[derive(serde::Deserialize)]
struct VersionProbe {
    version: u32,
}

/// Durable identity of a render output path: an existing file resolves
/// through symlinks and `..`; a missing file keeps its canonical parent and
/// file name. Two spellings naming one deliverable compare equal.
pub fn output_identity(output: &Path) -> PathBuf {
    if let Ok(existing) = output.canonicalize() {
        return existing;
    }
    let Some(name) = output.file_name() else {
        return output.to_path_buf();
    };
    let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) else {
        return output.to_path_buf();
    };
    parent
        .canonicalize()
        .map(|parent| parent.join(name))
        .unwrap_or_else(|_| output.to_path_buf())
}

/// What [`JobStore::sweep_temps`] found.
#[derive(Debug, Default)]
pub struct TempSweep {
    /// Stale temps that were deleted.
    pub removed: Vec<PathBuf>,
    /// Stale temps that could not be deleted, with the reason.
    pub failed: Vec<(PathBuf, std::io::Error)>,
}

/// The hidden temp path the renderer writes before publishing.
///
/// It keeps the output's extension (ffmpeg picks the muxer from it) and lives
/// beside the output so the publish stays on one filesystem. This spelling and
/// [`copy_path`] (derived from it) are the two the executor and the startup
/// sweep share; a different shape here would make a crash leftover invisible to
/// the sweep.
pub fn partial_path(output: &Path, id: u64) -> PathBuf {
    let name = output
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "out.mp4".to_string());
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => (stem, ext),
        _ => (name.as_str(), "mp4"),
    };
    output.with_file_name(format!(".{stem}.job{id}.{ext}"))
}

/// The staging path the link-less publish copies into before its final rename.
///
/// Deriving it from [`partial_path`] keeps both names in the same directory and
/// hidden, so a crash mid-copy leaves a file the startup sweep knows to remove
/// and never a truncated deliverable. The executor and the sweep share this
/// function; a different shape here would strand the staged copy.
pub fn copy_path(output: &Path, id: u64) -> PathBuf {
    let temp = partial_path(output, id);
    let mut name = temp
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".copy");
    temp.with_file_name(name)
}

/// Seconds since the epoch; 0 if the clock is before it (never panics).
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Serialize pretty JSON and rename a temp file over `path`. The temp lives in
/// the same directory so the rename is atomic (same filesystem).
fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), JobError> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| JobError::io(dir, e))?;
    let mut json = serde_json::to_string_pretty(value).map_err(|e| JobError::json(path, e))?;
    json.push('\n');
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| JobError::io(dir, e))?;
    tmp.write_all(json.as_bytes())
        .map_err(|e| JobError::io(path, e))?;
    tmp.persist(path).map_err(|e| JobError::io(path, e.error))?;
    Ok(())
}
