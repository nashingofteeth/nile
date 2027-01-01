//! A socket peer that stops reading replies must not wedge its connection.

mod common;

use common::{P, Sandbox};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct ChildGuard(Option<Child>);
impl ChildGuard {
    fn kill(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.kill();
    }
}

#[cfg(unix)]
#[test]
fn socket_backpressure_does_not_wedge_a_connection() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let socket = nle_store::state::session_socket_path(&sandbox.file(P));
    let spawn = || {
        Command::new(env!("CARGO_BIN_EXE_nile"))
            .current_dir(sandbox.path())
            .args(["--project", P, "serve"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn nile serve")
    };
    let connect = |deadline: Instant| loop {
        match UnixStream::connect(&socket) {
            Ok(stream) => break stream,
            Err(_) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => panic!("connect {}: {e}", socket.display()),
        }
    };

    let mut guard = ChildGuard(Some(spawn()));
    // Set the timeout before the server can close the stalled connection:
    // macOS rejects `setsockopt(SO_RCVTIMEO)` with EINVAL once the socket has
    // been shut down by the peer.
    let mut read_side = connect(Instant::now() + Duration::from_secs(5));
    read_side
        .set_read_timeout(Some(Duration::from_millis(500)))
        .expect("set read timeout on the stalled connection");
    let mut writer = read_side.try_clone().expect("clone socket");
    // Send far more than the writer queue and kernel buffer, never reading.
    std::thread::spawn(move || {
        for id in 0..5000u64 {
            let request = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"hello\"}}\n");
            if writer.write_all(request.as_bytes()).is_err() {
                return;
            }
        }
        std::thread::sleep(Duration::from_secs(20));
    });
    // Let the blocked writer hit the socket write timeout and close.
    std::thread::sleep(Duration::from_millis(3200));
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut buf = [0u8; 8192];
    let mut closed = false;
    loop {
        match read_side.read(&mut buf) {
            Ok(0) => {
                closed = true;
                break;
            }
            Ok(_) => {
                if Instant::now() >= deadline {
                    break;
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                if Instant::now() >= deadline {
                    break;
                }
            }
            Err(_) => {
                closed = true;
                break;
            }
        }
    }
    assert!(
        closed,
        "a stalled socket reader is closed instead of wedging"
    );

    // The server still accepts and serves another connection.
    let mut fresh = connect(Instant::now() + Duration::from_secs(3));
    fresh
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    fresh
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"hello\"}\n")
        .unwrap();
    let mut reply = Vec::new();
    let mut chunk = [0u8; 1024];
    while !reply.contains(&b'\n') {
        let n = fresh.read(&mut chunk).expect("fresh connection reply");
        assert!(n > 0, "fresh connection closed");
        reply.extend_from_slice(&chunk[..n]);
    }
    assert!(
        String::from_utf8_lossy(&reply).contains("\"result\""),
        "{}",
        String::from_utf8_lossy(&reply)
    );
    guard.kill();
}
