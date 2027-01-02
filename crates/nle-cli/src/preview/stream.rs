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
#[cfg(feature = "tui")]
use std::time::Instant;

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
    #[cfg(feature = "tui")]
    pub(crate) start: Seconds,
    cancel: Arc<AtomicBool>,
    #[cfg(feature = "tui")]
    failure: Arc<std::sync::Mutex<Option<String>>>,
    worker: Option<JoinHandle<()>>,
    /// The loopback port ffmpeg was told to listen on.
    #[cfg(feature = "tui")]
    port: u16,
    /// When the worker started; the TUI gives it [`wait_secs`] to bind.
    #[cfg(feature = "tui")]
    started: Instant,
}

impl StreamJob {
    pub(crate) fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    #[cfg(feature = "tui")]
    pub(crate) fn failure(&self) -> Option<String> {
        self.failure.lock().ok().and_then(|failure| failure.clone())
    }

    /// Has ffmpeg bound the loopback port? The TUI polls this instead of
    /// blocking Play: a cold graph can take longer than a fixed sleep.
    #[cfg(feature = "tui")]
    pub(crate) fn ready(&self) -> bool {
        port_owned(self.port)
    }

    /// Has the worker had long enough to bind? A still-running ffmpeg is
    /// reported separately from a failed one.
    #[cfg(feature = "tui")]
    pub(crate) fn timed_out(&self) -> bool {
        self.started.elapsed() >= wait_secs()
    }
}

/// How long Play waits for ffmpeg to open the loopback listener. Override with
/// `NILE_STREAM_WAIT_SECS`; a cold, effect-heavy graph can take well over 5 s.
#[cfg(feature = "tui")]
pub(crate) fn wait_secs() -> Duration {
    wait_secs_from(std::env::var("NILE_STREAM_WAIT_SECS").ok().as_deref())
}

fn wait_secs_from(value: Option<&str>) -> Duration {
    Duration::from_secs(
        value
            .and_then(|text| text.trim().parse::<u64>().ok())
            .filter(|secs| *secs > 0)
            .unwrap_or(30),
    )
}

/// A second bind fails with `AddrInUse` exactly when ffmpeg holds the port;
/// probing never consumes the one client connection `listen=1` accepts.
fn port_owned(port: u16) -> bool {
    match TcpListener::bind(("127.0.0.1", port)) {
        Ok(probe) => {
            drop(probe);
            false
        }
        Err(e) => e.kind() == std::io::ErrorKind::AddrInUse,
    }
}

/// The project slice one stream window renders. The sequence audio post is
/// cleared: like a proxy, the window carries plain audio and the continuous
/// master owns normalize/fades.
fn stream_slice(
    project: &Project,
    start: Seconds,
    end: Seconds,
    size: (u32, u32),
) -> Result<Project, PreviewError> {
    // Flatten before clearing the audio post so child settings still match
    // the parent, then slice the flat timeline.
    let flat = proxy::flatten_active(project)?;
    let tracks = proxy::slice_tracks(&flat, start, end)?;
    let mut slice = proxy::without_post(&flat);
    slice.timeline.tracks = tracks;
    slice.video = Some(VideoSettings {
        width: size.0,
        height: size.1,
    });
    Ok(slice)
}

impl Drop for StreamJob {
    fn drop(&mut self) {
        self.cancel();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Keep every transition whole inside `[start, end)`: extending one boundary
/// can enter another overlapping transition on another track, so iterate to a
/// fixed point.
fn snap_stream_bounds(
    project: &Project,
    mut start: Seconds,
    mut end: Seconds,
    total: Seconds,
) -> (Seconds, Seconds) {
    loop {
        let mut changed = false;
        for (blend_start, blend_end) in super::composite::transition_spans(project) {
            if start > blend_start && start < blend_end {
                start = blend_start;
                changed = true;
            }
            if end > blend_start && end < blend_end {
                let next = blend_end.min(total);
                if next != end {
                    end = next;
                    changed = true;
                }
            }
        }
        if !changed {
            return (start, end);
        }
    }
}

/// Start a video+audio MPEG-TS stream from `at`, at most [`STREAM_AHEAD`]
/// seconds or the timeline end. The returned URL is ready for `Mpv::load`.
pub(crate) fn start(project: &Project, at: Seconds) -> Result<StreamJob, PreviewError> {
    let flat = proxy::flatten_active(project)?;
    let project = flat.as_ref();
    let total = project.timeline.end();
    if at < Seconds::from_integer(0) || at >= total {
        return Err(PreviewError::Empty);
    }
    let (start, end) = snap_stream_bounds(
        project,
        at,
        (at + Seconds::from_integer(STREAM_AHEAD)).min(total),
        total,
    );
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

    let (w, h) = proxy::proxy_canvas((video.width, video.height), secs_f64(&total));
    let slice = stream_slice(project, start, end, (w, h))?;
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
        seek: true,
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
    // Return immediately; the TUI polls `ready()` and only then hands the URL
    // to mpv. Blocking Play here froze the whole TUI for the graph's startup.
    Ok(StreamJob {
        url: format!("tcp://127.0.0.1:{port}"),
        #[cfg(feature = "tui")]
        start,
        cancel,
        #[cfg(feature = "tui")]
        failure,
        worker: Some(worker),
        #[cfg(feature = "tui")]
        port,
        #[cfg(feature = "tui")]
        started: Instant::now(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::timeline::{Clip, Segment};
    use nle_core::{VideoSettings, media::RawProbe};
    use std::io::Read;
    use std::net::TcpStream;

    #[test]
    fn the_ready_probe_sees_an_owned_port_without_consuming_it() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(port_owned(port));
        // The probe must leave the listener's one pending connection for mpv.
        let client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let (_server, _) = listener.accept().unwrap();
        drop(client);
    }

    #[test]
    fn the_stream_wait_defaults_to_thirty_seconds_and_honours_the_env() {
        assert_eq!(wait_secs_from(None), Duration::from_secs(30));
        assert_eq!(wait_secs_from(Some("45")), Duration::from_secs(45));
        assert_eq!(wait_secs_from(Some("0")), Duration::from_secs(30));
        assert_eq!(wait_secs_from(Some("nope")), Duration::from_secs(30));
    }

    #[test]
    fn a_stream_slice_clears_the_sequence_audio_post() {
        let mut p = Project::new();
        p.fps = Some(Seconds::from_integer(30));
        p.video = Some(VideoSettings {
            width: 320,
            height: 180,
        });
        p.audio = nle_core::AudioSettings {
            normalize: true,
            fade_in: Seconds::from_integer(1),
            fade_out: Seconds::from_integer(1),
        };
        p.timeline.video_track_mut().unwrap().segments =
            vec![Segment::Gap(nle_core::timeline::Gap {
                duration: Seconds::from_integer(1),
            })];
        let slice = stream_slice(
            &p,
            Seconds::from_integer(0),
            Seconds::from_integer(1),
            (320, 180),
        )
        .unwrap();
        assert_eq!(slice.audio, nle_core::AudioSettings::default());
    }

    #[test]
    fn a_stream_slice_caps_canvas_and_starts_at_the_playhead() {
        let secs = Seconds::from_integer;
        let mut p = Project::new();
        p.fps = Some(secs(30));
        p.video = Some(VideoSettings {
            width: 1920,
            height: 1080,
        });
        let (asset, _) = p
            .add_asset(
                "/media/red.mp4".into(),
                nle_core::testing::Probe::new().audio().build(),
            )
            .unwrap();
        p.timeline.video_track_mut().unwrap().segments =
            vec![Segment::Clip(Clip::new(1, asset, secs(0), secs(4)))];
        let (w, h) = super::proxy::proxy_canvas((1920, 1080), 4.0);
        assert_eq!((w, h), (1280, 720));
        let slice = stream_slice(&p, secs(1), secs(3), (w, h)).unwrap();
        assert_eq!(
            slice.video,
            Some(VideoSettings {
                width: 1280,
                height: 720
            })
        );
        let Segment::Clip(clip) = &slice.timeline.tracks[0].segments[0] else {
            panic!("a sliced clip");
        };
        assert_eq!(clip.asset_in, secs(1));
        assert_eq!(clip.asset_out, secs(3));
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

        // Dropping the job must kill the worker's ffmpeg, or a quit leaves an
        // orphan listening on the port (the craft-wrapped leak).
        drop(job);
        let mut freed = false;
        for _ in 0..100 {
            if !port_owned(port) {
                freed = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(freed, "the dropped stream no longer owns its port");
    }
}

#[test]
fn snap_stream_bounds_keeps_overlapping_transitions_whole() {
    use nle_core::timeline::{Segment, TrackKind, Transition, TransitionKind, TransitionSource};
    let secs = Seconds::from_integer;
    let mut p = Project::new();
    p.fps = Some(secs(30));
    let trans = |id, dur| {
        Segment::Transition(Transition {
            id,
            dur,
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Black,
            b: TransitionSource::Black,
        })
    };
    p.timeline.tracks[0].segments = vec![
        Segment::Gap(nle_core::timeline::Gap {
            duration: Seconds::new(1, 2),
        }),
        trans(1, Seconds::new(3, 2)), // [0.5, 2)
    ];
    let ti = p.timeline.add_track(TrackKind::Video);
    p.timeline.tracks[ti].segments = vec![
        Segment::Gap(nle_core::timeline::Gap { duration: secs(1) }),
        trans(2, secs(2)), // [1, 3)
    ];
    let (start, end) = snap_stream_bounds(&p, Seconds::new(5, 2), secs(4), secs(4));
    assert_eq!(
        (start, end),
        (Seconds::new(1, 2), secs(4)),
        "the start snaps through both overlapping transitions to the earliest edge"
    );
}
