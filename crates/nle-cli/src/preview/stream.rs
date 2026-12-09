//! Playback-only MPEG-TS stream into mpv.
//!
//! A proxy file must finish encoding before mpv can play it. On a cold,
//! effect-heavy window that is the remaining wait, so Play can instead start a
//! `tcp://127.0.0.1` MPEG-TS stream at the playhead. Loopback only: nile has no
//! external network code. The cache and EDL stay the seek path; a seek or pause
//! cancels this stream and loads the cached EDL immediately.

use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use nle_core::time::secs_f64;
use nle_core::{Project, Seconds, VideoSettings};
use nle_ffmpeg::{AudioCodec, ExportSpec, export_quiet_progress_cancel};

use super::PreviewError;
use crate::proxy;

/// How much timeline a single Play streams before the monitor stops. A
/// shorter window starts sooner and a seek starts a new one.
const STREAM_AHEAD: i64 = 60;

pub(crate) struct StreamJob {
    pub(crate) url: String,
    cancel: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl StreamJob {
    pub(crate) fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Drop for StreamJob {
    fn drop(&mut self) {
        self.cancel();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Start a video+audio MPEG-TS stream from `at`, at most [`STREAM_AHEAD`]
/// seconds or the timeline end. The returned URL is ready for `Mpv::load`.
pub(crate) fn start(project: &Project, at: Seconds) -> Result<StreamJob, PreviewError> {
    let total = project.timeline.end();
    if at < Seconds::from_integer(0) || at >= total {
        return Err(PreviewError::Empty);
    }
    let end = (at + Seconds::from_integer(STREAM_AHEAD)).min(total);
    if end <= at {
        return Err(PreviewError::Empty);
    }
    project.fps.ok_or(PreviewError::NoFps)?;
    let video = project.video.as_ref().ok_or(PreviewError::NoSize)?;
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| PreviewError::Stream(format!("bind loopback stream: {e}")))?;
    let port = listener
        .local_addr()
        .map_err(|e| PreviewError::Stream(e.to_string()))?
        .port();
    drop(listener);

    let tracks = proxy::slice_tracks(project, at, end);
    let (w, h) = proxy::proxy_canvas((video.width, video.height), secs_f64(&total));
    let mut slice = project.clone();
    slice.timeline.tracks = tracks;
    slice.video = Some(VideoSettings {
        width: w,
        height: h,
    });
    let output = PathBuf::from(format!("tcp://127.0.0.1:{port}?listen=1"));
    let spec = ExportSpec {
        output,
        encoder: nle_ffmpeg::hardware_encoder(),
        crf: 18,
        preset: "ultrafast".into(),
        bitrate: "8M".into(),
        audio: AudioCodec::Aac,
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancel);
    let worker = thread::spawn(move || {
        let mut report = |_| {};
        if export_quiet_progress_cancel(&slice, &spec, &mut report, &worker_cancel).is_err()
            && !worker_cancel.load(Ordering::Relaxed)
        {
            let mut cpu = spec;
            cpu.encoder = nle_ffmpeg::Encoder::Cpu;
            let _ = export_quiet_progress_cancel(&slice, &cpu, &mut report, &worker_cancel);
        }
    });
    // Let ffmpeg open its listener before mpv connects. The local process is
    // already starting; this is the one unavoidable startup handshake.
    thread::sleep(Duration::from_millis(200));
    Ok(StreamJob {
        url: format!("tcp://127.0.0.1:{port}"),
        cancel,
        worker: Some(worker),
    })
}
