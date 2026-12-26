//! Shared test fixtures for the workspace.
//!
//! Feature-gated (`testing`) so cross-crate tests can build the same project
//! and probe shapes without copying them. The normal build does not see this
//! module; `#[cfg(test)]` keeps the in-crate unit tests working.
//!
//! Keep these builders dumb: they set up data, never assertions. A test that
//! needs a distinguishing case (two assets, two clips) still builds it.

use std::path::PathBuf;

use crate::media::{RawFormat, RawProbe, RawStream};
use crate::project::{Project, VideoSettings};
use crate::time::{Seconds, parse_rate};
use crate::timeline::{Clip, Gap, Segment};

/// A fluent `RawProbe` builder: video 320×240 @ 30/1, h264, mp4, no duration.
///
/// `audio()` adds the stereo 48 kHz stream; `size`/`rate`/`pix_fmt` adjust the
/// video stream. `build` returns the plain data the model stores.
#[derive(Debug, Clone)]
pub struct Probe {
    probe: RawProbe,
}

impl Default for Probe {
    fn default() -> Self {
        Self {
            probe: RawProbe {
                streams: vec![RawStream {
                    index: 0,
                    codec_type: Some("video".into()),
                    codec_name: Some("h264".into()),
                    width: Some(320),
                    height: Some(240),
                    r_frame_rate: Some("30/1".into()),
                    ..Default::default()
                }],
                format: RawFormat {
                    format_name: "mp4".into(),
                    ..Default::default()
                },
            },
        }
    }
}

impl Probe {
    /// A fresh video-only probe.
    pub fn new() -> Self {
        Self::default()
    }

    /// Container duration in ffprobe's string form (`"10"`, `"1.5"`).
    pub fn duration(mut self, seconds: impl Into<String>) -> Self {
        self.probe.format.duration = Some(seconds.into());
        self
    }

    /// Video dimensions.
    pub fn size(mut self, width: u32, height: u32) -> Self {
        if let Some(video) = self.probe.streams.first_mut() {
            video.width = Some(width);
            video.height = Some(height);
        }
        self
    }

    /// Video frame rate as a rational string (`"30000/1001"`).
    pub fn rate(mut self, rate: &str) -> Self {
        if let Some(video) = self.probe.streams.first_mut() {
            video.r_frame_rate = Some(rate.into());
        }
        self
    }

    /// Video pixel format (`"yuv420p"`).
    pub fn pix_fmt(mut self, pix_fmt: &str) -> Self {
        if let Some(video) = self.probe.streams.first_mut() {
            video.pix_fmt = Some(pix_fmt.into());
        }
        self
    }

    /// Add the 48 kHz stereo AAC stream (idempotent).
    pub fn audio(mut self) -> Self {
        if self.probe.audio().is_none() {
            let index = self.probe.streams.len() as u32;
            self.probe.streams.push(RawStream {
                index,
                codec_type: Some("audio".into()),
                codec_name: Some("aac".into()),
                sample_rate: Some("48000".into()),
                channels: Some(2),
                ..Default::default()
            });
        }
        self
    }

    /// Mark the audio stream as `stereo` (implies `audio()`).
    pub fn stereo_layout(mut self) -> Self {
        self = self.audio();
        if let Some(audio) = self
            .probe
            .streams
            .iter_mut()
            .find(|s| s.codec_type.as_deref() == Some("audio"))
        {
            audio.channel_layout = Some("stereo".into());
        }
        self
    }

    /// Container name (`"m4a"`, `"wav"`).
    pub fn format(mut self, format_name: &str) -> Self {
        self.probe.format.format_name = format_name.into();
        self
    }

    /// Drop the video stream and keep one 48 kHz stereo AAC stream.
    pub fn audio_only(mut self) -> Self {
        self.probe.streams.clear();
        self.probe.streams.push(RawStream {
            index: 0,
            codec_type: Some("audio".into()),
            codec_name: Some("aac".into()),
            sample_rate: Some("48000".into()),
            channels: Some(2),
            ..Default::default()
        });
        self
    }

    /// Drop every stream: a probe that could not read the file.
    pub fn bare(mut self) -> Self {
        self.probe.streams.clear();
        self
    }

    /// Replace the audio stream's codec name (`"pcm"`, `"opus"`).
    pub fn audio_codec(mut self, codec_name: &str) -> Self {
        self = self.audio();
        if let Some(audio) = self
            .probe
            .streams
            .iter_mut()
            .find(|s| s.codec_type.as_deref() == Some("audio"))
        {
            audio.codec_name = Some(codec_name.into());
        }
        self
    }

    /// Set the audio sample rate (`"48000"`).
    pub fn sample_rate(mut self, rate: &str) -> Self {
        self = self.audio();
        if let Some(audio) = self
            .probe
            .streams
            .iter_mut()
            .find(|s| s.codec_type.as_deref() == Some("audio"))
        {
            audio.sample_rate = Some(rate.into());
        }
        self
    }

    /// Set the audio channel count.
    pub fn channels(mut self, channels: u32) -> Self {
        self = self.audio();
        if let Some(audio) = self
            .probe
            .streams
            .iter_mut()
            .find(|s| s.codec_type.as_deref() == Some("audio"))
        {
            audio.channels = Some(channels);
        }
        self
    }

    /// Drop the audio sample rate/channels, as an unreadable probe would.
    /// A no-op when there is no audio stream.
    pub fn audio_unknown_shape(mut self) -> Self {
        if let Some(audio) = self
            .probe
            .streams
            .iter_mut()
            .find(|s| s.codec_type.as_deref() == Some("audio"))
        {
            audio.sample_rate = None;
            audio.channels = None;
        }
        self
    }

    /// The finished report.
    pub fn build(self) -> RawProbe {
        self.probe
    }
}

/// A video-only probe with a duration.
pub fn probe_video(duration: &str) -> RawProbe {
    Probe::new().duration(duration).build()
}

/// The common “file with both streams” probe.
pub fn probe_report(duration: &str) -> RawProbe {
    Probe::new().duration(duration).audio().build()
}

/// A 30 fps 320×240 project with one empty video track.
#[derive(Debug, Clone)]
pub struct TestProject {
    project: Project,
}

impl Default for TestProject {
    fn default() -> Self {
        Self::new()
    }
}

impl TestProject {
    /// A fresh 30 fps 320×240 project.
    pub fn new() -> Self {
        let mut project = Project::new();
        project.fps = Some(Seconds::new(30, 1));
        project.video = Some(VideoSettings {
            width: 320,
            height: 240,
        });
        Self { project }
    }
    /// Replace the frame rate (`"30000/1001"`, `"24"`).
    pub fn with_fps(mut self, rate: &str) -> Self {
        let rate = if rate.contains('/') {
            rate.to_string()
        } else {
            format!("{rate}/1")
        };
        self.project.fps = Some(parse_rate(&rate).expect("test fps"));
        self
    }

    /// Replace the canvas size.
    pub fn with_canvas(mut self, width: u32, height: u32) -> Self {
        self.project.video = Some(VideoSettings { width, height });
        self
    }

    /// Add an asset and return its id.
    pub fn add_media(&mut self, path: &str, probe: RawProbe) -> u32 {
        self.project
            .add_asset(PathBuf::from(path), probe)
            .expect("test asset")
            .0
    }

    /// Add the common both-streams asset and return its id.
    pub fn add_media_secs(&mut self, path: &str, duration: &str) -> u32 {
        self.add_media(path, probe_report(duration))
    }

    /// Add a video-only asset and return its id.
    pub fn add_media_video(&mut self, path: &str, duration: &str) -> u32 {
        self.add_media(path, probe_video(duration))
    }

    /// The project under construction.
    pub fn project(&self) -> &Project {
        &self.project
    }

    /// The project under construction, mutably.
    pub fn project_mut(&mut self) -> &mut Project {
        &mut self.project
    }

    /// Finish the fixture.
    pub fn into_project(self) -> Project {
        self.project
    }
}

impl std::ops::Deref for TestProject {
    type Target = Project;

    fn deref(&self) -> &Project {
        &self.project
    }
}

impl std::ops::DerefMut for TestProject {
    fn deref_mut(&mut self) -> &mut Project {
        &mut self.project
    }
}

/// A clip segment at whole-second source marks.
pub fn clip(id: u32, asset: u32, asset_in: i64, asset_out: i64) -> Segment {
    clip_at(
        id,
        asset,
        Seconds::from_integer(asset_in),
        Seconds::from_integer(asset_out),
    )
}

/// A clip segment at exact source marks.
pub fn clip_at(id: u32, asset: u32, asset_in: Seconds, asset_out: Seconds) -> Segment {
    Segment::Clip(Clip {
        id,
        asset,
        asset_in,
        asset_out,
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })
}

/// A gap segment at a whole-second length.
pub fn gap(secs: i64) -> Segment {
    Segment::Gap(Gap {
        duration: Seconds::from_integer(secs),
    })
}

/// Compare the model but not the monotonic revision/manual-edit counters.
pub fn without_revision(project: &Project) -> Project {
    let mut project = project.clone();
    project.revision = 0;
    for sequence in &mut project.sequences {
        sequence.manual_edits = 0;
    }
    project
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_setters_create_the_stream_they_address() {
        let probe = Probe::new().sample_rate("96000").channels(6).build();
        let audio = probe.audio().expect("audio stream");
        assert_eq!(audio.sample_rate.as_deref(), Some("96000"));
        assert_eq!(audio.channels, Some(6));
    }

    #[test]
    fn bare_drops_every_stream() {
        assert!(Probe::new().duration("1").bare().build().streams.is_empty());
    }
}
