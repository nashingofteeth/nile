//! MCP tool catalog and argument decoding for the **read-only review bridge**.
//!
//! This surface is deliberately separate from the in-process `nile mcp`
//! editor adapter: `nile-mcp` attaches to a running server's socket, never
//! takes `serve.lock` or opens project files, and exposes only review and
//! perception reads. Its tool list is owned here, not shared with the editor
//! adapter: mutations, approval transitions, `sequence_use`, action tools,
//! job submission/list and render execution are absent.

use nle_core::expect::CatalogCheck;
use nle_core::{Seconds, parse_rate, parse_time};
use nle_protocol::{Call, RpcError};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// The tool catalog in stable `tools/list` order.
pub(crate) fn list() -> Value {
    json!({
        "tools": [
            tool(
                "project_show",
                "Read the live project JSON through the running server.",
                no_args(),
            ),
            tool(
                "sequence_list",
                "List sequences and the active sequence id through the running server.",
                no_args(),
            ),
            tool(
                "annotation_list",
                "List notes, markers and expectations on one sequence (default: active).",
                sequence_schema(),
            ),
            tool(
                "history_list",
                "Read one sequence's undo/redo log (default: active). A read: no revision change.",
                sequence_schema(),
            ),
            tool(
                "intent_list",
                "List stored expert proposals with lifecycle state and alternate flag (default: all sequences; filter by sequence).",
                sequence_schema(),
            ),
            tool(
                "intent_get",
                "Read one stored expert proposal by id, including payload, actions, expectations and review note.",
                id_schema("Intent id from intent_list, not a list index."),
            ),
            tool(
                "intent_preview",
                "Simulate one stored intent without writing and return the outcome plus the review evidence bundle: provenance, structured diff/playhead consequence, expectation verdicts and bounded stills/contact-sheet/audio/report refs.",
                id_schema("Intent id from intent_list."),
            ),
            tool(
                "look_sheet",
                "Render bounded timeline contact-sheet cells at exact times and/or picture cut points into a cached PPM, returned with frame/time/label metadata and image bytes.",
                look_sheet_schema(),
            ),
            tool(
                "listen_transcript",
                "Read a bounded word/silence slice from one asset's stored transcript (unique transcript or explicit hash), with exact source times and truncation flags.",
                listen_transcript_schema(),
            ),
            tool(
                "listen_levels",
                "Read bounded loudness/silence windows and a summary from one stored audio_levels product.",
                listen_levels_schema(),
            ),
            tool(
                "expectation_catalog",
                "List the named expectation catalog: standalone project/analysis checks plus mapped render expectation checks.",
                no_args(),
            ),
            tool(
                "expectation_check",
                "Deterministically evaluate one standalone expectation check against the live project/analysis state (clamp_invariants, sync, duration or audio_levels).",
                expectation_check_schema(),
            ),
        ]
    })
}

fn tool(name: &str, description: &str, input_schema: Value) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": input_schema
    })
}

fn no_args() -> Value {
    object(json!({}), &[])
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false
    })
}

fn sequence_schema() -> Value {
    object(
        json!({
            "sequence": {
                "type": "integer",
                "minimum": 1,
                "description": "Sequence id; omit for the active sequence (intent_list omits to list every sequence)."
            }
        }),
        &[],
    )
}

fn id_schema(description: &str) -> Value {
    object(
        json!({"id": {"type": "integer", "minimum": 1, "description": description}}),
        &["id"],
    )
}

fn time_property(description: &str) -> Value {
    json!({
        "type": "string",
        "description": format!("{description} Exact rational seconds (\"1/2\") or a decimal/time value (\"0.5\").")
    })
}

fn look_sheet_schema() -> Value {
    object(
        json!({
            "sequence": {"type": "integer", "minimum": 1},
            "times": {
                "type": "array",
                "maxItems": 12,
                "items": time_property("Timeline sample time."),
                "description": "Exact timeline times to sample; combine with cuts=true or use alone."
            },
            "cuts": {"type": "boolean", "description": "Also sample picture cut points (default false)."},
            "columns": {"type": "integer", "minimum": 1, "maximum": 6},
            "width": {"type": "integer", "minimum": 16, "maximum": 320},
            "height": {"type": "integer", "minimum": 16, "maximum": 180}
        }),
        &[],
    )
}

fn listen_transcript_schema() -> Value {
    object(
        json!({
            "asset": {"type": "integer", "minimum": 1, "description": "Pooled asset id (media.list/project.show)."},
            "transcript": {"type": "string", "description": "Optional transcript hash (t1-...); omit when the asset has one transcript."},
            "start": time_property("Source window start (default 0)."),
            "duration": time_property("Source window length (default: to asset end, max 1 h)."),
            "silence_min": time_property("Minimum silence gap to report (default 0.5 s)."),
            "max_words": {"type": "integer", "minimum": 1, "maximum": 500}
        }),
        &["asset"],
    )
}

fn listen_levels_schema() -> Value {
    object(
        json!({
            "product": {"type": "string", "description": "Stored audio_levels product hash (a1-...)."},
            "start": time_property("Source window start (default product start)."),
            "duration": time_property("Source window length (default: to product end, max 1 h)."),
            "max_windows": {"type": "integer", "minimum": 1, "maximum": 500}
        }),
        &["product"],
    )
}

fn expectation_check_schema() -> Value {
    object(
        json!({
            "check": {
                "type": "object",
                "description": "CatalogCheck wire object: {\"name\":\"clamp_invariants\"|\"sync\"|\"duration\"|\"audio_levels\", ...}. Duration takes optional min/max rational seconds; audio_levels takes product and optional bounds/window.",
                "properties": {"name": {"type": "string"}},
                "required": ["name"]
            },
            "sequence": {"type": "integer", "minimum": 1, "description": "Optional target sequence; omit for active."}
        }),
        &["check"],
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SequenceArgs {
    #[serde(default)]
    sequence: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IdArgs {
    id: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LookSheetArgs {
    #[serde(default)]
    sequence: Option<u32>,
    #[serde(default)]
    times: Vec<String>,
    #[serde(default)]
    cuts: bool,
    #[serde(default)]
    columns: Option<u32>,
    #[serde(default)]
    width: Option<u32>,
    #[serde(default)]
    height: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListenTranscriptArgs {
    asset: u32,
    #[serde(default)]
    transcript: Option<String>,
    #[serde(default)]
    start: Option<String>,
    #[serde(default)]
    duration: Option<String>,
    #[serde(default)]
    silence_min: Option<String>,
    #[serde(default)]
    max_words: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListenLevelsArgs {
    product: String,
    #[serde(default)]
    start: Option<String>,
    #[serde(default)]
    duration: Option<String>,
    #[serde(default)]
    max_windows: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpectationCheckArgs {
    check: CatalogCheck,
    #[serde(default)]
    sequence: Option<u32>,
}

/// Decode one MCP `tools/call` into the typed wire call.
pub(crate) fn decode(name: &str, arguments: &Value) -> Result<Call, RpcError> {
    let arguments = if arguments.is_null() {
        json!({})
    } else if arguments.is_object() {
        arguments.clone()
    } else {
        return Err(RpcError::invalid_params("arguments must be a JSON object"));
    };
    match name {
        "project_show" => {
            let _: NoArgs = decode_args(&arguments, name)?;
            Ok(Call::ProjectShow)
        }
        "sequence_list" => {
            let _: NoArgs = decode_args(&arguments, name)?;
            Ok(Call::SequenceList)
        }
        "annotation_list" => {
            let SequenceArgs { sequence } = decode_args(&arguments, name)?;
            Ok(Call::AnnotationList { sequence })
        }
        "history_list" => {
            let SequenceArgs { sequence } = decode_args(&arguments, name)?;
            Ok(Call::HistoryList { sequence })
        }
        "intent_list" => {
            let SequenceArgs { sequence } = decode_args(&arguments, name)?;
            Ok(Call::IntentList { sequence })
        }
        "intent_get" => {
            let IdArgs { id } = decode_args(&arguments, name)?;
            Ok(Call::IntentGet { id })
        }
        "intent_preview" => {
            let IdArgs { id } = decode_args(&arguments, name)?;
            Ok(Call::IntentPreview { id })
        }
        "look_sheet" => {
            let LookSheetArgs {
                sequence,
                times,
                cuts,
                columns,
                width,
                height,
            } = decode_args(&arguments, name)?;
            let times = parse_times(name, &times)?;
            Ok(Call::LookSheet {
                sequence,
                times,
                cuts,
                columns,
                width,
                height,
            })
        }
        "listen_transcript" => {
            let ListenTranscriptArgs {
                asset,
                transcript,
                start,
                duration,
                silence_min,
                max_words,
            } = decode_args(&arguments, name)?;
            Ok(Call::ListenTranscript {
                asset,
                transcript,
                start: parse_time_arg(name, "start", start)?,
                duration: parse_time_arg(name, "duration", duration)?,
                silence_min: parse_time_arg(name, "silence_min", silence_min)?,
                max_words,
            })
        }
        "listen_levels" => {
            let ListenLevelsArgs {
                product,
                start,
                duration,
                max_windows,
            } = decode_args(&arguments, name)?;
            Ok(Call::ListenLevels {
                product,
                start: parse_time_arg(name, "start", start)?,
                duration: parse_time_arg(name, "duration", duration)?,
                max_windows,
            })
        }
        "expectation_catalog" => {
            let _: NoArgs = decode_args(&arguments, name)?;
            Ok(Call::ExpectationCatalog)
        }
        "expectation_check" => {
            let ExpectationCheckArgs { check, sequence } = decode_args(&arguments, name)?;
            Ok(Call::ExpectationCheck { check, sequence })
        }
        other => Err(RpcError::invalid_params(format!(
            "unknown tool {other:?}; call tools/list for the catalog"
        ))),
    }
}

fn decode_args<T: DeserializeOwned>(arguments: &Value, what: &str) -> Result<T, RpcError> {
    serde_json::from_value(arguments.clone())
        .map_err(|error| RpcError::invalid_params(format!("{what}: {error}")))
}

fn parse_times(tool: &str, times: &[String]) -> Result<Vec<Seconds>, RpcError> {
    let mut parsed = Vec::with_capacity(times.len());
    for (index, text) in times.iter().enumerate() {
        let value = parse_time_arg(tool, &format!("times[{index}]"), Some(text.clone()))?
            .expect("a supplied time parses to Some");
        parsed.push(value);
    }
    Ok(parsed)
}

fn parse_time_arg(
    tool: &str,
    field: &str,
    value: Option<String>,
) -> Result<Option<Seconds>, RpcError> {
    let Some(text) = value else {
        return Ok(None);
    };
    parse_rate(&text)
        .or_else(|| parse_time(&text).ok())
        .map(Some)
        .ok_or_else(|| {
            RpcError::invalid_params(format!(
                "{tool}: {field} must be rational seconds (\"1/2\") or a time (\"0.5\"), got {text:?}"
            ))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &Value) -> Vec<&str> {
        list["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .map(|tool| tool["name"].as_str().expect("name"))
            .collect()
    }

    #[test]
    fn the_catalog_lists_only_read_only_review_tools() {
        let list = list();
        assert_eq!(
            names(&list),
            [
                "project_show",
                "sequence_list",
                "annotation_list",
                "history_list",
                "intent_list",
                "intent_get",
                "intent_preview",
                "look_sheet",
                "listen_transcript",
                "listen_levels",
                "expectation_catalog",
                "expectation_check",
            ]
        );
        for tool in list["tools"].as_array().expect("tools") {
            assert_eq!(tool["inputSchema"]["type"], "object", "{tool}");
            assert_eq!(tool["inputSchema"]["additionalProperties"], false, "{tool}");
            assert!(tool["description"].as_str().is_some_and(|d| !d.is_empty()));
        }
        for forbidden in [
            "sequence_use",
            "action_preview",
            "action_apply",
            "intent_apply",
            "intent_propose",
            "intent_approve",
            "intent_skip",
            "intent_reject",
            "intent_annotate",
            "job_submit",
            "job_list",
            "job_get",
        ] {
            assert!(!names(&list).contains(&forbidden), "{forbidden}");
        }
    }

    #[test]
    fn tools_decode_to_their_wire_calls() {
        assert!(matches!(
            decode("project_show", &json!({})).expect("project_show"),
            Call::ProjectShow
        ));
        assert!(matches!(
            decode("sequence_list", &Value::Null).expect("sequence_list"),
            Call::SequenceList
        ));
        assert!(matches!(
            decode("annotation_list", &json!({"sequence": 2})).expect("annotation_list"),
            Call::AnnotationList { sequence: Some(2) }
        ));
        assert!(matches!(
            decode("history_list", &json!({})).expect("history_list"),
            Call::HistoryList { sequence: None }
        ));
        assert!(matches!(
            decode("intent_list", &json!({"sequence": 3})).expect("intent_list"),
            Call::IntentList { sequence: Some(3) }
        ));
        assert!(matches!(
            decode("intent_get", &json!({"id": 4})).expect("intent_get"),
            Call::IntentGet { id: 4 }
        ));
        assert!(matches!(
            decode("intent_preview", &json!({"id": 5})).expect("intent_preview"),
            Call::IntentPreview { id: 5 }
        ));
        assert!(matches!(
            decode("expectation_catalog", &json!({})).expect("expectation_catalog"),
            Call::ExpectationCatalog
        ));
    }

    #[test]
    fn perception_tools_decode_times_and_catalog_checks() {
        let call = decode(
            "look_sheet",
            &json!({
                "sequence": 1,
                "times": ["0/1", "0.5"],
                "cuts": true,
                "columns": 3,
                "width": 160,
                "height": 90
            }),
        )
        .expect("look_sheet");
        match call {
            Call::LookSheet {
                sequence,
                times,
                cuts,
                columns,
                width,
                height,
            } => {
                assert_eq!(sequence, Some(1));
                assert_eq!(times, vec![Seconds::from_integer(0), Seconds::new(1, 2)]);
                assert!(cuts);
                assert_eq!((columns, width, height), (Some(3), Some(160), Some(90)));
            }
            other => panic!("unexpected {other:?}"),
        }
        let call = decode(
            "listen_transcript",
            &json!({
                "asset": 2,
                "start": "1/2",
                "duration": "2.0",
                "silence_min": "1/4",
                "max_words": 20
            }),
        )
        .expect("listen_transcript");
        match call {
            Call::ListenTranscript {
                asset,
                start,
                duration,
                silence_min,
                max_words,
                transcript,
            } => {
                assert_eq!(asset, 2);
                assert_eq!(start, Some(Seconds::new(1, 2)));
                assert_eq!(duration, Some(Seconds::from_integer(2)));
                assert_eq!(silence_min, Some(Seconds::new(1, 4)));
                assert_eq!(max_words, Some(20));
                assert_eq!(transcript, None);
            }
            other => panic!("unexpected {other:?}"),
        }
        let call = decode(
            "listen_levels",
            &json!({"product": "a1-0000000000000000", "start": "0/1", "max_windows": 5}),
        )
        .expect("listen_levels");
        match call {
            Call::ListenLevels {
                product,
                start,
                duration,
                max_windows,
            } => {
                assert_eq!(product, "a1-0000000000000000");
                assert_eq!(start, Some(Seconds::from_integer(0)));
                assert_eq!(duration, None);
                assert_eq!(max_windows, Some(5));
            }
            other => panic!("unexpected {other:?}"),
        }
        let call = decode(
            "expectation_check",
            &json!({
                "check": {"name": "duration", "min": "1/1", "max": "2/1"},
                "sequence": 1
            }),
        )
        .expect("expectation_check");
        match call {
            Call::ExpectationCheck {
                check: CatalogCheck::Duration { min, max },
                sequence,
            } => {
                assert_eq!(min, Some(Seconds::from_integer(1)));
                assert_eq!(max, Some(Seconds::from_integer(2)));
                assert_eq!(sequence, Some(1));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn bad_arguments_and_unknown_tools_are_invalid_params() {
        for (name, arguments) in [
            ("look_sheet", json!({"times": ["soon"]})),
            ("look_sheet", json!({"width": 100, "surprise": 1})),
            ("intent_get", json!({})),
            ("listen_transcript", json!({"asset": "x"})),
            ("listen_levels", json!({"product": 7})),
            ("not_a_tool", json!({})),
        ] {
            let error = decode(name, &arguments).expect_err(name);
            assert_eq!(error.code, nle_protocol::INVALID_PARAMS, "{name}: {error}");
        }
        let error = decode("project_show", &json!([])).expect_err("non-object");
        assert_eq!(error.code, nle_protocol::INVALID_PARAMS);
    }
}
