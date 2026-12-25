//! `nile job ls|show|cancel|rm|prune|submit|batch`: the durable queue on
//! `nile serve`.
//!
//! Unlike `nile export` (synchronous, file-based), a job is submitted to the
//! running server, which snapshots the project and renders it in the
//! background. These commands never open the project directly: with no server
//! there is no queue to talk to, so the error says to start one. `batch` adds
//! no wire method: it is a client-side loop over `job.submit`, which refuses
//! an output that already exists or that a live job owns.

use std::io::BufReader;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};

use nle_core::jobs::{BatchId, ExportPreset, JobExport, JobRecord};
use nle_protocol::{Client, ClientError, Event, SequenceSummary};

use crate::session::{CLIENT_READ_TIMEOUT, client_from_stream};
use crate::{JobCmd, say};

type Rpc = Client<BufReader<UnixStream>, UnixStream>;

/// `job watch` idles between events; the server emits `JobProgress` about
/// every ffmpeg `-stats_period` (0.5 s by default) while rendering, so two
/// quiet minutes mean a stalled server, not a slow render.
const JOB_WATCH_IDLE_TIMEOUT: Duration = Duration::from_secs(120);

struct Connection {
    client: Rpc,
    /// A duplicate descriptor for changing the socket's read timeout later.
    /// `SO_RCVTIMEO` belongs to the shared socket, so setting it here also
    /// bounds the reader's next read.
    control: UnixStream,
}

fn connect(project: &Path) -> Result<Connection> {
    let socket = nle_store::state::session_socket_path(project);
    let stream = UnixStream::connect(&socket).with_context(|| {
        format!(
            "cannot reach a running server for {} (start `nile serve`)",
            project.display()
        )
    })?;
    let control = stream.try_clone().context("clone the server socket")?;
    let client = client_from_stream(stream, CLIENT_READ_TIMEOUT)?;
    Ok(Connection { client, control })
}

pub(crate) fn cmd_job(project: &Path, action: &JobCmd) -> Result<()> {
    let Connection {
        mut client,
        control,
    } = connect(project)?;
    match action {
        JobCmd::Ls { batch } => list_jobs(&mut client, batch)?,
        JobCmd::Show { id } => show_job(&mut client, *id)?,
        JobCmd::Watch { id } => watch_job(&mut client, &control, *id)?,
        JobCmd::Cancel { id, batch } => {
            cancel_jobs(&mut client, *id, batch.as_ref())?;
        }
        JobCmd::Rm { id } => remove_job(&mut client, *id)?,
        JobCmd::Prune {
            keep,
            older_than,
            batch,
        } => prune_jobs(&mut client, *keep, *older_than, batch.as_ref())?,
        JobCmd::Submit { .. } => submit_job(&mut client, action)?,
        JobCmd::Batch { .. } => submit_batch(&mut client, action)?,
    }
    Ok(())
}

fn list_jobs(client: &mut Rpc, batch: &Option<BatchId>) -> Result<()> {
    let list = client.jobs().map_err(anyhow::Error::msg)?;
    let jobs: Vec<JobRecord> = list
        .jobs
        .into_iter()
        .filter(|job| {
            batch
                .as_ref()
                .is_none_or(|id| job.batch.as_ref() == Some(id))
        })
        .collect();
    if jobs.is_empty() {
        match batch {
            Some(id) => say!("no jobs in batch {id} (revision {})", list.revision),
            None => say!("no jobs (revision {})", list.revision),
        }
        return Ok(());
    }
    for job in jobs {
        say!("{}", job_line(&job));
    }
    Ok(())
}

fn show_job(client: &mut Rpc, id: u64) -> Result<()> {
    let job = client.job(id).map_err(anyhow::Error::msg)?;
    say!("{}", serde_json::to_string_pretty(&job)?);
    Ok(())
}

fn watch_job(client: &mut Rpc, control: &UnixStream, id: u64) -> Result<()> {
    let job = client.job(id).map_err(anyhow::Error::msg)?;
    if job.state.is_terminal() {
        say!("{}", job_line(&job));
        return Ok(());
    }
    // Requests above use the normal call budget; the event loop may
    // legitimately idle between progress events, so it gets a longer
    // bound before the server is declared stalled.
    control
        .set_read_timeout(Some(JOB_WATCH_IDLE_TIMEOUT))
        .context("set the job watch timeout")?;
    say!("watching {}", job.summary());
    loop {
        let event = client
            .next_event()
            .map_err(|error| watch_error(id, error))?;
        match event {
            Some(Event::JobProgress {
                id: event_id,
                state,
                progress,
            }) if event_id == id => {
                let pct = (progress.fraction() * 100.0).round() as u32;
                say!(
                    "#{id} {} {}/{} {pct}%",
                    state.label(),
                    progress.done,
                    progress.total
                );
            }
            Some(Event::JobChanged {
                id: event_id,
                state,
                report,
            }) if event_id == id => {
                match report {
                    Some(report) => say!("#{id} {} report {}", state.label(), report.display()),
                    None => say!("#{id} {}", state.label()),
                }
                if state.is_terminal() {
                    return Ok(());
                }
            }
            // Another job's event is not ours: a server serves more
            // than one watcher, and all events share the connection.
            Some(_) => {}
            None => bail!("server closed while watching job #{id}"),
        }
    }
}

fn cancel_jobs(client: &mut Rpc, id: Option<u64>, batch: Option<&BatchId>) -> Result<()> {
    match (id, batch) {
        (Some(id), None) => {
            let job = client.cancel_job(id).map_err(anyhow::Error::msg)?;
            say!("cancelling {}", job.summary());
        }
        (None, Some(batch)) => {
            let targets: Vec<JobRecord> = client
                .jobs()
                .map_err(anyhow::Error::msg)?
                .jobs
                .into_iter()
                .filter(|job| job.batch.as_ref() == Some(batch) && !job.state.is_terminal())
                .collect();
            if targets.is_empty() {
                say!("batch {batch}: nothing to cancel");
                return Ok(());
            }
            let mut cancelled = 0usize;
            let mut failed: Vec<(u64, String)> = Vec::new();
            for job in targets {
                match cancel_job_or_terminal(client, job.id) {
                    Ok(Some(job)) => {
                        say!("cancelling {} (batch {batch})", job.summary());
                        cancelled += 1;
                    }
                    // A job that reached a terminal state (or vanished after a
                    // concurrent prune) before its cancel landed is not a
                    // failure of the batch.
                    Ok(None) => {}
                    Err(error) => failed.push(error),
                }
            }
            if !failed.is_empty() {
                for (id, error) in &failed {
                    say!("could not cancel #{id} in batch {batch}: {error}");
                }
                bail!(
                    "batch {batch}: {} job(s) could not be cancelled",
                    failed.len()
                );
            }
            if cancelled == 0 {
                say!("batch {batch}: nothing to cancel");
            }
        }
        (None, None) => bail!("job cancel needs a job id or --batch ID"),
        (Some(_), Some(_)) => bail!("job cancel takes either a job id or --batch ID"),
    }
    Ok(())
}

fn cancel_job_or_terminal(
    client: &mut Rpc,
    id: u64,
) -> std::result::Result<Option<JobRecord>, (u64, String)> {
    const ATTEMPTS: usize = 40;
    let mut last = String::new();
    for attempt in 0..ATTEMPTS {
        match client.cancel_job(id) {
            Ok(job) => return Ok(Some(job)),
            Err(error) => {
                let message = error.to_string();
                if message.contains(" is already ") || message.contains(" not found") {
                    return Ok(None);
                }
                if message.contains(" is finishing") && attempt + 1 < ATTEMPTS {
                    last = message;
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                }
                return Err((id, message));
            }
        }
    }
    Err((id, last))
}

fn remove_job(client: &mut Rpc, id: u64) -> Result<()> {
    let job = client.remove_job(id).map_err(anyhow::Error::msg)?;
    say!("removed {}", job.summary());
    Ok(())
}

fn prune_jobs(
    client: &mut Rpc,
    keep: u64,
    older_than: Option<u64>,
    batch: Option<&BatchId>,
) -> Result<()> {
    let pruned = client
        .prune_jobs(keep, older_than, batch.cloned())
        .map_err(anyhow::Error::msg)?;
    if pruned.removed.is_empty() && pruned.failed.is_empty() {
        match batch {
            Some(id) => say!("batch {id}: nothing to prune"),
            None => say!("nothing to prune"),
        }
    } else if !pruned.removed.is_empty() {
        let ids: Vec<String> = pruned.removed.iter().map(|id| format!("#{id}")).collect();
        match batch {
            Some(id) => say!(
                "pruned {} job(s) in batch {id}: {}",
                pruned.removed.len(),
                ids.join(" ")
            ),
            None => say!("pruned {} job(s): {}", pruned.removed.len(), ids.join(" ")),
        }
    }
    if !pruned.failed.is_empty() {
        for failure in &pruned.failed {
            match batch {
                Some(id) => say!(
                    "could not prune #{} in batch {id}: {}",
                    failure.id,
                    failure.error
                ),
                None => say!("could not prune #{}: {}", failure.id, failure.error),
            }
        }
        match batch {
            Some(id) => bail!(
                "batch {id}: {} job(s) could not be pruned",
                pruned.failed.len()
            ),
            None => bail!("{} job(s) could not be pruned", pruned.failed.len()),
        }
    }
    Ok(())
}

fn submit_job(client: &mut Rpc, action: &JobCmd) -> Result<()> {
    let JobCmd::Submit {
        output,
        sequence,
        preset,
        crf,
        encoder_preset,
        batch,
    } = action
    else {
        unreachable!("submit_job handles JobCmd::Submit")
    };
    let hello = client.hello().map_err(anyhow::Error::msg)?;
    let sequence = sequence.unwrap_or(hello.active);
    let output = absolute_path(output)?;
    // No `--preset`: follow the sequence's stored default. Read the
    // listing only when needed, so an explicit tier costs no call.
    let export_preset = match preset {
        Some(preset) => (*preset).into(),
        None => {
            let listed = client.sequences().map_err(anyhow::Error::msg)?;
            sequence_preset(&listed.sequences, sequence)?
        }
    };
    let export = JobExport {
        preset: export_preset,
        crf: *crf,
        encoder_preset: encoder_preset.clone(),
    };
    let job = client
        .submit_job(hello.revision, output, sequence, export, batch.clone())
        .map_err(anyhow::Error::msg)?;
    say!("{}", queued_line(&job));
    Ok(())
}

fn submit_batch(client: &mut Rpc, action: &JobCmd) -> Result<()> {
    let JobCmd::Batch {
        output_dir,
        batch,
        sequence,
        preset,
        crf,
        encoder_preset,
    } = action
    else {
        unreachable!("submit_batch handles JobCmd::Batch")
    };
    // Read the revision once: `job.submit` is not a model write, so
    // every submit in the batch uses the same CAS token. A concurrent
    // edit makes a later submit refuse instead of mixing revisions.
    let hello = client.hello().map_err(anyhow::Error::msg)?;
    let listed = client.sequences().map_err(anyhow::Error::msg)?;
    let available: Vec<u32> = listed.sequences.iter().map(|item| item.id).collect();
    let picked = select_sequences(&available, sequence)?;
    if picked.is_empty() {
        bail!("no sequences to render");
    }
    let dir = absolute_path(output_dir)?;
    // Refuse before creating anything: a bad selection or an existing
    // file must not leave a directory (or half a batch) behind.
    let plan = plan_outputs(&dir, &picked)?;
    let created = create_output_dir(&dir)?;
    let explicit: Option<ExportPreset> = preset.map(Into::into);
    let batch = match batch {
        Some(batch) => batch.clone(),
        None => default_batch_id()?,
    };
    let mut queued: Vec<u64> = Vec::new();
    for (sequence, output) in plan {
        // Without a flag every sequence renders at its own tier.
        let export = JobExport {
            preset: match explicit {
                Some(preset) => preset,
                None => sequence_preset(&listed.sequences, sequence)?,
            },
            crf: *crf,
            encoder_preset: encoder_preset.clone(),
        };
        match client.submit_job(
            hello.revision,
            output,
            sequence,
            export,
            Some(batch.clone()),
        ) {
            Ok(job) => {
                say!("{}", queued_line(&job));
                queued.push(job.id);
            }
            Err(error) => {
                // The server may refuse a path a live job owns even
                // though our `symlink_metadata` plan passed. If nothing
                // was queued, do not leave the components this batch
                // made.
                if queued.is_empty() {
                    discard_created_dirs(&created);
                }
                return Err(batch_submit_error(
                    anyhow::Error::msg(error),
                    sequence,
                    &queued,
                    &batch,
                ));
            }
        }
    }
    say!("batch {batch}: queued {} job(s)", queued.len());
    Ok(())
}

/// Resolve a batch's sequence ids. Explicit ids keep the command-line order,
/// so job ids follow the user's intent; no ids means the server's listing
/// order. Duplicates and unknown ids are refused here, before any submit or
/// output-directory side effect.
fn select_sequences(available: &[u32], chosen: &[u32]) -> Result<Vec<u32>> {
    if chosen.is_empty() {
        return Ok(available.to_vec());
    }
    let mut picked = Vec::with_capacity(chosen.len());
    for &id in chosen {
        if picked.contains(&id) {
            bail!("sequence #{id} was given more than once");
        }
        if !available.contains(&id) {
            bail!(
                "no sequence #{id} in this project (have: {})",
                id_list(available)
            );
        }
        picked.push(id);
    }
    Ok(picked)
}

/// One deterministic name per sequence. Ids are unique and stable; display
/// names are not (spaces, slashes, renames), so this never needs sanitizing.
fn batch_name(sequence: u32) -> String {
    format!("sequence-{sequence}.mp4")
}

/// Resolve every target before the first submit. Checking all of them up front
/// means an existing file refuses the whole batch rather than a half-queued
/// one.
fn plan_outputs(dir: &Path, sequences: &[u32]) -> Result<Vec<(u32, PathBuf)>> {
    let mut plan = Vec::with_capacity(sequences.len());
    for &sequence in sequences {
        let output = dir.join(batch_name(sequence));
        // `symlink_metadata` sees a dangling symlink (and a directory), which
        // `Path::exists` would miss: the publish would refuse it later, but
        // the batch should refuse before any submit.
        if std::fs::symlink_metadata(&output).is_ok() {
            bail!(
                "{} already exists; the batch refuses to overwrite a render",
                output.display()
            );
        }
        plan.push((sequence, output));
    }
    Ok(plan)
}

/// Create `dir` and its missing ancestors one component at a time, returning
/// the components this call created (outermost first). `create_dir_all`
/// cannot tell "I made it" from "someone else already had it", so a caller
/// that may need to undo its work must own exactly these components.
fn create_output_dir(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut missing: Vec<PathBuf> = Vec::new();
    let mut current = dir;
    loop {
        match std::fs::metadata(current) {
            Ok(meta) => {
                if !meta.is_dir() {
                    bail!("{} exists and is not a directory", current.display());
                }
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                missing.push(current.to_path_buf());
                match current.parent() {
                    Some(parent) if !parent.as_os_str().is_empty() => current = parent,
                    _ => break,
                }
            }
            Err(error) => {
                return Err(error).with_context(|| {
                    format!("inspect the output directory {}", current.display())
                });
            }
        }
    }
    missing.reverse();

    let mut created: Vec<PathBuf> = Vec::with_capacity(missing.len());
    for path in missing {
        match std::fs::create_dir(&path) {
            Ok(()) => created.push(path),
            // Another process won this component between the scan and the
            // create; it is not ours to remove.
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                if !path.is_dir() {
                    discard_created_dirs(&created);
                    bail!("{} exists and is not a directory", path.display());
                }
            }
            Err(error) => {
                discard_created_dirs(&created);
                return Err(error)
                    .with_context(|| format!("create the output directory {}", path.display()));
            }
        }
    }
    Ok(created)
}

/// Remove directories this batch created, innermost first. `remove_dir`
/// refuses a non-empty tree, so a directory another writer filled is left
/// alone; the submit error stays the one reported, so a cleanup failure is
/// ignored.
fn discard_created_dirs(created: &[PathBuf]) {
    for dir in created.iter().rev() {
        let _ = std::fs::remove_dir(dir);
    }
}

/// A generated batch id for a `job batch` invocation without `--batch`.
fn default_batch_id() -> Result<BatchId> {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let raw = format!("batch-{millis}-{}", std::process::id());
    BatchId::parse(&raw).map_err(anyhow::Error::msg)
}

/// One queued-job confirmation line, naming its batch when grouped.
fn queued_line(job: &JobRecord) -> String {
    let mut line = format!(
        "queued job #{} for sequence #{} → {}",
        job.id,
        job.sequence,
        job.output.display()
    );
    if let Some(batch) = &job.batch {
        line.push_str(&format!(" (batch {batch})"));
    }
    line
}

/// A failed batch submit: always names the sequence and batch, and names the
/// jobs already queued so a partial batch is actionable.
fn batch_submit_error(
    error: anyhow::Error,
    sequence: u32,
    queued: &[u64],
    batch: &BatchId,
) -> anyhow::Error {
    let error = error.context(format!("submit sequence #{sequence} in batch {batch}"));
    if queued.is_empty() {
        error
    } else {
        error.context(format!(
            "queued {} job(s) in batch {batch} before the batch failed: {}",
            queued.len(),
            id_list(queued)
        ))
    }
}

fn id_list<T: std::fmt::Display>(ids: &[T]) -> String {
    if ids.is_empty() {
        return "none".to_string();
    }
    ids.iter()
        .map(|id| format!("#{id}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The server's cwd differs from the client's, so a relative path would name
/// a different file (or batch directory) than the user meant. Resolve it here.
fn absolute_path(output: &Path) -> Result<PathBuf> {
    let output = crate::cmd::import::expand_tilde(output);
    if output.is_absolute() {
        return Ok(output);
    }
    Ok(std::env::current_dir()?.join(output))
}

/// The default tier of a listed sequence. Called only when the caller did not
/// pass `--preset`; an explicit flag is mapped at the call site, so this
/// function has no second precedence branch to keep in sync. An unknown id is
/// refused here (with the available list) instead of reaching `job.submit` as
/// a server error.
fn sequence_preset(listed: &[SequenceSummary], sequence: u32) -> Result<ExportPreset> {
    listed
        .iter()
        .find(|item| item.id == sequence)
        .map(|item| item.preset)
        .ok_or_else(|| {
            let ids: Vec<u32> = listed.iter().map(|item| item.id).collect();
            anyhow::anyhow!(
                "no sequence #{sequence} in this project (have: {})",
                id_list(&ids)
            )
        })
}

/// A `job watch` read failure. A timeout names the job and its idle budget:
/// the stream may now be mid-frame, so the connection is abandoned instead of
/// retried.
fn watch_error(id: u64, error: ClientError) -> anyhow::Error {
    if is_timeout(&error) {
        anyhow::anyhow!(
            "job #{id}: no event within {JOB_WATCH_IDLE_TIMEOUT:?}; the server may be stalled ({error})"
        )
    } else {
        anyhow::Error::msg(error)
    }
}

fn is_timeout(error: &ClientError) -> bool {
    matches!(
        error,
        ClientError::Io(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
            )
    )
}

fn job_line(job: &JobRecord) -> String {
    let mut line = format!(
        "{:<4} {:<12} seq {} {:<6}  {}",
        format!("#{}", job.id),
        job.state.label(),
        job.sequence,
        (job.progress.fraction() * 100.0).round() as u32,
        job.output.display()
    );
    if let Some(batch) = &job.batch {
        line.push_str(&format!("  batch {batch}"));
    }
    if let Some(report) = &job.report {
        line.push_str(&format!("  report {}", report.display()));
    }
    if let Some(error) = &job.error {
        line.push_str(&format!("  — {error}"));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job_record() -> JobRecord {
        JobRecord {
            version: nle_core::jobs::JOB_VERSION,
            id: 3,
            batch: None,
            state: nle_core::jobs::JobState::Queued,
            revision: 7,
            sequence: 1,
            output: PathBuf::from("/media/out.mp4"),
            export: JobExport::default(),
            created_at: 1,
            started_at: None,
            finished_at: None,
            progress: Default::default(),
            report: None,
            error: None,
            snapshot: PathBuf::from("project.json"),
        }
    }

    fn listed_sequences() -> Vec<SequenceSummary> {
        serde_json::from_value(serde_json::json!([
            {"id": 1, "name": "A", "preset": "max", "playhead": "0/1", "clips": 0},
            {"id": 2, "name": "B", "playhead": "0/1", "clips": 0}
        ]))
        .expect("sequence summaries")
    }

    #[test]
    fn a_watch_timeout_names_the_job_and_the_idle_budget() {
        let timeout = ClientError::Io(std::io::Error::new(std::io::ErrorKind::TimedOut, "no data"));
        let text = watch_error(7, timeout).to_string();
        assert!(text.contains("job #7"), "{text}");
        assert!(text.contains("no event within"), "{text}");
        assert!(text.contains("120"), "{text}");

        let closed = ClientError::Eof;
        let text = watch_error(8, closed).to_string();
        assert!(!text.contains("no event within"), "{text}");
        assert!(text.contains("connection closed"), "{text}");
    }

    #[test]
    fn a_job_tier_follows_the_sequence_default() {
        let listed = listed_sequences();
        assert_eq!(
            sequence_preset(&listed, 1).expect("sequence 1"),
            ExportPreset::Max
        );
        assert_eq!(
            sequence_preset(&listed, 2).expect("sequence 2"),
            ExportPreset::Balanced,
            "a missing preset reads as balanced"
        );
    }

    #[test]
    fn a_job_tier_for_an_unknown_sequence_names_the_available_ids() {
        let listed = listed_sequences();
        let error = sequence_preset(&listed, 9)
            .expect_err("unknown")
            .to_string();
        assert!(error.contains("no sequence #9"), "{error}");
        assert!(error.contains("#1, #2"), "{error}");
    }

    #[test]
    fn batch_selection_defaults_to_the_listing_order() {
        assert_eq!(
            select_sequences(&[3, 1, 2], &[]).expect("default"),
            [3, 1, 2]
        );
    }

    #[test]
    fn batch_selection_keeps_the_requested_order() {
        assert_eq!(
            select_sequences(&[1, 2, 3], &[3, 1]).expect("explicit"),
            [3, 1]
        );
    }

    #[test]
    fn batch_selection_refuses_duplicates_and_unknown_ids() {
        let duplicate = select_sequences(&[1, 2], &[2, 2])
            .expect_err("duplicate")
            .to_string();
        assert!(
            duplicate.contains("sequence #2") && duplicate.contains("more than once"),
            "{duplicate}"
        );

        let unknown = select_sequences(&[1, 2], &[9])
            .expect_err("unknown")
            .to_string();
        assert!(unknown.contains("no sequence #9"), "{unknown}");
        assert!(unknown.contains("#1, #2"), "{unknown}");
    }

    #[test]
    fn batch_plan_names_outputs_in_selection_order() {
        let dir = tempfile::tempdir().expect("tempdir");
        let plan = plan_outputs(dir.path(), &[4, 2]).expect("plan");
        assert_eq!(
            plan,
            vec![
                (4, dir.path().join("sequence-4.mp4")),
                (2, dir.path().join("sequence-2.mp4")),
            ]
        );
    }

    #[test]
    fn batch_plan_refuses_an_existing_output_without_writing() {
        let parent = tempfile::tempdir().expect("tempdir");
        let dir = parent.path().join("renders");
        std::fs::create_dir(&dir).expect("mkdir");
        std::fs::write(dir.join("sequence-2.mp4"), b"an old render").expect("write");

        let error = plan_outputs(&dir, &[1, 2])
            .expect_err("existing file")
            .to_string();
        assert!(error.contains("sequence-2.mp4"), "{error}");
        assert_eq!(
            std::fs::read(dir.join("sequence-2.mp4")).expect("read"),
            b"an old render",
            "the existing file is untouched"
        );
        assert!(
            !dir.join("sequence-1.mp4").exists(),
            "the plan writes nothing"
        );
    }

    #[test]
    fn batch_plan_refuses_a_directory_and_a_dangling_symlink() {
        let parent = tempfile::tempdir().expect("tempdir");
        let dir = parent.path().join("renders");
        std::fs::create_dir(&dir).expect("mkdir");
        std::fs::create_dir(dir.join("sequence-1.mp4")).expect("mkdir output name");

        let error = plan_outputs(&dir, &[1])
            .expect_err("a directory is not a render slot")
            .to_string();
        assert!(error.contains("sequence-1.mp4"), "{error}");
        assert!(error.contains("already exists"), "{error}");

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                parent.path().join("missing.mp4"),
                dir.join("sequence-2.mp4"),
            )
            .expect("dangling symlink");
            let error = plan_outputs(&dir, &[2])
                .expect_err("a dangling symlink still owns the name")
                .to_string();
            assert!(error.contains("sequence-2.mp4"), "{error}");
            assert!(error.contains("already exists"), "{error}");
        }
    }

    #[test]
    fn created_batch_directories_are_removed_in_reverse_and_never_beyond_them() {
        let parent = tempfile::tempdir().expect("tempdir");

        // A deep missing path: every component is ours, so all go.
        let deep = parent.path().join("a").join("b").join("c");
        let created = create_output_dir(&deep).expect("create deep");
        assert_eq!(
            created,
            vec![
                parent.path().join("a"),
                parent.path().join("a").join("b"),
                deep.clone()
            ]
        );
        assert!(deep.is_dir());
        discard_created_dirs(&created);
        assert!(!parent.path().join("a").exists(), "the whole chain goes");

        // An existing prefix is not ours; only the missing suffix is undone.
        let existing = parent.path().join("existing");
        std::fs::create_dir(&existing).expect("mkdir");
        let deeper = existing.join("x").join("y");
        let created = create_output_dir(&deeper).expect("create under existing");
        assert_eq!(created, vec![existing.join("x"), deeper.clone()]);
        discard_created_dirs(&created);
        assert!(existing.is_dir(), "the pre-existing directory stays");
        assert!(!existing.join("x").exists(), "our suffix goes");

        // A created directory another writer filled is left alone.
        let occupied = parent.path().join("occupied");
        let created = create_output_dir(&occupied).expect("create occupied");
        std::fs::write(occupied.join("sequence-1.mp4"), b"a render").expect("write");
        discard_created_dirs(&created);
        assert!(
            occupied.join("sequence-1.mp4").exists(),
            "a non-empty directory is not removed"
        );
    }

    #[test]
    fn a_partial_batch_names_the_batch_and_jobs_already_queued() {
        let batch = BatchId::parse("nightly-1").expect("batch");
        let error =
            batch_submit_error(anyhow::anyhow!("job #7 is rendering to x"), 1, &[8], &batch);
        let text = format!("{error:#}");
        assert!(
            text.contains("submit sequence #1 in batch nightly-1"),
            "{text}"
        );
        assert!(
            text.contains("queued 1 job(s) in batch nightly-1 before the batch failed: #8"),
            "{text}"
        );
        assert!(text.contains("job #7"), "{text}");

        let first = batch_submit_error(anyhow::anyhow!("boom"), 2, &[], &batch);
        let text = format!("{first:#}");
        assert!(
            text.contains("submit sequence #2 in batch nightly-1"),
            "{text}"
        );
        assert!(!text.contains("before the batch failed"), "{text}");
    }

    #[test]
    fn a_listed_job_names_its_batch_when_grouped() {
        let mut job = job_record();
        assert!(!job_line(&job).contains("batch"), "{}", job_line(&job));
        job.batch = Some(BatchId::parse("review-7").expect("batch"));
        let line = job_line(&job);
        assert!(line.contains("batch review-7"), "{line}");
    }
}
