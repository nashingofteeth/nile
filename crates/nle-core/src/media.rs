//! Media metadata: the parsed ffprobe report as typed data.
//!
//! These types live in nle-core (pure data, no processes) because the
//! project file embeds them — that way re-importing is free and the
//! media pool never needs to re-probe old files.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::time::{Seconds, parse_rate, parse_time};

/// An ffprobe report, kept as typed data so the project file is self-describing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RawProbe {
    /// Every stream the container reports.
    #[serde(default)]
    pub streams: Vec<RawStream>,
    /// Container-level metadata.
    #[serde(default)]
    pub format: RawFormat,
}

/// Container-level fields from an ffprobe report. Numeric values stay strings
/// because that is what ffprobe emits; callers reparse them into exact types.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RawFormat {
    /// Comma-joined container name(s), e.g. `mov,mp4,m4a,3gp,3g2,mj2`.
    #[serde(default)]
    pub format_name: String,
    /// Seconds as a string ("12.500000") — ffprobe's quirk, we reparse.
    pub duration: Option<String>,
    /// Total size in bytes, as a string.
    pub size: Option<String>,
    /// Overall bit rate (bits/second), as a string.
    pub bit_rate: Option<String>,
    /// Container tags: major_brand, encoder, ... A `BTreeMap` so the
    /// project file is *byte-stable*: a `HashMap`'s iteration order varies
    /// per process, which made identical projects diff against each other
    /// (noisy for humans, and for anything comparing files).
    pub tags: Option<BTreeMap<String, String>>,
}

/// One stream from an ffprobe report. Fields not relevant to the codec stay
/// `None`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RawStream {
    /// Stream index within the container.
    pub index: u32,
    /// "video" | "audio" | "subtitle" | "data"
    pub codec_type: Option<String>,
    /// "h264", "aac", ...
    pub codec_name: Option<String>,
    /// Codec profile, e.g. "High".
    pub profile: Option<String>,
    /// Video width in pixels.
    pub width: Option<u32>,
    /// Video height in pixels.
    pub height: Option<u32>,
    /// Frame rate as a fraction, e.g. "30000/1001".
    pub r_frame_rate: Option<String>,
    /// Pixel format, e.g. "yuv420p".
    pub pix_fmt: Option<String>,
    /// Samples per second as a string ("48000").
    pub sample_rate: Option<String>,
    /// Audio channel count.
    pub channels: Option<u32>,
    /// Audio channel layout, e.g. "stereo".
    pub channel_layout: Option<String>,
    /// Stream bit rate (bits/second) as a string.
    pub bit_rate: Option<String>,
}

impl RawProbe {
    /// The first stream whose `codec_type` equals `kind` ("video"/"audio").
    pub fn stream_of_kind(&self, kind: &str) -> Option<&RawStream> {
        self.streams
            .iter()
            .find(|s| s.codec_type.as_deref() == Some(kind))
    }

    /// The first video stream, if any.
    pub fn video(&self) -> Option<&RawStream> {
        self.stream_of_kind("video")
    }

    /// The first audio stream, if any.
    pub fn audio(&self) -> Option<&RawStream> {
        self.stream_of_kind("audio")
    }

    /// Whether the probe reports a video stream.
    pub fn has_video(&self) -> bool {
        self.video().is_some()
    }

    /// Whether the probe reports an audio stream.
    pub fn has_audio(&self) -> bool {
        self.audio().is_some()
    }

    /// A still image: an image demuxer (`image2`, `png_pipe`, …), so it has
    /// no source timeline.
    pub fn is_image(&self) -> bool {
        matches!(
            self.format.format_name.as_str(),
            "image2"
                | "image2pipe"
                | "png_pipe"
                | "bmp_pipe"
                | "tiff_pipe"
                | "webp_pipe"
                | "jpeg_pipe"
        )
    }

    /// Container duration in exact seconds.
    pub fn duration(&self) -> Option<Seconds> {
        self.format
            .duration
            .as_deref()
            .and_then(|d| parse_time(d).ok())
    }

    /// Frame rate of the first video stream.
    pub fn fps(&self) -> Option<Seconds> {
        self.video()
            .and_then(|v| v.r_frame_rate.as_deref())
            .and_then(parse_rate)
    }

    /// Resolution of the first video stream.
    pub fn size(&self) -> Option<(u32, u32)> {
        self.video().and_then(|v| v.width.zip(v.height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A verbatim `ffprobe -print_format json -show_format -show_streams`
    /// report. Kept as text (not constructed) because the point of these
    /// tests is the *shape* ffprobe emits: string-valued numbers, a
    /// comma-joined `format_name`, stream fields we ignore.
    const REPORT: &str = r#"{
      "streams": [
        {
          "index": 0,
          "codec_name": "h264",
          "codec_type": "video",
          "profile": "High",
          "width": 1920,
          "height": 1080,
          "pix_fmt": "yuv420p",
          "r_frame_rate": "30000/1001",
          "bit_rate": "5000000"
        },
        {
          "index": 1,
          "codec_name": "aac",
          "codec_type": "audio",
          "sample_rate": "48000",
          "channels": 2,
          "channel_layout": "stereo",
          "bit_rate": "128000"
        }
      ],
      "format": {
        "format_name": "mov,mp4,m4a,3gp,3g2,mj2",
        "duration": "12.500000",
        "size": "7812500",
        "bit_rate": "5000000",
        "tags": { "major_brand": "isom", "encoder": "Lavf60.16.100" }
      }
    }"#;

    fn parse(json: &str) -> RawProbe {
        serde_json::from_str(json).expect("ffprobe output should parse")
    }

    #[test]
    fn parses_an_ffprobe_report_into_exact_times() {
        let p = parse(REPORT);
        // ffprobe prints duration as a string; going through `f64` would
        // lose the exactness the whole model depends on.
        assert_eq!(p.duration(), Some(Seconds::new(25, 2)));
        assert_eq!(p.fps(), Some(Seconds::new(30000, 1001)));
        assert_eq!(p.size(), Some((1920, 1080)));
        assert!(p.has_video() && p.has_audio());
        assert_eq!(p.video().unwrap().codec_name.as_deref(), Some("h264"));
        assert_eq!(p.audio().unwrap().channels, Some(2));
        assert!(
            p.stream_of_kind("subtitle").is_none(),
            "no subtitle stream in this file"
        );
    }

    #[test]
    fn unknown_fields_are_ignored_so_a_newer_ffprobe_still_works() {
        let p = parse(r#"{"streams":[],"format":{"duration":"1","programs":[]}}"#);
        assert_eq!(p.duration(), Some(Seconds::from_integer(1)));
    }

    #[test]
    fn an_empty_report_has_nothing_not_a_panic() {
        let p = parse("{}");
        assert_eq!(p.duration(), None);
        assert_eq!(p.fps(), None);
        assert_eq!(p.size(), None);
        assert!(!p.has_video() && !p.has_audio());
    }

    #[test]
    fn a_missing_or_na_duration_is_none() {
        assert_eq!(parse(r#"{"format":{}}"#).duration(), None);
        // `-show_format` on a live/streaming source prints N/A.
        assert_eq!(parse(r#"{"format":{"duration":"N/A"}}"#).duration(), None);
        assert_eq!(parse(r#"{"format":{"duration":""}}"#).duration(), None);
    }

    #[test]
    fn a_zero_or_missing_rate_is_not_a_frame_rate() {
        // ffprobe reports 0/0 for a still image or a stream with no frames.
        assert_eq!(
            parse(r#"{"streams":[{"index":0,"codec_type":"video","r_frame_rate":"0/0"}]}"#).fps(),
            None
        );
        assert_eq!(
            parse(r#"{"streams":[{"index":0,"codec_type":"video"}]}"#).fps(),
            None
        );
    }

    #[test]
    fn size_needs_both_dimensions() {
        let p = parse(r#"{"streams":[{"index":0,"codec_type":"video","width":640}]}"#);
        assert_eq!(p.size(), None);
    }

    #[test]
    fn tag_order_in_the_input_does_not_change_the_output() {
        // The struct uses a BTreeMap precisely so two probes carrying the
        // same tags serialize byte-identically; a HashMap would make
        // `nile.json` diff against itself run to run.
        let one = parse(r#"{"format":{"tags":{"encoder":"x","major_brand":"isom"}}}"#);
        let two = parse(r#"{"format":{"tags":{"major_brand":"isom","encoder":"x"}}}"#);
        assert_eq!(one, two);
        assert_eq!(
            serde_json::to_string(&one).unwrap(),
            serde_json::to_string(&two).unwrap()
        );
    }

    #[test]
    fn a_probe_round_trips_through_the_project_file() {
        let p = parse(REPORT);
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<RawProbe>(&json).unwrap(), p);
    }
}
