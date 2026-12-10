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
use std::time::{Duration, Instant};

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
    /// Timeline time mpv's stream position 0 maps to (after transition snap).
    pub(crate) start: Seconds,
    cancel: Arc<AtomicBool>,
    failure: Arc<std::sync::Mutex<Option<String>>>,
    worker: Option<JoinHandle<()>>,
}

impl StreamJob {
    pub(crate) fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub(crate) fn failure(&self) -> Option<String> {
        self.failure.lock().ok().and_then(|failure| failure.clone())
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
    let mut start = at;
    let mut end = (at + Seconds::from_integer(STREAM_AHEAD)).min(total);
    // `slice_tracks` requires a transition to stay whole. A playhead inside
    // one snaps back to the blend start; the caller moves the model there.
    for (blend_start, blend_end) in super::composite::transition_spans(project) {
        if start > blend_start && start < blend_end {
            start = blend_start;
        }
        if end > blend_start && end < blend_end {
            end = blend_end.min(total);
        }
    }
    if end <= start {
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

    let tracks = proxy::slice_tracks(project, start, end);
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
        gain_db: None,
        preview: true,
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let failure = Arc::new(std::sync::Mutex::new(None));
    let worker_cancel = Arc::clone(&cancel);
    let worker_failure = Arc::clone(&failure);
    let worker = thread::spawn(move || {
        let mut report = |_| {};
        let first = export_quiet_progress_cancel(&slice, &spec, &mut report, &worker_cancel);
        if first.is_err() && !worker_cancel.load(Ordering::Relaxed) {
            let mut cpu = spec;
            cpu.encoder = nle_ffmpeg::Encoder::Cpu;
            if let Err(e) = export_quiet_progress_cancel(&slice, &cpu, &mut report, &worker_cancel)
                && !worker_cancel.load(Ordering::Relaxed)
                && let Ok(mut slot) = worker_failure.lock()
            {
                *slot = Some(e.to_string());
            }
        }
    });
    // Let ffmpeg open its listener before mpv connects. A fixed sleep loses
    // the race on a cold, effect-heavy window; probe the port until ffmpeg
    // owns it, and surface an early export failure instead of handing mpv a
    // URL that will fail with "loading failed".
    wait_for_listener(port, &failure)?;
    Ok(StreamJob {
        url: format!("tcp://127.0.0.1:{port}"),
        start,
        cancel,
        failure,
        worker: Some(worker),
    })
}

/// Wait until the worker's ffmpeg is listening on `port`. A second bind fails
/// with `AddrInUse` exactly when ffmpeg holds the port; probing never consumes
/// the one client connection `listen=1` accepts.
fn wait_for_listener(
    port: u16,
    failure: &std::sync::Mutex<Option<String>>,
) -> Result<(), PreviewError> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(slot) = failure.lock()
            && let Some(reason) = slot.as_ref()
        {
            return Err(PreviewError::Stream(reason.clone()));
        }
        match TcpListener::bind(("127.0.0.1", port)) {
            Ok(probe) => drop(probe),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => return Ok(()),
            Err(_) => {}
        }
        if Instant::now() >= deadline {
            return Err(PreviewError::Stream(
                "the preview stream did not open its loopback listener within 5 s".into(),
            ));
        }
        thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::timeline::{Clip, Segment};
    use nle_core::{VideoSettings, media::RawProbe};
    use std::io::Read;
    use std::net::TcpStream;

    #[test]
    fn wait_for_listener_sees_an_owned_port_without_consuming_it() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let failure = std::sync::Mutex::new(None);
        wait_for_listener(port, &failure).unwrap();
        // The probe must leave the listener's one pending connection for mpv.
        let client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let (_server, _) = listener.accept().unwrap();
        drop(client);
    }

    #[test]
    fn a_started_stream_accepts_and_emits_mpegts() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("clip.mp4");
        let status = std::process::Command::new("ffmpeg")
            .args([
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=30",
                "-t",
                "1",
                "-pix_fmt",
                "yuv420p",
                media.to_str().unwrap(),
            ])
            .status()
            .expect("ffmpeg");
        assert!(status.success(), "generate fixture");

        let mut project = Project::new();
        project.fps = Some(Seconds::from_integer(30));
        project.video = Some(VideoSettings {
            width: 320,
            height: 180,
        });
        let probe: RawProbe = nle_ffmpeg::probe(&media).unwrap();
        let (asset, _) = project.add_asset(media, probe).unwrap();
        project.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
            1,
            asset,
            Seconds::from_integer(0),
            Seconds::from_integer(1),
        ))];

        let job = start(&project, Seconds::from_integer(0)).unwrap();
        let port: u16 = job
            .url
            .trim_start_matches("tcp://127.0.0.1:")
            .parse()
            .unwrap();
        let mut stream = None;
        for _ in 0..40 {
            if let Ok(s) = TcpStream::connect(("127.0.0.1", port)) {
                stream = Some(s);
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let mut stream = stream.expect("stream listener accepted");
        let mut bytes = [0u8; 188];
        stream.read_exact(&mut bytes).expect("a TS packet");
        assert_eq!(bytes[0], 0x47, "MPEG-TS sync byte");
    }
}
