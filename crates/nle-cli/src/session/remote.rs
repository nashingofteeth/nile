use std::io::BufReader;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Instant;

use nle_core::edit::EditError;
use nle_core::{Outcome as ActionOutcome, Project, frame_of, secs_f64};
use nle_protocol::{Client, ClientError, Outcome as WireOutcome};

type RpcClient = Client<BufReader<UnixStream>, UnixStream>;

pub(super) struct RemoteSession {
    pub(super) client: RpcClient,
    pub(super) project: Project,
    pub(super) revision: u64,
    pub(super) depth: u64,
    pub(super) last_poll: Instant,
    /// The connection is gone; stop polling and refuse remote work.
    pub(super) failed: Option<String>,
    /// A playhead save failed but the connection may still be alive (a
    /// poisoned server, for example); surface it on the next save.
    pub(super) save_error: Option<String>,
}

impl RemoteSession {
    pub(super) fn call<T>(
        &mut self,
        call: impl FnOnce(&mut RpcClient) -> Result<T, ClientError>,
    ) -> Result<T, ClientError> {
        if let Some(reason) = &self.failed {
            return Err(ClientError::Io(std::io::Error::other(reason.clone())));
        }
        match call(&mut self.client) {
            Ok(value) => Ok(value),
            Err(error) => {
                if fatal(&error) {
                    self.failed = Some(error.to_string());
                }
                Err(error)
            }
        }
    }

    pub(super) fn take_save_error(&mut self) -> Option<String> {
        self.failed.clone().or_else(|| self.save_error.take())
    }

    #[allow(dead_code)] // TUI attach
    pub(super) fn connect(path: &Path) -> std::io::Result<Option<Self>> {
        let socket = nle_core::state::session_socket_path(path);
        let stream = match UnixStream::connect(&socket) {
            Ok(stream) => stream,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                ) =>
            {
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        let reader = stream.try_clone()?;
        let mut client = Client::new(BufReader::new(reader), stream);
        let hello = client.hello().map_err(client_io)?;
        let project = client.show().map_err(client_io)?;
        Ok(Some(Self {
            client,
            project,
            revision: hello.revision,
            depth: hello.depth,
            last_poll: Instant::now(),
            failed: None,
            save_error: None,
        }))
    }

    pub(super) fn refresh(&mut self) -> std::io::Result<()> {
        let hello = self.call(|client| client.hello()).map_err(client_io)?;
        self.project = self.call(|client| client.show()).map_err(client_io)?;
        self.revision = hello.revision;
        self.depth = hello.depth;
        self.last_poll = Instant::now();
        let _ = self.client.drain_buffered_events();
        Ok(())
    }

    pub(super) fn refresh_after(&mut self, outcome: &WireOutcome) -> std::io::Result<()> {
        self.project = self.call(|client| client.show()).map_err(client_io)?;
        self.revision = outcome.revision;
        self.depth = outcome.depth;
        self.last_poll = Instant::now();
        let _ = self.client.drain_buffered_events();
        Ok(())
    }
}

fn fatal(error: &ClientError) -> bool {
    !matches!(
        error,
        ClientError::Server(_) | ClientError::Encode(_) | ClientError::UnexpectedReply(_)
    )
}

fn client_io(error: ClientError) -> std::io::Error {
    std::io::Error::other(error.to_string())
}

pub(super) fn remote_edit_error(error: ClientError) -> EditError {
    EditError::Remote(error.to_string())
}

pub(super) fn remote_action_outcome(
    outcome: &WireOutcome,
    fps: Option<&nle_core::Seconds>,
) -> Result<ActionOutcome, EditError> {
    Ok(ActionOutcome {
        desc: outcome.desc.clone(),
        changed: outcome.changed,
        playhead: outcome.playhead.map(|at| frame_of(fps, secs_f64(&at))),
    })
}

