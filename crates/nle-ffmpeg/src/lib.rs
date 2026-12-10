//! nle-ffmpeg: everything that talks to ffmpeg/ffprobe.
//!
//! The rule here: this crate knows *media* (codecs, processes, devices)
//! but nothing about commands or timelines beyond what it's handed.
//! nle-core knows timelines but never touches a process.

#![warn(missing_docs)]

pub mod detect;
pub mod graph;
pub mod paths;
pub mod probe;
pub mod sampling;
pub mod trim;

pub use detect::{DetectError, DetectOptions, Detection, detect};
pub use graph::{
    AudioCodec, CompileError, ExportError, ExportPlan, ExportSpec, audio_post_filter,
    audio_post_filter_with_gain, compile_audio_only, compile_export, compile_export_with_gain,
    compile_export_with_quality, export, export_audio_quiet, export_quiet, export_quiet_progress,
    export_quiet_progress_cancel, export_range_quiet, measure_normalize_gain, still_quiet,
};
pub use paths::{local_path_arg, local_path_arg_os};
// Media types live in core; re-exported here for callers that treat
// this crate as the media facade.
pub use nle_core::media::{RawFormat, RawProbe, RawStream};
pub use probe::{ProbeError, frame_count, keyframes, max_pts_gap, probe};
pub use sampling::{
    AudioSample, AudioSpec, FrameMode, FrameSample, FrameSpec, SampleCache, SampleError,
};
pub use trim::{Encoder, FfmpegError, TrimError, TrimSpec, hardware_encoder, trim};
