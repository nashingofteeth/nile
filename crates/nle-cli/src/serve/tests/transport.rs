use super::super::{FrameDeadline, bind_socket};
use super::*;
use std::io::{self, Read};
use std::thread;
use std::time::Duration;

#[cfg(unix)]
#[test]
fn a_second_bind_refuses_before_recovering_jobs() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("p.json");
    let project = Project::new();
    project.save(&path).expect("save");
    let first = bind_socket(&path).expect("first bind");

    // A leftover `running` record is only touched by `JobQueue::start`;
    // the refused second server must not reach it.
    let store = nle_store::JobStore::at(&path);
    let mut job = store
        .create(
            &project,
            1,
            dir.path().join("running.mp4"),
            nle_core::jobs::JobExport::default(),
        )
        .expect("create");
    job.state = nle_core::JobState::Running;
    store.update(&job).expect("update");

    let error = match bind_socket(&path) {
        Ok(_) => panic!("a second bind must refuse"),
        Err(e) => e,
    };
    assert!(error.to_string().contains("already serving"), "{error}");
    assert_eq!(
        store.get(job.id).unwrap().unwrap().state,
        nle_core::JobState::Running,
        "the failed server did not recover the queue"
    );
    drop(first);
}

#[cfg(unix)]
#[test]
fn bind_socket_makes_the_state_directory_owner_only() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("p.json");
    Project::new().save(&path).expect("save");
    let state_dir = nle_store::state::state_dir(&path);
    // Start permissive so the assertion detects the chmod, not the test
    // umask: a directory left at 0755 would expose the socket during the
    // bind-before-chmod window.
    std::fs::create_dir_all(&state_dir).expect("state dir");
    std::fs::set_permissions(&state_dir, std::fs::Permissions::from_mode(0o755))
        .expect("loosen the state dir");

    let bound = bind_socket(&path).expect("bind");
    let mode = std::fs::metadata(&state_dir)
        .expect("state dir metadata")
        .permissions()
        .mode();
    assert_eq!(
        mode & 0o777,
        0o700,
        "the state directory must be owner-only before the socket is reachable"
    );

    let socket = nle_store::state::session_socket_path(&path);
    let mode = std::fs::metadata(&socket)
        .expect("socket metadata")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600, "the socket stays owner-only");
    drop(bound);
}

/// `FrameDeadline` over a scripted peer: `Block` is a socket read timing
/// out, `Bytes` a short read. Exhausting the script keeps blocking, which
/// is what an idle peer looks like.
#[cfg(unix)]
struct Scripted {
    steps: std::collections::VecDeque<Step>,
}

#[cfg(unix)]
enum Step {
    Block,
    Bytes(&'static [u8]),
}

#[cfg(unix)]
impl Scripted {
    fn new(steps: impl IntoIterator<Item = Step>) -> Self {
        Self {
            steps: steps.into_iter().collect(),
        }
    }
}

#[cfg(unix)]
impl Read for Scripted {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self.steps.pop_front() {
            Some(Step::Bytes(bytes)) => {
                buf[..bytes.len()].copy_from_slice(bytes);
                Ok(bytes.len())
            }
            Some(Step::Block) | None => Err(io::ErrorKind::WouldBlock.into()),
        }
    }
}

/// Twenty polls at 2 ms outlive a 10 ms deadline, yet an idle connection
/// (no frame byte) must never be dropped.
#[cfg(unix)]
#[test]
fn an_idle_connection_never_hits_the_deadline() {
    let mut reader = FrameDeadline::new(
        Scripted::new(
            (0..20)
                .map(|_| Step::Block)
                .chain([Step::Bytes(b"hello\n")]),
        ),
        Duration::from_millis(10),
        Duration::from_millis(2),
    );
    let mut buf = [0u8; 64];
    let read = reader.read(&mut buf).expect("idle is allowed");
    assert_eq!(&buf[..read], b"hello\n");
}

#[cfg(unix)]
#[test]
fn partial_bytes_without_a_newline_time_out() {
    let mut reader = FrameDeadline::new(
        Scripted::new([Step::Bytes(b"{\"id\":1")]),
        Duration::from_millis(20),
        Duration::from_millis(2),
    );
    let mut buf = [0u8; 64];
    let read = reader.read(&mut buf).expect("first chunk");
    assert_eq!(read, 7);
    let error = reader.read(&mut buf).expect_err("half a frame must expire");
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert!(error.to_string().contains("partial frame"), "{error}");
}

/// The newline clears the partial state, so the idle stretch after it is
/// unlimited: a deadline that never reset would fire here.
#[cfg(unix)]
#[test]
fn a_newline_resets_the_partial_deadline() {
    let mut reader = FrameDeadline::new(
        Scripted::new(
            [Step::Bytes(b"{}"), Step::Bytes(b"\n")]
                .into_iter()
                .chain((0..20).map(|_| Step::Block))
                .chain([Step::Bytes(b"next\n")]),
        ),
        Duration::from_millis(10),
        Duration::from_millis(2),
    );
    let mut buf = [0u8; 64];
    assert_eq!(reader.read(&mut buf).expect("first chunk"), 2);
    assert_eq!(reader.read(&mut buf).expect("newline"), 1);
    let read = reader
        .read(&mut buf)
        .expect("idle after a complete line is allowed");
    assert_eq!(&buf[..read], b"next\n");
}

/// A peer that writes one byte just inside the poll interval. Every inner
/// read succeeds, so the `Ok` arm must enforce the deadline itself; only
/// the `WouldBlock` path would never run.
struct Trickle {
    gap: Duration,
}

impl Read for Trickle {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        thread::sleep(self.gap);
        buf[0] = b' ';
        Ok(1)
    }
}

#[test]
fn a_trickle_without_a_newline_still_hits_the_deadline() {
    let mut reader = FrameDeadline::new(
        Trickle {
            gap: Duration::from_millis(2),
        },
        Duration::from_millis(10),
        Duration::from_millis(1),
    );
    let mut buf = [0u8; 64];
    let mut result = Ok(0);
    for _ in 0..200 {
        result = reader.read(&mut buf);
        if result.is_err() {
            break;
        }
    }
    let error = result.expect_err("a trickle cannot postpone the deadline");
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert!(error.to_string().contains("partial frame"), "{error}");
}
