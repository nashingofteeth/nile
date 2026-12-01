//! The NDJSON wire: request/response shapes and bounded line IO.

use super::host::rational;
use super::*;

#[derive(Debug, Serialize)]
pub(super) struct Hello<'a> {
    pub(super) id: u64,
    pub(super) method: &'a str,
    pub(super) protocol: u32,
}

#[derive(Debug, Serialize)]
pub(super) struct Analyze<'a> {
    pub(super) id: u64,
    pub(super) method: &'a str,
    pub(super) input: InputRef<'a>,
    pub(super) request: RequestRef<'a>,
    pub(super) task: TaskRef<'a>,
    pub(super) stage: &'a str,
    pub(super) limits: Limits,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum TaskRef<'a> {
    MeanLuma,
    SubjectBoxes {
        labels: &'a [String],
        floor_milli: u32,
    },
    AudioLevels {
        window_samples: u64,
    },
    /// An analyzer-defined task: the advertised name, opaque params and the
    /// host-normalized audio window (audio input only).
    External {
        task: &'a str,
        params: &'a serde_json::Value,
        #[serde(skip_serializing_if = "Option::is_none")]
        window_samples: Option<u64>,
    },
}

pub(super) fn wire_task(task: &Task) -> TaskRef<'_> {
    match task {
        Task::MeanLuma => TaskRef::MeanLuma,
        Task::SubjectBoxes {
            labels,
            floor_milli,
        } => TaskRef::SubjectBoxes {
            labels,
            floor_milli: *floor_milli,
        },
        Task::AudioLevels { window_samples } => TaskRef::AudioLevels {
            window_samples: *window_samples,
        },
        Task::External {
            name,
            params,
            window_samples,
        } => TaskRef::External {
            task: name,
            params,
            window_samples: *window_samples,
        },
    }
}

/// The window on the wire, tagged by mode. A grid carries its own clock; an
/// index request carries the source rate and frame numbers, so the analyzer
/// can derive the same times the sampler recorded; an audio request names the
/// source window and the packed rate/channels.
#[derive(Debug, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub(super) enum RequestRef<'a> {
    Grid {
        start: String,
        duration: String,
        fps: String,
        width: u32,
        height: u32,
    },
    Indices {
        rate: String,
        indices: &'a [u64],
        width: u32,
        height: u32,
    },
    Audio {
        start: String,
        duration: String,
        sample_rate: u32,
        channels: u16,
    },
}

pub(super) fn wire_request(request: SampleRequest<'_>) -> RequestRef<'_> {
    match request {
        SampleRequest::Frames(spec) => match &spec.mode {
            FrameMode::Grid {
                start,
                duration,
                fps,
            } => RequestRef::Grid {
                start: rational(start),
                duration: rational(duration),
                fps: rational(fps),
                width: spec.width,
                height: spec.height,
            },
            FrameMode::Indices { rate, indices } => RequestRef::Indices {
                rate: rational(rate),
                indices,
                width: spec.width,
                height: spec.height,
            },
        },
        SampleRequest::Audio(spec) => RequestRef::Audio {
            start: rational(&spec.start),
            duration: rational(&spec.duration),
            sample_rate: spec.sample_rate,
            channels: spec.channels,
        },
    }
}

#[derive(Debug, Serialize)]
pub(super) struct InputRef<'a> {
    pub(super) kind: &'a str,
    pub(super) sample: &'a str,
    pub(super) data: &'a str,
    pub(super) meta: &'a str,
}

#[derive(Debug, Serialize)]
pub(super) struct Limits {
    pub(super) max_product_bytes: u64,
}

#[derive(Debug, Serialize)]
pub(super) struct Shutdown<'a> {
    pub(super) id: u64,
    pub(super) method: &'a str,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Response {
    id: u64,
    #[serde(default)]
    ok: Option<serde_json::Value>,
    #[serde(default)]
    error: Option<ErrorBody>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ErrorBody {
    code: String,
    message: String,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HelloOk {
    pub(super) protocol: u32,
    pub(super) analyzer: AnalyzerInfo,
    pub(super) tasks: Vec<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AnalyzeOk {
    pub(super) hash: String,
    pub(super) stage: String,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ShutdownOk {
    pub(super) shutdown: bool,
}

pub(super) fn read_response<R: BufRead>(reader: &mut R) -> Result<Response, SidecarError> {
    let Some(line) = read_line_limited(reader, MAX_CONTROL_LINE)? else {
        return Err(SidecarError::Protocol(
            "analyzer closed its stdout before replying".to_string(),
        ));
    };
    serde_json::from_slice(&line).map_err(|error| {
        SidecarError::Protocol(format!(
            "reply is not one JSON object: {error}; line: {}",
            String::from_utf8_lossy(&line)
        ))
    })
}

pub(super) fn expect_ok<T: DeserializeOwned>(
    response: Response,
    expected_id: u64,
) -> Result<T, SidecarError> {
    if response.id != expected_id {
        return Err(SidecarError::Protocol(format!(
            "reply id {} (expected {expected_id})",
            response.id
        )));
    }
    match (response.ok, response.error) {
        (Some(value), None) => serde_json::from_value(value)
            .map_err(|error| SidecarError::Protocol(format!("reply body: {error}"))),
        (None, Some(error)) => {
            let code = ErrorCode::parse(&error.code).ok_or_else(|| {
                SidecarError::Protocol(format!("unknown error code {:?}", error.code))
            })?;
            Err(SidecarError::Analyzer {
                code,
                message: error.message,
            })
        }
        _ => Err(SidecarError::Protocol(
            "reply must carry exactly one of ok/error".to_string(),
        )),
    }
}

pub(super) fn write_control<W: Write, T: Serialize>(
    writer: &mut W,
    value: &T,
) -> Result<(), SidecarError> {
    let mut bytes = serde_json::to_vec(value)
        .map_err(|error| SidecarError::Protocol(format!("encode a control line: {error}")))?;
    if bytes.len() > MAX_CONTROL_LINE {
        return Err(SidecarError::OversizedLine {
            bytes: bytes.len(),
            limit: MAX_CONTROL_LINE,
        });
    }
    bytes.push(b'\n');
    writer.write_all(&bytes)?;
    writer.flush()?;
    Ok(())
}

pub(super) fn write_ok<W: Write, T: Serialize>(
    writer: &mut W,
    id: u64,
    body: &T,
) -> Result<(), SidecarError> {
    #[derive(Serialize)]
    struct OkLine<'a, T> {
        id: u64,
        ok: &'a T,
    }
    write_control(writer, &OkLine { id, ok: body })
}

pub(super) fn write_error<W: Write>(
    writer: &mut W,
    id: u64,
    error: &SidecarError,
) -> Result<(), SidecarError> {
    #[derive(Serialize)]
    struct ErrorLine<'a> {
        id: u64,
        error: ErrorOut<'a>,
    }
    #[derive(Serialize)]
    struct ErrorOut<'a> {
        code: &'a str,
        message: String,
    }
    write_control(
        writer,
        &ErrorLine {
            id,
            error: ErrorOut {
                code: error.code().as_str(),
                message: error.to_string(),
            },
        },
    )
}

/// Read one newline-terminated line without ever holding more than `limit`
/// bytes of it. Returns `None` at EOF with no bytes pending.
pub(super) fn read_line_limited<R: BufRead>(
    reader: &mut R,
    limit: usize,
) -> Result<Option<Vec<u8>>, SidecarError> {
    let mut line = Vec::new();
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            if line.is_empty() {
                return Ok(None);
            }
            break;
        }
        if let Some(newline) = available.iter().position(|byte| *byte == b'\n') {
            line.extend_from_slice(&available[..newline]);
            reader.consume(newline + 1);
            if line.len() > limit {
                return Err(SidecarError::OversizedLine {
                    bytes: line.len(),
                    limit,
                });
            }
            break;
        }
        let len = available.len();
        line.extend_from_slice(available);
        reader.consume(len);
        if line.len() > limit {
            return Err(SidecarError::OversizedLine {
                bytes: line.len(),
                limit,
            });
        }
    }
    while line.last() == Some(&b'\r') {
        line.pop();
    }
    Ok(Some(line))
}
