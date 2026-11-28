//! The server-owned render queue.
//!
//! `nile serve` is the single writer, so it also owns the job queue: `submit`
//! writes a durable record + project snapshot, a dispatcher thread runs one job
//! at a time in submission order, and cancellation is a flag the export's
//! ffmpeg poll loop checks. The TUI/CLI never run a job themselves.
//!
//! ## Why a thread and a channel
//!
//! The protocol handler answers requests synchronously, but an export takes
//! minutes. The dispatcher blocks on `wake.recv()` between jobs and on
//! ffmpeg inside one; a submit just writes the record and sends a wake. No
//! async runtime, one worker, and the queue's order is the store's id order.
//!
//! ## Progress and events
//!
//! The export callback updates an in-memory `ActiveJob` and queues a
//! `job.progress` event. Progress is throttled and is **not** persisted on
//! every frame: a restart marks a running job interrupted, so the durable
//! record never needs a half-live progress value. Terminal transitions are
//! persisted before `job.changed` is emitted.
//!
//! ## Cancel and partial output
//!
//! The render writes to a hidden temp file beside `output` and publishes it
//! without replacing an existing file only after ffmpeg exits successfully: a
//! hard link when possible, otherwise a complete hidden copy renamed after a
//! last-moment check. A cancel kills the child on the worker's thread, removes
//! the temp/stage and marks the job `cancelled`, so a cancelled job never
//! leaves a half-written deliverable at the output path.

mod publish;
mod queue;
mod render;
mod startup;

#[allow(unused_imports)]
pub(crate) use queue::{JobQueue, PruneReport, QueueError};

#[allow(unused_imports)]
pub(crate) use render::{JobRunError, JobRunner, export_options, run_export_job, total_frames};


#[cfg(test)]
mod tests;
