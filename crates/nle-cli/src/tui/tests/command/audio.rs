use super::*;
use nle_core::Project;
use nle_protocol::{Call, Handler, Hello, Reply, RpcError, Server};
use std::io::BufReader;
use std::os::unix::net::UnixListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn a_refused_audio_command_leaves_the_stored_playhead_unchanged() {
    let path = temp_project_path("audio-refused-playhead");
    asset_project().save(&path).unwrap();
    let mut p = asset_project();
    p.active_sequence_mut().audio.fade_in = Seconds::from_integer(-1);
    let mut app = App::new(p, path.clone());
    let stored_before = app.project.playhead;
    let live_before = 2.51;
    app.playhead = live_before;

    let msg = cmd(&mut app, "sequence audio --normalize");
    assert!(msg.contains("audio failed:"), "{msg}");
    assert!(msg.contains("non-negative"), "{msg}");
    assert_eq!(
        app.project.playhead, stored_before,
        "a refused command leaves the stored cursor unchanged"
    );
    assert_eq!(app.playhead, live_before, "the live cursor is unchanged");
    assert!(
        !app.project.audio.normalize,
        "the refused audio rolled back"
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
}

struct RefusingAudio {
    project: Project,
    playhead_calls: Arc<AtomicUsize>,
}

impl Handler for RefusingAudio {
    fn handle(&mut self, call: &Call) -> Result<Reply, RpcError> {
        match call {
            Call::Hello => Ok(Reply::Hello(Hello::new(4, 0, 1))),
            Call::ProjectShow => Ok(Reply::Project(self.project.clone())),
            Call::SequenceAudio { .. } => Err(RpcError::invalid_params("refused audio")),
            Call::PlayheadSet { .. } => {
                self.playhead_calls.fetch_add(1, Ordering::SeqCst);
                Err(RpcError::invalid_params("unexpected playhead move"))
            }
            other => Err(RpcError::method_not_found(other.method())),
        }
    }
}

#[test]
fn a_refused_remote_audio_command_leaves_the_stored_playhead_unchanged() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("t.json");
    asset_project().save(&path).unwrap();
    let socket = nle_store::state::session_socket_path(&path);
    std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
    let listener = UnixListener::bind(&socket).unwrap();
    let playhead_calls = Arc::new(AtomicUsize::new(0));
    let server_calls = playhead_calls.clone();
    let serve = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let reader = stream.try_clone().unwrap();
        let mut server = Server::new(
            BufReader::new(reader),
            stream,
            RefusingAudio {
                project: asset_project(),
                playhead_calls: server_calls,
            },
        );
        let _ = server.serve();
    });

    let mut app = App::with_session(Session::open(&path).expect("remote session"));
    assert!(app.project.is_remote());
    let stored_before = app.project.playhead;
    let live_before = 2.0;
    app.playhead = live_before;
    let msg = cmd(&mut app, "sequence audio --normalize");
    assert!(msg.contains("audio failed:"), "{msg}");
    assert!(msg.contains("refused audio"), "{msg}");
    assert_eq!(
        app.project.playhead, stored_before,
        "the cached remote cursor is unchanged"
    );
    assert_eq!(app.playhead, live_before, "the live cursor is unchanged");
    assert_eq!(
        playhead_calls.load(Ordering::SeqCst),
        0,
        "no playhead.set RPC is sent before the audio succeeds"
    );
    drop(app);
    let _ = serve.join();
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}
