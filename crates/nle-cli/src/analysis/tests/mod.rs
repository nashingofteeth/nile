//! Unit tests for the analysis sidecar, split by the family under test.
//!
//! The internals under test are imported here; each child reaches them and
//! the module vocabulary through `use super::*`.

use super::*;

use std::io::Cursor;
use std::time::{Duration, SystemTime};

use super::host::{is_stage_name, plain_file_name, require_audio_result, require_result_shape};
use super::sidecar::{
    AnalyzeRequest, FrameRequest, InputRefOwned, LimitsIn, RequestIn, TaskIn, analyze_request,
    parse_control, require_absolute,
};
use super::tasks::{audio_level, audio_windows, detect_subject_boxes, mean_luma};
use super::wire::{read_line_limited, wire_request, wire_task};

mod analyzer;
mod cache;
mod product;
mod protocol;
mod tasks;
