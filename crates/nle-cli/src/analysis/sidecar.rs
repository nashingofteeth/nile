//! The hidden analyzer child: NDJSON control loop and request parsing.

use super::tasks::{audio_result, frame_result, is_hex16, require_absolute};
use super::wire::{read_line_limited, write_error, write_ok};
use super::*;

// ------------------------------------------------------- analyzer (child)

/// Run the hidden `analysis-analyzer` subcommand: read NDJSON requests from
/// stdin, answer one line each on stdout, and write a product into the host's
/// staging directory.
///
/// `external_tasks` names analyzer-defined capabilities this child should
/// advertise and answer with the deterministic echo double. It exists for the
/// process-boundary tests (a real task is an external executable); the host
/// never passes it, so the shipped child advertises only its typed tasks.
pub(crate) fn run_analyzer(external_tasks: &[String]) -> Result<(), SidecarError> {
    let stdin = std::io::stdin();
    let mut input = BufReader::new(stdin.lock());
    let stdout = std::io::stdout();
    let mut output = BufWriter::new(stdout.lock());

    let mut hello_seen = false;
    let mut last_id = 0_u64;
    let mut tasks: Vec<&str> = vec!["mean_luma", "subject_boxes", "audio_levels"];
    tasks.extend(external_tasks.iter().map(String::as_str));
    while let Some(line) = read_line_limited(&mut input, MAX_CONTROL_LINE)? {
        let control = match parse_control(&line) {
            Ok(control) => control,
            Err(error) => {
                write_error(&mut output, error.id, &error.error)?;
                // Before the handshake there is no protocol to continue. After
                // it, one bad line is answered and the next may be fine.
                if !hello_seen {
                    return Ok(());
                }
                continue;
            }
        };
        let id = control.id();
        if id <= last_id {
            write_error(
                &mut output,
                id,
                &SidecarError::BadRequest(format!("id {id} is not increasing after {last_id}")),
            )?;
            continue;
        }
        last_id = id;

        match control {
            Control::Hello { id, protocol } => {
                if hello_seen {
                    write_error(
                        &mut output,
                        id,
                        &SidecarError::BadRequest("hello was already exchanged".to_string()),
                    )?;
                    continue;
                }
                if protocol != PROTOCOL {
                    write_error(
                        &mut output,
                        id,
                        &SidecarError::Unsupported(format!(
                            "protocol {protocol} (this analyzer speaks {PROTOCOL})"
                        )),
                    )?;
                    return Ok(());
                }
                write_ok(
                    &mut output,
                    id,
                    &serde_json::json!({
                        "protocol": PROTOCOL,
                        "analyzer": { "name": BUILTIN_NAME, "version": BUILTIN_VERSION },
                        "tasks": tasks,
                    }),
                )?;
                hello_seen = true;
            }
            Control::Analyze { id, request } => {
                if !hello_seen {
                    write_error(
                        &mut output,
                        id,
                        &SidecarError::BadRequest("analyze before hello".to_string()),
                    )?;
                    continue;
                }
                match analyze_request(&request) {
                    Ok(product) => {
                        write_ok(
                            &mut output,
                            id,
                            &serde_json::json!({
                                "hash": product.hash(),
                                "stage": PRODUCT_FILE,
                            }),
                        )?;
                    }
                    Err(error) => write_error(&mut output, id, &error)?,
                }
            }
            Control::Shutdown { id } => {
                if !hello_seen {
                    write_error(
                        &mut output,
                        id,
                        &SidecarError::BadRequest("shutdown before hello".to_string()),
                    )?;
                    continue;
                }
                write_ok(&mut output, id, &serde_json::json!({ "shutdown": true }))?;
                return Ok(());
            }
        }
    }
    Ok(())
}

/// A control message, already parsed and method-checked.
#[derive(Debug)]
pub(super) enum Control {
    Hello {
        id: u64,
        protocol: u32,
    },
    Analyze {
        id: u64,
        request: Box<AnalyzeRequest>,
    },
    Shutdown {
        id: u64,
    },
}

impl Control {
    fn id(&self) -> u64 {
        match self {
            Control::Hello { id, .. } | Control::Analyze { id, .. } | Control::Shutdown { id } => {
                *id
            }
        }
    }
}

#[derive(Debug)]
pub(super) struct RequestError {
    pub(super) id: u64,
    pub(super) error: SidecarError,
}

pub(super) fn parse_control(line: &[u8]) -> Result<Control, RequestError> {
    let value: serde_json::Value = serde_json::from_slice(line).map_err(|error| RequestError {
        id: 0,
        error: SidecarError::BadRequest(format!("line is not JSON: {error}")),
    })?;
    let id = value
        .get("id")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    let method = value
        .get("method")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| RequestError {
            id,
            error: SidecarError::BadRequest("missing method".to_string()),
        })?;
    if id == 0 {
        return Err(RequestError {
            id,
            error: SidecarError::BadRequest("id must be positive".to_string()),
        });
    }
    match method {
        "hello" => serde_json::from_value::<HelloRequest>(value)
            .map(|request| Control::Hello {
                id,
                protocol: request.protocol,
            })
            .map_err(|error| RequestError {
                id,
                error: SidecarError::BadRequest(format!("hello: {error}")),
            }),
        "analyze" => serde_json::from_value::<AnalyzeRequest>(value)
            .map(|request| Control::Analyze {
                id,
                request: Box::new(request),
            })
            .map_err(|error| RequestError {
                id,
                error: SidecarError::BadRequest(format!("analyze: {error}")),
            }),
        "shutdown" => serde_json::from_value::<ShutdownRequest>(value)
            .map(|_| Control::Shutdown { id })
            .map_err(|error| RequestError {
                id,
                error: SidecarError::BadRequest(format!("shutdown: {error}")),
            }),
        other => Err(RequestError {
            id,
            error: SidecarError::BadRequest(format!("unknown method {other:?}")),
        }),
    }
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct HelloRequest {
    #[serde(rename = "id")]
    _id: u64,
    #[serde(rename = "method")]
    _method: String,
    protocol: u32,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ShutdownRequest {
    #[serde(rename = "id")]
    _id: u64,
    #[serde(rename = "method")]
    _method: String,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AnalyzeRequest {
    #[serde(rename = "id")]
    pub(super) _id: u64,
    #[serde(rename = "method")]
    pub(super) _method: String,
    pub(super) input: InputRefOwned,
    pub(super) request: RequestIn,
    pub(super) task: TaskIn,
    pub(super) stage: String,
    pub(super) limits: LimitsIn,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TaskIn {
    pub(super) kind: String,
    #[serde(default)]
    pub(super) labels: Option<Vec<String>>,
    #[serde(default)]
    pub(super) floor_milli: Option<u32>,
    #[serde(default)]
    pub(super) window_samples: Option<u64>,
    /// The analyzer-defined task name (`kind: "external"`).
    #[serde(default)]
    pub(super) task: Option<String>,
    /// Opaque parameters for an external task.
    #[serde(default)]
    pub(super) params: Option<serde_json::Value>,
}

impl TaskIn {
    pub(super) fn parse(&self) -> Result<Task, SidecarError> {
        match self.kind.as_str() {
            "mean_luma" => {
                if self.labels.is_some()
                    || self.floor_milli.is_some()
                    || self.window_samples.is_some()
                {
                    return Err(SidecarError::BadRequest(
                        "mean_luma does not take labels/floor_milli/window_samples".to_string(),
                    ));
                }
                self.only_typed()?;
                Ok(Task::MeanLuma)
            }
            "subject_boxes" => {
                if self.window_samples.is_some() {
                    return Err(SidecarError::BadRequest(
                        "subject_boxes does not take window_samples".to_string(),
                    ));
                }
                self.only_typed()?;
                let mut labels = self.labels.clone().ok_or_else(|| {
                    SidecarError::BadRequest("subject_boxes needs labels".to_string())
                })?;
                labels.retain(|label| !label.trim().is_empty());
                labels.sort();
                labels.dedup();
                if labels.is_empty() {
                    return Err(SidecarError::BadRequest(
                        "subject_boxes names no labels".to_string(),
                    ));
                }
                let floor_milli = self.floor_milli.unwrap_or(0);
                if floor_milli > 1000 {
                    return Err(SidecarError::BadRequest(format!(
                        "floor_milli {floor_milli} is outside 0..=1000"
                    )));
                }
                Ok(Task::SubjectBoxes {
                    labels,
                    floor_milli,
                })
            }
            "audio_levels" => {
                if self.labels.is_some() || self.floor_milli.is_some() {
                    return Err(SidecarError::BadRequest(
                        "audio_levels does not take labels/floor_milli".to_string(),
                    ));
                }
                self.only_typed()?;
                let window_samples = self.window_samples.ok_or_else(|| {
                    SidecarError::BadRequest("audio_levels needs window_samples".to_string())
                })?;
                if window_samples == 0 {
                    return Err(SidecarError::BadRequest(
                        "audio_levels needs a positive window_samples".to_string(),
                    ));
                }
                Ok(Task::AudioLevels { window_samples })
            }
            "external" => {
                if self.labels.is_some() || self.floor_milli.is_some() {
                    return Err(SidecarError::BadRequest(
                        "external does not take labels/floor_milli".to_string(),
                    ));
                }
                if self.window_samples == Some(0) {
                    return Err(SidecarError::BadRequest(
                        "external needs a positive window_samples".to_string(),
                    ));
                }
                let name = self
                    .task
                    .as_deref()
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .ok_or_else(|| {
                        SidecarError::BadRequest("external needs a task name".to_string())
                    })?
                    .to_string();
                Ok(Task::External {
                    name,
                    // Absent params mean an empty object: an external task
                    // always receives one JSON value, never a missing key.
                    params: self.params.clone().unwrap_or_else(|| serde_json::json!({})),
                    window_samples: self.window_samples,
                })
            }
            other => Err(SidecarError::Unsupported(format!(
                "task {other:?} (this analyzer knows mean_luma, subject_boxes, audio_levels and external)"
            ))),
        }
    }

    /// A typed task carries no external task name or params; refuse the pair
    /// rather than silently ignoring a field the request meant.
    fn only_typed(&self) -> Result<(), SidecarError> {
        if self.task.is_some() || self.params.is_some() {
            return Err(SidecarError::BadRequest(
                "a typed task does not take task/params".to_string(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct InputRefOwned {
    pub(super) kind: String,
    pub(super) sample: String,
    pub(super) data: String,
    pub(super) meta: String,
}

/// The wire DTO: stringly and permissive so the tag can be read first. The
/// typed [`Request`] is what the rest of the analyzer sees, so a mode cannot
/// carry fields it does not use.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RequestIn {
    pub(super) mode: String,
    #[serde(default)]
    pub(super) start: Option<String>,
    #[serde(default)]
    pub(super) duration: Option<String>,
    #[serde(default)]
    pub(super) fps: Option<String>,
    #[serde(default)]
    pub(super) rate: Option<String>,
    #[serde(default)]
    pub(super) indices: Option<Vec<u64>>,
    #[serde(default)]
    pub(super) width: Option<u32>,
    #[serde(default)]
    pub(super) height: Option<u32>,
    #[serde(default)]
    pub(super) sample_rate: Option<u32>,
    #[serde(default)]
    pub(super) channels: Option<u16>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LimitsIn {
    pub(super) max_product_bytes: u64,
}

#[derive(Debug)]
enum Request {
    Frames(FrameRequest),
    Audio(AudioRequest),
}

impl Request {
    pub(super) fn parse(input_kind: &str, request: &RequestIn) -> Result<Self, SidecarError> {
        match (input_kind, request.mode.as_str()) {
            ("frames", "grid" | "indices") => Ok(Request::Frames(FrameRequest::parse(request)?)),
            ("audio", "audio") => Ok(Request::Audio(AudioRequest::parse(request)?)),
            ("frames", mode) => Err(SidecarError::BadRequest(format!(
                "a frame sample cannot carry mode {mode:?}"
            ))),
            ("audio", mode) => Err(SidecarError::BadRequest(format!(
                "an audio sample cannot carry mode {mode:?}"
            ))),
            (kind, _) => Err(SidecarError::Unsupported(format!(
                "sample kind {kind:?} (this analyzer reads frames or audio)"
            ))),
        }
    }
}

#[derive(Debug)]
pub(super) struct FrameRequest {
    pub(super) mode: FrameMode,
    pub(super) width: u32,
    pub(super) height: u32,
}

impl FrameRequest {
    pub(super) fn parse(request: &RequestIn) -> Result<Self, SidecarError> {
        if request.sample_rate.is_some() || request.channels.is_some() {
            return Err(SidecarError::BadRequest(
                "a frame request must not carry sample_rate/channels".to_string(),
            ));
        }
        let mode = match request.mode.as_str() {
            "grid" => {
                if request.rate.is_some() || request.indices.is_some() {
                    return Err(SidecarError::BadRequest(
                        "a grid request must not carry rate/indices".to_string(),
                    ));
                }
                let mode = FrameMode::Grid {
                    start: parse_rational(required(&request.start, "start")?, "start")?,
                    duration: parse_rational(required(&request.duration, "duration")?, "duration")?,
                    fps: parse_rational(required(&request.fps, "fps")?, "fps")?,
                };
                mode.validate()
                    .map_err(|error| SidecarError::BadRequest(error.to_string()))?;
                mode
            }
            "indices" => {
                if request.start.is_some() || request.duration.is_some() || request.fps.is_some() {
                    return Err(SidecarError::BadRequest(
                        "an index request derives its window from rate/indices".to_string(),
                    ));
                }
                let indices = request.indices.clone().ok_or_else(|| {
                    SidecarError::BadRequest("indices is required for an index request".to_string())
                })?;
                let mode = FrameMode::Indices {
                    rate: parse_rational(required(&request.rate, "rate")?, "rate")?,
                    indices,
                };
                mode.validate()
                    .map_err(|error| SidecarError::BadRequest(error.to_string()))?;
                mode
            }
            other => {
                return Err(SidecarError::Unsupported(format!(
                    "mode {other:?} (this analyzer samples a grid or exact source indices)"
                )));
            }
        };
        let width = request.width.ok_or_else(|| {
            SidecarError::BadRequest(
                "width and height are required for a frame request".to_string(),
            )
        })?;
        let height = request.height.ok_or_else(|| {
            SidecarError::BadRequest(
                "width and height are required for a frame request".to_string(),
            )
        })?;
        if width == 0 || height == 0 {
            return Err(SidecarError::BadRequest(
                "width and height must be non-zero".to_string(),
            ));
        }
        Ok(Self {
            mode,
            width,
            height,
        })
    }
}

/// The audio request: the source window and the packed rate/channels. The
/// analyzer cross-checks all four against the sample metadata; window length
/// is the task's, because it changes the result, not the payload.
#[derive(Debug)]
pub(super) struct AudioRequest {
    pub(super) start: Seconds,
    pub(super) duration: Seconds,
    pub(super) sample_rate: u32,
    pub(super) channels: u16,
}

impl AudioRequest {
    pub(super) fn parse(request: &RequestIn) -> Result<Self, SidecarError> {
        if request.fps.is_some()
            || request.rate.is_some()
            || request.indices.is_some()
            || request.width.is_some()
            || request.height.is_some()
        {
            return Err(SidecarError::BadRequest(
                "an audio request carries start/duration/sample_rate/channels only".to_string(),
            ));
        }
        let start = parse_rational(required(&request.start, "start")?, "start")?;
        let duration = parse_rational(required(&request.duration, "duration")?, "duration")?;
        let sample_rate = request
            .sample_rate
            .ok_or_else(|| SidecarError::BadRequest("sample_rate is required".to_string()))?;
        let channels = request
            .channels
            .ok_or_else(|| SidecarError::BadRequest("channels is required".to_string()))?;
        let parsed = Self {
            start,
            duration,
            sample_rate,
            channels,
        };
        parsed.validate()?;
        Ok(parsed)
    }

    fn validate(&self) -> Result<(), SidecarError> {
        if self.start < Seconds::from_integer(0) {
            return Err(SidecarError::BadRequest(
                "start must not be negative".to_string(),
            ));
        }
        if self.duration <= Seconds::from_integer(0) {
            return Err(SidecarError::BadRequest(
                "duration must be positive".to_string(),
            ));
        }
        if self.sample_rate == 0 {
            return Err(SidecarError::BadRequest(
                "sample_rate must be non-zero".to_string(),
            ));
        }
        if self.channels == 0 {
            return Err(SidecarError::BadRequest(
                "channels must be non-zero".to_string(),
            ));
        }
        if self.sample_count() == 0 {
            return Err(SidecarError::BadRequest(
                "the window is shorter than one audio sample".to_string(),
            ));
        }
        Ok(())
    }

    /// The sample count the request allows, from the shared exact floor.
    pub(super) fn sample_count(&self) -> u64 {
        samples_in(self.duration, self.sample_rate)
    }
}

fn required<'a>(value: &'a Option<String>, what: &str) -> Result<&'a str, SidecarError> {
    value
        .as_deref()
        .ok_or_else(|| SidecarError::BadRequest(format!("{what} is required for this mode")))
}

fn parse_rational(value: &str, what: &str) -> Result<Seconds, SidecarError> {
    let Some((numerator, denominator)) = value.split_once('/') else {
        return Err(SidecarError::BadRequest(format!(
            "{what} must be a rational like \"30000/1001\", got {value:?}"
        )));
    };
    let numerator: i64 = numerator
        .parse()
        .map_err(|_| SidecarError::BadRequest(format!("{what} numerator: {value:?}")))?;
    let denominator: i64 = denominator
        .parse()
        .map_err(|_| SidecarError::BadRequest(format!("{what} denominator: {value:?}")))?;
    if denominator == 0 {
        return Err(SidecarError::BadRequest(format!(
            "{what} denominator is zero"
        )));
    }
    Ok(Seconds::new(numerator, denominator))
}

pub(super) fn analyze_request(request: &AnalyzeRequest) -> Result<AnalysisProduct, SidecarError> {
    if !is_hex16(&request.input.sample) {
        return Err(SidecarError::BadRequest(
            "sample is not a 16-hex key".to_string(),
        ));
    }
    let meta_path = require_absolute(&request.input.meta, "meta")?;
    let data_path = require_absolute(&request.input.data, "data")?;
    let stage = require_absolute(&request.stage, "stage")?;
    let requested = Request::parse(&request.input.kind, &request.request)?;
    let task = request.task.parse()?;

    // Metadata first: it is authoritative for shape, the request is the
    // window. A disagreement is corrupt input, not a shorter sample.
    let meta_bytes = std::fs::read(&meta_path)?;
    let meta: SampleMeta = serde_json::from_slice(&meta_bytes)
        .map_err(|error| SidecarError::CorruptInput(format!("metadata: {error}")))?;
    if meta.version != SAMPLE_VERSION {
        return Err(SidecarError::CorruptInput(format!(
            "sample version {} (this analyzer reads {SAMPLE_VERSION})",
            meta.version
        )));
    }
    if meta.key != request.input.sample {
        return Err(SidecarError::CorruptInput(format!(
            "metadata names {} but the request names {}",
            meta.key, request.input.sample
        )));
    }
    if meta.bytes > MAX_SAMPLE_BYTES {
        return Err(SidecarError::CorruptInput(format!(
            "the sample is {} bytes (limit {MAX_SAMPLE_BYTES})",
            meta.bytes
        )));
    }

    let result = match &requested {
        Request::Frames(frames) => frame_result(&meta, &data_path, frames, &task)?,
        Request::Audio(audio) => audio_result(&meta, &data_path, audio, &task)?,
    };
    let product = AnalysisProduct {
        version: nle_core::analysis::PRODUCT_VERSION,
        analyzer: task.builtin_analyzer(),
        sample: ProductSample {
            version: meta.version,
            key: meta.key.clone(),
            params: meta.params.clone(),
            source: SourceSignature {
                source: meta.source.clone(),
                source_arg: meta.source_arg.clone(),
                source_size: meta.source_size,
                source_mtime_secs: meta.source_mtime_secs,
                source_mtime_nanos: meta.source_mtime_nanos,
            },
        },
        result,
    };
    product
        .validate()
        .map_err(|error| SidecarError::Product(error.to_string()))?;
    let mut bytes = product.canonical_bytes();
    bytes.push(b'\n');
    if bytes.len() as u64 > request.limits.max_product_bytes {
        return Err(SidecarError::Product(format!(
            "the product is {} bytes (limit {})",
            bytes.len(),
            request.limits.max_product_bytes
        )));
    }
    if !stage.is_dir() {
        return Err(SidecarError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("staging directory {}", stage.display()),
        )));
    }
    std::fs::write(stage.join(PRODUCT_FILE), bytes)?;
    Ok(product)
}
