//! Candidate mining: the model boundary and the `opencode run` backend.
//!
//! The planner never talks HTTP. A miner takes an ask (the prompt plus one
//! transcript chunk) and returns raw candidates; the selection core normalizes
//! and gates them. That split is what makes the editorial rules testable
//! without a model, and lets a fixture replay a recorded mining run.
//!
//! `opencode run --format json` is the only model transport: it already owns
//! provider auth and model choice, and nile deliberately keeps no HTTP stack.
//! The child is killed at a deadline; a stalled model must not stall a show.

use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use nle_core::{Seconds, parse_rate, parse_time};
use serde::{Deserialize, Serialize};

use crate::error::Error;

/// One request to a miner: a ready-to-send ask for one transcript chunk.
#[derive(Debug, Clone)]
pub struct MineRequest {
    /// Prompt plus transcript chunk; also the cache key.
    pub ask: String,
    /// Zero-based chunk index.
    pub index: usize,
    /// Total chunks in this run.
    pub total: usize,
}

/// What a miner returned for one chunk.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MineReply {
    /// Raw candidates, before normalization or gating. Required: a fixture
    /// or cache entry with the wrong key must not look like an empty answer.
    pub clips: Vec<RawClip>,
    /// Model id the miner recorded, when it knows one.
    #[serde(default)]
    pub model: String,
    /// Provider-reported cost, when it reported one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<f64>,
    /// Provider-reported token count, when it reported one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
}

/// The model boundary. Implementations must not write project state.
pub trait Miner {
    /// Mine one chunk. A transport or parse failure is an `Error::Mining`.
    fn mine(&mut self, request: &MineRequest) -> Result<MineReply, Error>;
}

/// A JSON number or rational string from a model, in seconds.
///
/// Models answer with decimal seconds (`704.2`); the timeline only ever stores
/// exact rationals. Rounding to milliseconds at this boundary is the same
/// precision whisper emits, and keeps `0.1` from becoming an ugly fraction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelTime(pub Seconds);

impl ModelTime {
    fn from_f64(value: f64) -> Option<Self> {
        if !value.is_finite() {
            return None;
        }
        let millis = (value * 1000.0).round();
        if millis < i64::MIN as f64 || millis > i64::MAX as f64 {
            return None;
        }
        Some(Self(Seconds::new(millis as i64, 1000)))
    }
}

impl Serialize for ModelTime {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // The cache only needs a faithful round-trip; the exact rational
        // spelling lives in the selection file, not in a model's raw answer.
        serializer.serialize_f64(nle_core::secs_f64(&self.0))
    }
}

/// Read a model time leniently: a bad value becomes `None`, so one malformed
/// candidate does not discard its siblings from the same chunk.
pub(crate) fn lenient_time<'de, D>(deserializer: D) -> Result<Option<ModelTime>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| match value {
        serde_json::Value::Number(number) => number.as_f64().and_then(ModelTime::from_f64),
        serde_json::Value::String(text) => parse_time(&text)
            .ok()
            .map(ModelTime)
            .or_else(|| parse_rate(&text).map(ModelTime))
            .or_else(|| text.parse::<f64>().ok().and_then(ModelTime::from_f64)),
        _ => None,
    }))
}

/// One moment of a composite candidate.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct RawMoment {
    /// Moment start, source seconds.
    #[serde(default, deserialize_with = "lenient_time")]
    pub start: Option<ModelTime>,
    /// Moment end, source seconds.
    #[serde(default, deserialize_with = "lenient_time")]
    pub end: Option<ModelTime>,
}

/// A candidate exactly as the model wrote it.
///
/// Unknown fields are ignored on purpose: a model adding an explanation or a
/// `confidence` must not fail an otherwise usable answer. A malformed time is
/// dropped at normalization, not treated as a transport failure.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct RawClip {
    /// Single-span start.
    #[serde(default, deserialize_with = "lenient_time")]
    pub start: Option<ModelTime>,
    /// Single-span end.
    #[serde(default, deserialize_with = "lenient_time")]
    pub end: Option<ModelTime>,
    /// Spoken text the model quoted.
    #[serde(default)]
    pub quote: Option<String>,
    /// Why the model chose it.
    #[serde(default)]
    pub reason: Option<String>,
    /// Two or more non-contiguous moments for a composite clip.
    #[serde(default)]
    pub moments: Vec<RawMoment>,
}

/// The model backend: `opencode run --format json`.
#[derive(Debug, Clone)]
pub struct OpencodeMiner {
    /// Binary to run (`opencode` on `PATH` by default).
    pub bin: PathBuf,
    /// Optional `provider/model` passed through.
    pub model: Option<String>,
    /// Agent pinned for the call (`general` keeps plan-mode chatter out).
    pub agent: String,
    /// Deadline for one chunk.
    pub timeout: Duration,
}

impl OpencodeMiner {
    /// A miner that uses `opencode` from `PATH`.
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
    fn mine(&mut self, request: &MineRequest) -> Result<MineReply, Error> {
        let mut command = Command::new(&self.bin);
        command
            .arg("run")
            .arg("--format")
            .arg("json")
            .arg("--title")
            .arg("clipgen select");
        if let Some(model) = &self.model {
            command.arg("--model").arg(model);
        }
        command.arg("--agent").arg(&self.agent);
        command.arg("--").arg(&request.ask);
        let stdout = run_with_timeout(command, self.timeout)?;
        parse_opencode(&stdout).map_err(Error::Mining)
    }
}

/// Replay a recorded mining run, one reply per chunk.
///
/// The fixture is `{"chunks":[{"clips":[...]}, ...]}`; a missing chunk is a
/// visible error rather than an empty answer, so a parity run cannot pass by
/// silently mining nothing.
#[derive(Debug, Clone, Default)]
pub struct FixtureMiner {
    replies: Vec<MineReply>,
    calls: usize,
}

impl FixtureMiner {
    /// Parse and arm a fixture.
    pub fn load(path: &std::path::Path) -> Result<Self, Error> {
        #[derive(Deserialize)]
        struct Fixture {
            #[serde(default)]
            chunks: Vec<MineReply>,
        }
        let text = std::fs::read_to_string(path).map_err(|error| Error::Io {
            path: path.to_path_buf(),
            detail: error.to_string(),
        })?;
        let fixture: Fixture = serde_json::from_str(&text).map_err(|error| Error::Json {
            path: path.to_path_buf(),
            detail: error.to_string(),
        })?;
        Ok(Self {
            replies: fixture.chunks,
            calls: 0,
        })
    }

    /// How many chunks were served.
    pub fn calls(&self) -> usize {
        self.calls
    }
}

impl Miner for FixtureMiner {
    fn mine(&mut self, request: &MineRequest) -> Result<MineReply, Error> {
        self.calls += 1;
        self.replies.get(request.index).cloned().ok_or_else(|| {
            Error::Mining(format!(
                "fixture has no reply for chunk {} of {}",
                request.index + 1,
                request.total
            ))
        })
    }
}

/// Run a command with a deadline, reading both pipes on their own threads.
///
/// `wait_with_output` alone can deadlock: a child that fills its stdout pipe
/// blocks before it can exit, and polling `try_wait` then never sees it exit.
/// Two reader threads keep draining, and `kill` at the deadline still works.
fn spawn_child(command: &mut Command, program: &str) -> Result<Child, Error> {
    // A just-written executable can briefly report ETXTBSY while another
    // process still holds the write handle (common in tests and scripted
    // runs); retry that one kind instead of failing the model call.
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
                return Err(Error::Mining(format!("starting {program}: {error}")));
            }
        }
    }
    let error = last.expect("a busy executable error was recorded");
    Err(Error::Mining(format!("starting {program}: {error}")))
}

pub(crate) fn run_with_timeout(mut command: Command, timeout: Duration) -> Result<Vec<u8>, Error> {
    let program = command.get_program().to_string_lossy().into_owned();
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = spawn_child(&mut command, &program)?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| Error::Mining(format!("{program} stdout was not piped")))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| Error::Mining(format!("{program} stderr was not piped")))?;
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
    // `checked_add` keeps an absurd `--miner-timeout` from panicking; an
    // unrepresentable deadline means "effectively no deadline".
    let deadline = Instant::now().checked_add(timeout);
    let status = loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|error| Error::Mining(format!("waiting for {program}: {error}")))?
        {
            break status;
        }
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            let _ = child.kill();
            let _ = child.wait();
            // Do not join the readers: a grandchild can inherit the pipes and
            // keep them open past the child's death, which would make the
            // "deadline" block forever. The detached threads end with EOF.
            return Err(Error::ProcessTimeout { program, timeout });
        }
        thread::sleep(Duration::from_millis(50));
    };
    if !status.success() {
        let err = receive(&err_rx, deadline, timeout, &program).unwrap_or_default();
        return Err(Error::Mining(format!(
            "{program} exited {status}: {}",
            tail(&String::from_utf8_lossy(&err))
        )));
    }
    // A successful child can still leave a grandchild holding stdout; waiting
    // for the reader must honour the same deadline as the child itself.
    receive(&out_rx, deadline, timeout, &program)
}

fn receive<T>(
    rx: &mpsc::Receiver<T>,
    deadline: Option<Instant>,
    timeout: Duration,
    program: &str,
) -> Result<T, Error> {
    match deadline {
        Some(deadline) => rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| Error::ProcessTimeout {
                program: program.to_string(),
                timeout,
            }),
        None => rx
            .recv()
            .map_err(|_| Error::Mining("the output reader stopped early".into())),
    }
}

/// Concatenate the assistant text parts of an `opencode run --format json`
/// stream and parse the JSON object the prompt asked for.
/// The assistant text and usage from an `opencode run --format json` stream.
pub(crate) struct ModelText {
    /// Concatenated assistant text parts.
    pub text: String,
    /// Provider-reported cost.
    pub cost: Option<f64>,
    /// Provider-reported input+output+reasoning tokens.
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
                cost = event["part"]["cost"].as_f64().or(cost);
                let usage = &event["part"]["tokens"];
                let total = ["input", "output", "reasoning"]
                    .iter()
                    .filter_map(|key| usage[key].as_u64())
                    .reduce(|a, b| a + b);
                tokens = total.or(tokens);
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

fn parse_opencode(stdout: &[u8]) -> Result<MineReply, String> {
    let stream = parse_stream(stdout);
    let mut reply = parse_clips(&stream.text)?;
    reply.cost = stream.cost;
    reply.tokens = stream.tokens;
    Ok(reply)
}

/// Parse the model's answer, tolerating a code fence or prose around the JSON.
fn parse_clips(text: &str) -> Result<MineReply, String> {
    let start = text.find('{').ok_or("no JSON object in the response")?;
    let end = text.rfind('}').ok_or("no JSON object in the response")?;
    if end < start {
        return Err("the JSON object is unterminated".into());
    }
    #[derive(Deserialize)]
    struct Envelope {
        // Required: a wrong key (`candidates`) must be an error, not an empty
        // successful mine that looks like "nothing good in this show".
        clips: Vec<RawClip>,
    }
    let envelope: Envelope = serde_json::from_str(&text[start..=end])
        .map_err(|error| format!("clips JSON did not parse: {error}"))?;
    Ok(MineReply {
        clips: envelope.clips,
        ..MineReply::default()
    })
}

fn tail(text: &str) -> String {
    let trimmed = text.trim();
    let mut chars: Vec<char> = trimmed.chars().collect();
    if chars.len() > 300 {
        chars = chars[chars.len() - 300..].to_vec();
    }
    chars.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_times_accept_seconds_numbers_and_rationals() {
        let reply = parse_clips(
            r#"{"clips":[{"start":704.2,"end":720,"quote":"q","reason":"r"},
                         {"start":"1/2","end":3}]}"#,
        )
        .expect("a reply");
        assert_eq!(
            reply.clips[0].start.expect("start").0,
            Seconds::new(3521, 5)
        );
        assert_eq!(
            reply.clips[0].end.expect("end").0,
            Seconds::from_integer(720)
        );
        assert_eq!(reply.clips[1].start.expect("start").0, Seconds::new(1, 2));
    }

    #[test]
    fn one_bad_time_does_not_drop_its_siblings() {
        let reply = parse_clips(r#"{"clips":[{"start":"oops","end":5},{"start":1,"end":2}]}"#)
            .expect("the chunk still parses");
        assert_eq!(reply.clips.len(), 2);
        assert!(reply.clips[0].start.is_none());
        assert_eq!(
            reply.clips[1].start.expect("start").0,
            Seconds::from_integer(1)
        );
    }

    #[test]
    fn a_reply_without_a_clips_key_is_an_error() {
        let error = parse_clips(r#"{"candidates":[{"start":1,"end":2}]}"#)
            .expect_err("a wrong key must not mine zero clips");
        assert!(error.contains("clips"), "{error}");
    }

    #[test]
    fn a_fenced_or_chatty_answer_still_parses() {
        let reply =
            parse_clips("Here you go:\n```json\n{\"clips\":[{\"start\":1,\"end\":2}]}\n```\nDone.")
                .expect("a reply");
        assert_eq!(reply.clips.len(), 1);
        assert!(parse_clips("no JSON here").is_err());
    }

    #[test]
    fn a_fixture_chunk_without_a_clips_key_is_an_error() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let path = dir.path().join("fixture.json");
        std::fs::write(&path, r#"{"chunks":[{"candidates":[]}]}"#).expect("write");
        assert!(
            FixtureMiner::load(&path).is_err(),
            "a wrong fixture key must not replay as zero clips"
        );
    }

    #[test]
    #[cfg(unix)]
    fn a_successful_child_with_a_grandchild_pipe_honours_the_deadline() {
        let mut command = Command::new("sh");
        command.arg("-c").arg("sleep 5 & exit 0");
        let start = Instant::now();
        let error = run_with_timeout(command, Duration::from_millis(100))
            .expect_err("the pipe is still held after the child exits");
        assert!(matches!(error, Error::ProcessTimeout { .. }), "{error:?}");
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "a successful child's grandchild must not extend the deadline"
        );
    }

    #[test]
    #[cfg(unix)]
    fn a_grandchild_holding_the_pipe_does_not_block_the_deadline() {
        let mut command = Command::new("sh");
        command.arg("-c").arg("sleep 5 & sleep 5");
        let start = Instant::now();
        let error = run_with_timeout(command, Duration::from_millis(100))
            .expect_err("the deadline kills the child");
        assert!(matches!(error, Error::ProcessTimeout { .. }), "{error:?}");
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "a grandchild holding the pipe must not extend the deadline"
        );
    }

    #[test]
    fn an_opencode_stream_concatenates_text_and_records_usage() {
        let events = [
            serde_json::json!({"type": "step_start", "part": {"type": "step-start"}}),
            serde_json::json!({"type": "text", "part": {"text": "{\"clips\":[{\"start\":1,\"end\":2"}}),
            serde_json::json!({"type": "text", "part": {"text": "}]}"}}),
            serde_json::json!({"type": "step_finish", "part": {"cost": 0.25, "tokens": {"input": 10, "output": 5, "reasoning": 2}}}),
        ];
        let stream = events
            .iter()
            .map(|event| event.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        let reply = parse_opencode(stream.as_bytes()).expect("a reply");
        assert_eq!(reply.clips.len(), 1);
        assert_eq!(reply.cost, Some(0.25));
        assert_eq!(reply.tokens, Some(17));
    }

    #[cfg(unix)]
    #[test]
    fn a_busy_executable_is_retried_until_the_writer_closes() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("temp dir");
        let bin = dir.path().join("busy.sh");
        std::fs::write(&bin, "#!/bin/sh\nexit 0\n").expect("script");
        let mut permissions = std::fs::metadata(&bin).expect("stat").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&bin, permissions).expect("chmod");

        // Hold a write handle for a moment; exec can report ETXTBSY meanwhile.
        let holder = std::fs::OpenOptions::new()
            .write(true)
            .open(&bin)
            .expect("hold");
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            drop(holder);
        });
        let mut command = Command::new(&bin);
        let mut child = spawn_child(&mut command, "busy.sh").expect("spawn after retry");
        let status = child.wait().expect("wait");
        assert!(status.success());
    }

    #[cfg(unix)]
    #[test]
    fn the_live_miner_pins_general_and_a_terminator() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("temp dir");
        let bin = dir.path().join("opencode.sh");
        std::fs::write(
            &bin,
            "#!/bin/sh\n\
             [ \"$2\" = --format ] && [ \"$3\" = json ] || exit 3\n\
             [ \"$8\" = --agent ] && [ \"$9\" = general ] || exit 4\n\
             [ \"${10}\" = -- ] && [ \"${11}\" = --ask ] || exit 5\n\
             printf '%s\\n' '{\"type\":\"text\",\"part\":{\"text\":\"{\\\"clips\\\":[{\\\"start\\\":0,\\\"end\\\":1,\\\"quote\\\":\\\"q\\\"}]}\"}}'\n",
        )
        .expect("script");
        let mut permissions = std::fs::metadata(&bin).expect("stat").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&bin, permissions).expect("chmod");
        let mut miner = OpencodeMiner::new(Some("test/model".into()), Duration::from_secs(10));
        miner.bin = bin;
        let reply = miner
            .mine(&MineRequest {
                ask: "--ask".into(),
                index: 0,
                total: 1,
            })
            .expect("mine");
        assert_eq!(reply.clips.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_default_miner_without_a_model_pins_general() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("temp dir");
        let bin = dir.path().join("opencode.sh");
        std::fs::write(
            &bin,
            "#!/bin/sh\n\
             [ \"$6\" = --agent ] && [ \"$7\" = general ] || exit 3\n\
             [ \"$8\" = -- ] && [ \"$9\" = --ask ] || exit 4\n\
             printf '%s\\n' '{\"type\":\"text\",\"part\":{\"text\":\"{\\\"clips\\\":[{\\\"start\\\":0,\\\"end\\\":1}]}\"}}'\n",
        )
        .expect("script");
        let mut permissions = std::fs::metadata(&bin).expect("stat").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&bin, permissions).expect("chmod");
        let mut miner = OpencodeMiner::new(None, Duration::from_secs(10));
        miner.bin = bin;
        let reply = miner
            .mine(&MineRequest {
                ask: "--ask".into(),
                index: 0,
                total: 1,
            })
            .expect("mine");
        assert_eq!(reply.clips.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_custom_agent_is_passed() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("temp dir");
        let bin = dir.path().join("opencode.sh");
        std::fs::write(
            &bin,
            "#!/bin/sh\n\
             [ \"$8\" = --agent ] && [ \"$9\" = build ] || exit 3\n\
             printf '%s\\n' '{\"type\":\"text\",\"part\":{\"text\":\"{\\\"clips\\\":[{\\\"start\\\":0,\\\"end\\\":1}]}\"}}'\n",
        )
        .expect("script");
        let mut permissions = std::fs::metadata(&bin).expect("stat").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&bin, permissions).expect("chmod");
        let mut miner = OpencodeMiner::new(Some("test/model".into()), Duration::from_secs(10));
        miner.bin = bin;
        miner.agent = "build".into();
        let reply = miner
            .mine(&MineRequest {
                ask: "ask".into(),
                index: 0,
                total: 1,
            })
            .expect("mine");
        assert_eq!(reply.clips.len(), 1);
    }
}
