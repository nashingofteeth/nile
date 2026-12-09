//! The model boundary and the `opencode run` backend.
//!
//! The orchestrator never talks HTTP. A miner takes one ready-to-send prompt
//! and returns the raw JSON object; validation and merging stay deterministic.
//! `opencode run --format json` owns provider auth and model choice, and the
//! child is killed at a deadline so a stalled model cannot stall the run.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::Value;

use crate::error::CourseError;

/// One raw mapping answer plus provenance.
#[derive(Debug, Clone, Default)]
pub struct MapReply {
    /// The JSON object the model returned.
    pub answer: Value,
    /// Model id, when known.
    pub model: String,
    /// Provider-reported cost, when known.
    pub cost: Option<f64>,
    /// Provider-reported token count, when known.
    pub tokens: Option<u64>,
}

/// The model boundary.
pub trait Miner {
    /// Map one prompt. Transport and parse failures are `CourseError::Mining`.
    fn map(&mut self, prompt: &str, title: &str, chunk: usize) -> Result<MapReply, CourseError>;

    /// Delay before a retry; the fixture and tests use none.
    fn retry_delay(&self) -> Duration {
        Duration::ZERO
    }

    /// A worker copy for concurrent calls, when the backend is stateless.
    fn worker(&self) -> Option<Box<dyn Miner + Send>> {
        None
    }
}

/// `opencode run --format json`.
#[derive(Debug, Clone)]
pub struct OpencodeMiner {
    /// Binary to run.
    pub bin: PathBuf,
    /// Optional `provider/model`.
    pub model: Option<String>,
    /// Agent pinned for the call (`general` keeps plan-mode chatter out).
    pub agent: String,
    /// Deadline for one prompt.
    pub timeout: Duration,
}

impl OpencodeMiner {
    /// A miner using `opencode` from `PATH`.
    pub fn new(model: Option<String>, timeout: Duration) -> Self {
        Self {
            bin: PathBuf::from("opencode"),
            model,
            agent: "general".into(),
            timeout,
        }
    }
}

impl Miner for OpencodeMiner {
    fn retry_delay(&self) -> Duration {
        Duration::from_secs(5)
    }

    fn worker(&self) -> Option<Box<dyn Miner + Send>> {
        Some(Box::new(self.clone()))
    }

    fn map(&mut self, prompt: &str, title: &str, _chunk: usize) -> Result<MapReply, CourseError> {
        let mut command = Command::new(&self.bin);
        command
            .arg("run")
            .arg("--format")
            .arg("json")
            .arg("--title")
            .arg(title);
        if let Some(model) = &self.model {
            command.arg("--model").arg(model);
        }
        command.arg("--agent").arg(&self.agent);
        // A prompt that begins with a dash must stay positional.
        command.arg("--").arg(prompt);
        let stdout = run_with_timeout(command, self.timeout)?;
        parse_opencode(&stdout)
    }
}

/// Replay recorded answers, one per chunk.
#[derive(Debug, Clone, Default)]
pub struct FixtureMiner {
    replies: Vec<Value>,
    calls: usize,
}

impl FixtureMiner {
    /// Load `{"chunks":[{...answer...}, ...]}`.
    pub fn load(path: &Path) -> Result<Self, CourseError> {
        #[derive(Deserialize)]
        struct Fixture {
            #[serde(default)]
            chunks: Vec<Value>,
        }
        let text = std::fs::read_to_string(path).map_err(|error| CourseError::io(path, error))?;
        let fixture: Fixture =
            serde_json::from_str(&text).map_err(|error| CourseError::json(path, error))?;
        Ok(Self {
            replies: fixture
                .chunks
                .into_iter()
                .map(|chunk| chunk.get("answer").cloned().unwrap_or(chunk))
                .collect(),
            calls: 0,
        })
    }

    /// How many prompts were served.
    pub fn calls(&self) -> usize {
        self.calls
    }
}

impl Miner for FixtureMiner {
    fn worker(&self) -> Option<Box<dyn Miner + Send>> {
        Some(Box::new(self.clone()))
    }

    fn map(&mut self, _prompt: &str, _title: &str, chunk: usize) -> Result<MapReply, CourseError> {
        self.calls += 1;
        let reply = self.replies.get(chunk).cloned().ok_or_else(|| {
            CourseError::Mining(format!("fixture has no answer for chunk {}", chunk + 1))
        })?;
        if !is_model_answer(&reply) {
            return Err(CourseError::Mining(format!(
                "fixture answer for chunk {} is not a mapping object",
                chunk + 1
            )));
        }
        Ok(MapReply {
            answer: reply,
            ..MapReply::default()
        })
    }
}

/// Run a command with a deadline, draining both pipes on their own threads.
fn spawn_child(command: &mut Command, program: &str) -> Result<Child, CourseError> {
    // ETXTBSY can appear while a just-written script is still open for write.
    let mut last = None;
    for attempt in 0..50 {
        match command.spawn() {
            Ok(child) => return Ok(child),
            Err(error) if error.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                last = Some(error);
                if attempt < 49 {
                    thread::sleep(Duration::from_millis(10));
                }
            }
            Err(error) => {
                return Err(CourseError::Mining(format!("starting {program}: {error}")));
            }
        }
    }
    let error = last.expect("a busy executable error was recorded");
    Err(CourseError::Mining(format!("starting {program}: {error}")))
}

pub(crate) fn run_with_timeout(
    mut command: Command,
    timeout: Duration,
) -> Result<Vec<u8>, CourseError> {
    let program = command.get_program().to_string_lossy().into_owned();
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = spawn_child(&mut command, &program)?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| CourseError::Mining("opencode stdout was not piped".into()))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| CourseError::Mining("opencode stderr was not piped".into()))?;
    let (out_tx, out_rx) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.read_to_end(&mut bytes);
        let _ = out_tx.send(bytes);
    });
    let (err_tx, err_rx) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stderr.read_to_end(&mut bytes);
        let _ = err_tx.send(bytes);
    });
    let deadline = Instant::now().checked_add(timeout);
    let status = loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|error| CourseError::Mining(format!("waiting for opencode: {error}")))?
        {
            break status;
        }
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(CourseError::MinerTimeout(timeout));
        }
        thread::sleep(Duration::from_millis(50));
    };
    if !status.success() {
        let err = receive(&err_rx, deadline, timeout).unwrap_or_default();
        return Err(CourseError::Mining(format!(
            "opencode exited {status}: {}",
            tail(&String::from_utf8_lossy(&err))
        )));
    }
    receive(&out_rx, deadline, timeout)
}

fn receive<T>(
    rx: &mpsc::Receiver<T>,
    deadline: Option<Instant>,
    timeout: Duration,
) -> Result<T, CourseError> {
    match deadline {
        Some(deadline) => rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| CourseError::MinerTimeout(timeout)),
        None => rx
            .recv()
            .map_err(|_| CourseError::Mining("the output reader stopped early".into())),
    }
}

/// Assistant text and usage from an `opencode run --format json` stream.
pub(crate) struct ModelText {
    /// Concatenated assistant text parts.
    pub text: String,
    /// Provider-reported cost.
    pub cost: Option<f64>,
    /// Input + output + reasoning tokens.
    pub tokens: Option<u64>,
}

/// Decode the NDJSON event stream; non-JSON log lines are ignored.
pub(crate) fn parse_stream(stdout: &[u8]) -> ModelText {
    let text = String::from_utf8_lossy(stdout);
    let mut answer = String::new();
    let mut cost = None;
    let mut tokens = None;
    for line in text.lines() {
        let Ok(event) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        match event["type"].as_str() {
            Some("text") => {
                if let Some(part) = event["part"]["text"].as_str() {
                    answer.push_str(part);
                }
            }
            Some("step_finish") => {
                if let Some(value) = event["part"]["cost"].as_f64() {
                    cost = Some(cost.unwrap_or(0.0) + value);
                }
                let usage = &event["part"]["tokens"];
                let total = ["input", "output", "reasoning"]
                    .iter()
                    .filter_map(|key| usage[key].as_u64())
                    .reduce(|a, b| a + b);
                if let Some(total) = total {
                    tokens = Some(tokens.unwrap_or(0) + total);
                }
            }
            _ => {}
        }
    }
    ModelText {
        text: answer,
        cost,
        tokens,
    }
}

fn parse_opencode(stdout: &[u8]) -> Result<MapReply, CourseError> {
    let stream = parse_stream(stdout);
    let answer = parse_answer(&stream.text)?;
    Ok(MapReply {
        answer,
        model: String::new(),
        cost: stream.cost,
        tokens: stream.tokens,
    })
}

/// Parse the model's JSON object, tolerating a code fence or prose around it.
pub(crate) fn parse_answer(text: &str) -> Result<Value, CourseError> {
    let mut offset = 0;
    while offset < text.len() {
        let Some((start, character)) = text[offset..]
            .char_indices()
            .find(|(_, character)| matches!(character, '{' | '['))
        else {
            break;
        };
        let start = offset + start;
        let parsed = serde_json::Deserializer::from_str(&text[start..])
            .into_iter::<Value>()
            .next();
        match parsed {
            Some(Ok(value)) if is_model_answer(&value) => return Ok(value),
            Some(Ok(value)) if value.is_array() => {
                return Err(CourseError::Mining(
                    "the model answer is array-wrapped, expected an object".into(),
                ));
            }
            Some(Ok(_)) => {
                return Err(CourseError::Mining(
                    "the model answer is not an object with hits/signals/steps".into(),
                ));
            }
            Some(Err(_)) => offset = start + character.len_utf8(),
            None => break,
        }
    }
    Err(CourseError::Mining("no JSON object in the response".into()))
}

fn is_model_answer(value: &Value) -> bool {
    value.is_object()
}

fn tail(text: &str) -> String {
    let trimmed = text.trim();
    let mut chars: Vec<char> = trimmed.chars().collect();
    if chars.len() > 400 {
        chars = chars[chars.len() - 400..].to_vec();
    }
    chars.into_iter().collect()
}

#[cfg(test)]
#[path = "miner_tests.rs"]
mod tests;
