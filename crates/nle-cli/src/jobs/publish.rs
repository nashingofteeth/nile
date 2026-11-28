use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::log;

use super::JobRunError;

/// Why a publish did not expose the output.
#[derive(Debug)]
pub(super) enum PublishError {
    /// The caller cancelled during the staged copy.
    Cancelled,
    /// A file operation failed; `AlreadyExists` means the output was claimed.
    Io(std::io::Error),
}

/// How much of the staged copy is copied between cancellation checks.
pub(super) const COPY_CHUNK: usize = 1024 * 1024;

/// Publish a finished temp render without ever replacing a file that is
/// already at `output`.
///
/// A hard link is an atomic no-replace publish: it fails with `AlreadyExists`
/// instead of overwriting, and both names briefly point at one inode until the
/// temp is removed. A filesystem that cannot link across devices (`EXDEV`) or
/// forbids links falls back to [`copy_no_replace`], which builds a complete
/// file at `copy_temp` and only renames it into place after a last-moment
/// existence check, so a crash leaves a sweepable hidden file — never a
/// truncated deliverable.
pub(super) fn publish_no_replace(
    temp: &Path,
    copy_temp: &Path,
    output: &Path,
    cancel: &AtomicBool,
) -> Result<(), PublishError> {
    match std::fs::hard_link(temp, output) {
        Ok(()) => {
            remove_temp(temp);
            Ok(())
        }
        Err(link) if link.kind() == std::io::ErrorKind::AlreadyExists => {
            remove_temp(temp);
            Err(PublishError::Io(link))
        }
        Err(link) => {
            let mut cancelled = || cancel.load(Ordering::Relaxed);
            match copy_no_replace(temp, copy_temp, output, &mut cancelled) {
                // The helper consumed both the stage and the source temp.
                Ok(()) => Ok(()),
                Err(PublishError::Cancelled) => {
                    remove_temp(temp);
                    Err(PublishError::Cancelled)
                }
                Err(PublishError::Io(copy)) => {
                    remove_temp(temp);
                    Err(PublishError::Io(std::io::Error::new(
                        copy.kind(),
                        format!("hard link failed ({link}); copy failed: {copy}"),
                    )))
                }
            }
        }
    }
}

/// The staged-copy fallback for [`publish_no_replace`].
///
/// Copies `temp` into `copy_temp` in bounded chunks (checking `cancelled`
/// between them), syncs it, then checks the final name for an existing entry
/// and renames the complete copy into place. The final path is never created
/// before the bytes are there, so a crash or cancel leaves only the hidden
/// staging file. On success the source temp is consumed too, so the caller
/// never has two complete renders. A concurrent creator between the check and
/// the rename is the residual race: `rename` replaces, and std exposes no
/// no-replace rename.
pub(super) fn copy_no_replace(
    temp: &Path,
    copy_temp: &Path,
    output: &Path,
    cancelled: &mut dyn FnMut() -> bool,
) -> Result<(), PublishError> {
    let mut source = std::fs::File::open(temp).map_err(PublishError::Io)?;
    let mut dest = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(copy_temp)
    {
        Ok(file) => file,
        Err(error) => return Err(PublishError::Io(error)),
    };
    let copied = (|| -> Result<(), PublishError> {
        let mut buffer = vec![0u8; COPY_CHUNK];
        loop {
            if cancelled() {
                return Err(PublishError::Cancelled);
            }
            match source.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => dest.write_all(&buffer[..read]).map_err(PublishError::Io)?,
                Err(error) => return Err(PublishError::Io(error)),
            }
        }
        dest.sync_all().map_err(PublishError::Io)
    })();
    if let Err(error) = copied {
        drop(dest);
        remove_staging(copy_temp);
        return Err(error);
    }
    drop(dest);
    // The rename is the last step: a cancel after the copy still leaves no
    // deliverable, and only a complete staged file reaches the final name.
    if cancelled() {
        remove_staging(copy_temp);
        return Err(PublishError::Cancelled);
    }
    match std::fs::symlink_metadata(output) {
        Ok(_) => {
            remove_staging(copy_temp);
            return Err(PublishError::Io(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!("{} already exists", output.display()),
            )));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            remove_staging(copy_temp);
            return Err(PublishError::Io(error));
        }
    }
    if let Err(error) = std::fs::rename(copy_temp, output) {
        remove_staging(copy_temp);
        return Err(PublishError::Io(error));
    }
    remove_temp(temp);
    Ok(())
}

/// Drop the staging copy on a failed or cancelled publish. A removal failure
/// is left to the startup sweep, which knows the terminal record's path.
fn remove_staging(copy_temp: &Path) {
    if let Err(error) = std::fs::remove_file(copy_temp) {
        log::line(&format!(
            "job queue: could not remove publish stage {}: {error}",
            copy_temp.display()
        ));
    }
}

/// Drop the temp after a publish attempt. A failure here does not undo the
/// deliverable; the record turns terminal and the startup sweep removes the
/// exact temp a terminal record names.
fn remove_temp(temp: &Path) {
    if let Err(error) = std::fs::remove_file(temp) {
        log::line(&format!(
            "job queue: could not remove render temp {}: {error}",
            temp.display()
        ));
    }
}

/// Map a no-replace publish onto the job's failure shape, naming the output
/// and the reason in the terminal record.
pub(super) fn publish_job_output(
    temp: &Path,
    copy_temp: &Path,
    output: &Path,
    cancel: &AtomicBool,
) -> Result<(), JobRunError> {
    match publish_no_replace(temp, copy_temp, output, cancel) {
        Ok(()) => Ok(()),
        Err(PublishError::Cancelled) => Err(JobRunError::Cancelled),
        Err(PublishError::Io(error)) => Err(JobRunError::Failed(format!(
            "publish {}: {error}",
            output.display()
        ))),
    }
}
