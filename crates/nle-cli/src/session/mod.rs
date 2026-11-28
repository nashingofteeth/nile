//! The application session: a document, its yank register, and its files.
//!
//! A session is either **direct** — a `Document` plus the sidecars — or
//! **remote** — a protocol client with a cached project when `nile serve`
//! owns the project socket. The TUI uses [`Session::open`] to pick; the CLI
//! and tests use [`Session::load`] for the file-backed path.
//!
//! The media-frame playhead policy lives in [`playhead`] and is shared by the
//! TUI and `nile serve`.

pub mod playhead;

mod edit;
mod jobs;
mod remote;
mod sequence;
mod state;

use remote::RemoteSession;

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use nle_core::edit::{Actor, EditError, Histories, History};
use nle_core::{
    Document, Project, ProjectError, Register, load_register, register_path,
};
use nle_protocol::ClientError;

/// A session file or remote failure. Project-loader errors pass through
/// unchanged; sidecar/register problems are I/O; protocol failures are
/// `Remote`.
#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error(transparent)]
    Project(#[from] ProjectError),
    #[error(transparent)]
    Edit(#[from] EditError),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("protocol: {0}")]
    Remote(String),
}

impl From<ClientError> for SessionError {
    fn from(error: ClientError) -> Self {
        Self::Remote(error.to_string())
    }
}

enum Backend {
    Direct {
        document: Document,
        register: Option<Register>,
    },
    Remote(RemoteSession),
}


/// A session file's identity as last read or written. Atomic saves rename a
/// fresh temp into place, so the inode changes even when the filesystem's
/// mtime granularity is coarser than the write. Mirrors the TUI's `Seen` so a
/// file writer cannot be mistaken for our own save.
#[derive(Debug, Clone, Copy, PartialEq)]
struct FileStamp {
    mtime: Option<SystemTime>,
    len: u64,
    ino: u64,
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    let ino = {
        use std::os::unix::fs::MetadataExt;
        meta.ino()
    };
    #[cfg(not(unix))]
    let ino = 0;
    Some(FileStamp {
        mtime: meta.modified().ok(),
        len: meta.len(),
        ino,
    })
}

/// A loaded project plus the state that travels with it across commands.
pub struct Session {
    backend: Backend,
    path: PathBuf,
    /// The register sidecar as we last read/wrote it; a different stamp is a
    /// file writer's yank and must not be clobbered by our next save.
    register_stamp: Option<FileStamp>,
}

impl Session {
    /// Load the file-backed project, its history sidecar and register.
    pub fn load(path: &Path) -> Result<Self, SessionError> {
        let project = Project::load(path)?;
        let histories = Histories::load_project(path).unwrap_or_default();
        Ok(Self::from_histories(project, histories, path.to_path_buf()))
    }

    /// Open the live server when its socket accepts; otherwise load the file.
    /// A non-connection error (permissions, broken protocol) is reported
    /// rather than silently falling back to a second writer.
    #[allow(dead_code)] // TUI startup
    pub fn open(path: &Path) -> Result<Self, SessionError> {
        match RemoteSession::connect(path) {
            Ok(Some(remote)) => Ok(Self {
                backend: Backend::Remote(remote),
                path: path.to_path_buf(),
                register_stamp: None,
            }),
            Ok(None) => Self::load(path),
            Err(e) => Err(SessionError::Io(e)),
        }
    }

    /// Adopt a project and its per-sequence histories (the TUI), and read the
    /// shared register beside `path`.
    pub fn from_histories(project: Project, histories: Histories, path: PathBuf) -> Self {
        let register = load_register(&path);
        // Read the stamp *after* `load_register`, which may copy a legacy
        // sidecar into the state directory: that migration is ours, not a
        // foreign write.
        let register_stamp = file_stamp(&register_path(&path));
        Self {
            backend: Backend::Direct {
                document: Document::with_histories(project, histories),
                register,
            },
            path,
            register_stamp,
        }
    }

    /// Adopt a single stack for the active sequence (tests, scratch dumps).
    #[allow(dead_code)] // TUI tests/dump
    pub fn from_history(project: Project, history: History, path: PathBuf) -> Self {
        let active = project.active_id();
        Self::from_histories(project, Histories::from_history(active, history), path)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    #[allow(dead_code)] // TUI attach
    pub fn is_remote(&self) -> bool {
        matches!(self.backend, Backend::Remote(_))
    }

    pub fn project(&self) -> &Project {
        match &self.backend {
            Backend::Direct { document, .. } => document.project(),
            Backend::Remote(remote) => &remote.project,
        }
    }

    pub fn revision(&self) -> u64 {
        match &self.backend {
            Backend::Direct { document, .. } => document.revision(),
            Backend::Remote(remote) => remote.revision,
        }
    }

    pub fn depth(&self) -> usize {
        match &self.backend {
            Backend::Direct { document, .. } => document.depth(),
            Backend::Remote(remote) => remote.depth as usize,
        }
    }

    pub fn set_actor(&mut self, actor: Actor) {
        if let Backend::Direct { document, .. } = &mut self.backend {
            document.set_actor(actor);
        }
    }

    /// The direct document, for process-bound commands (`:add` probes a file
    /// and records the pool insertion). Remote sessions do not expose one.
    #[allow(dead_code)] // TUI :add
    pub fn document_mut(&mut self) -> Option<&mut Document> {
        match &mut self.backend {
            Backend::Direct { document, .. } => Some(document),
            Backend::Remote(_) => None,
        }
    }
}

impl Deref for Session {
    type Target = Project;

    fn deref(&self) -> &Project {
        self.project()
    }
}

#[cfg(test)]
mod remote_tests {
    use super::*;
    use nle_core::{Action, AudioSettings, Seconds};
    use nle_core::timeline::{Clip, Gap, Segment};
    use nle_protocol::Server;
    use std::io::BufReader;
    use std::os::unix::net::UnixListener;

    fn seeded() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("p.json");
        let mut project = Project::new();
        project.fps = Some(nle_core::Seconds::from_integer(30));
        project.timeline.video_track_mut().unwrap().segments = vec![Segment::Gap(Gap {
            duration: nle_core::Seconds::from_integer(2),
        })];
        project.save(&path).expect("seed project");
        (dir, path)
    }

    fn project_with_clip() -> Project {
        let mut project = Project::new();
        project.fps = Some(nle_core::Seconds::from_integer(30));
        let (asset, _) = project
            .add_asset(
                "/media/red.mp4".into(),
                nle_core::media::RawProbe::default(),
            )
            .expect("asset");
        project.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
            asset,
            asset,
            nle_core::Seconds::from_integer(0),
            nle_core::Seconds::from_integer(2),
        ))];
        project
    }

    #[test]
    fn load_save_round_trip() {
        let (_dir, path) = seeded();
        let mut session = Session::load(&path).expect("load");
        assert_eq!(
            session.project().fps,
            Some(nle_core::Seconds::from_integer(30)),
            "the project loads"
        );
        session.set_playhead(1.0);
        session.persist().expect("save");
        let again = Session::load(&path).expect("reload");
        assert_eq!(again.project().playhead, nle_core::Seconds::from_integer(1));
    }

    // The server is the single writer, but a one-shot CLI command is still
    // file-based: a `nile yank` between load and save must survive `save_if`.
    #[test]
    fn save_if_does_not_clobber_a_foreign_register() {
        let (_dir, path) = seeded();
        let project = Project::load(&path).expect("load");
        let ours = Register::of(
            &project,
            Segment::Gap(Gap {
                duration: nle_core::Seconds::from_integer(1),
            }),
        );
        let foreign = Register::of(
            &project,
            Segment::Gap(Gap {
                duration: nle_core::Seconds::from_integer(2),
            }),
        );
        nle_core::save_register(&path, Some(&ours)).expect("seed register");
        let mut session = Session::load(&path).expect("load");
        assert_eq!(session.register(), Some(&ours));

        // A file writer replaces the register after we loaded.
        nle_core::save_register(&path, Some(&foreign)).expect("foreign yank");
        session.set_register(Some(ours.clone()));
        session.save_if(true, true).expect("save");

        assert_eq!(
            nle_core::load_register(&path),
            Some(foreign.clone()),
            "the shell's register survived"
        );
        assert_eq!(session.register(), Some(&foreign), "and was adopted");

        // The stamp is re-baselined, so the next save writes again.
        session.set_register(Some(ours.clone()));
        session.save_if(true, true).expect("save");
        assert_eq!(nle_core::load_register(&path), Some(ours));
    }

    #[test]
    fn preview_does_not_touch_the_live_document_or_file() {
        let (_dir, path) = seeded();
        let mut session = Session::load(&path).expect("load");
        let before = session.project().clone();
        let preview = session
            .preview(
                &Action::TrackAdd {
                    kind: nle_core::TrackKind::Audio,
                },
                0.0,
            )
            .expect("preview");
        assert!(preview.outcome.changed, "the preview reports the change");
        assert_eq!(session.project(), &before, "the live project is untouched");
        let reloaded = Session::load(&path).expect("reload");
        assert_eq!(
            reloaded.project(),
            &before,
            "the preview did not save the project"
        );
    }

    #[test]
    fn a_remote_session_round_trips_actions_and_sequences() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.json");
        let project = project_with_clip();
        project.save(&path).unwrap();
        let socket = nle_core::state::session_socket_path(&path);
        std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
        let listener = UnixListener::bind(&socket).unwrap();
        let direct = Session::from_history(project, History::default(), path.clone());
        let queue_path = path.clone();
        let serve = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let reader = stream.try_clone().unwrap();
            let handler = crate::serve::ServeHandler {
                session: direct,
                events: Vec::new(),
                poisoned: None,
                jobs: crate::jobs::JobQueue::start(&queue_path).unwrap(),
            };
            let mut server = Server::new(BufReader::new(reader), stream, handler);
            server.serve().unwrap();
        });

        let mut session = Session::open(&path).unwrap();
        assert!(session.is_remote());
        assert_eq!(session.depth(), 0);

        let outcome = session
            .apply_action(&Action::Split { track: 0, at: 1.0 }, 0.0)
            .unwrap();
        assert!(outcome.changed);
        assert_eq!(session.depth(), 1);
        assert_eq!(
            session
                .project()
                .timeline
                .video_track()
                .unwrap()
                .segments
                .len(),
            2
        );

        session.set_playhead(0.5);
        assert_eq!(session.project().playhead, nle_core::Seconds::new(1, 2));

        let second = session.add_sequence("Second", None, None).unwrap();
        session.select_sequence(second).unwrap();
        assert_eq!(session.project().active_id(), second);
        session.select_sequence(1).unwrap();
        assert_eq!(session.project().active_id(), 1);

        // Audio post goes over `sequence.audio`, then refreshes the cache so
        // the client sees the server's canonical settings and undo depth.
        let audio = AudioSettings {
            normalize: true,
            fade_in: Seconds::new(1, 2),
            fade_out: Seconds::from_integer(1),
        };
        let desc = session.set_audio(audio).unwrap();
        assert!(desc.contains("normalize on"), "{desc}");
        assert_eq!(session.project().active_sequence().audio, audio);
        assert_eq!(session.depth(), 2);

        session.apply_action(&Action::Undo, 0.0).unwrap();
        assert_eq!(
            session.project().active_sequence().audio,
            AudioSettings::default(),
            "the audio setting is one undo step"
        );
        assert_eq!(session.depth(), 1);

        session.apply_action(&Action::Undo, 0.0).unwrap();
        assert_eq!(session.depth(), 0);
        assert_eq!(
            session
                .project()
                .timeline
                .video_track()
                .unwrap()
                .segments
                .len(),
            1
        );

        // A lost/poisoned server latches: polling goes quiet and the next
        // save reports the reason instead of silently succeeding.
        if let Backend::Remote(remote) = &mut session.backend {
            remote.failed = Some("gone".into());
        }
        assert!(
            !session.poll_remote().unwrap(),
            "a dead server stops polling"
        );
        assert!(
            session.save_project().is_err(),
            "the failure reaches the save"
        );

        drop(session);
        serve.join().unwrap();
        let _ = std::fs::remove_file(&socket);
    }
}
