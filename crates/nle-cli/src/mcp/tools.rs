//! MCP tool catalog: typed schemas and the mapping to nile wire calls.
//!
//! The MCP surface is deliberately a thin translation of the existing
//! `nile_protocol::Call` catalog. Every tool builds a typed `Call`; the
//! server's `action.preview`/`action.apply` seam does the work, so this
//! module never touches `Document` or `Session` directly.

use nle_core::{Action, Seconds, parse_rate, parse_time};
use nle_protocol::{Call, RpcError};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// Every tool this server advertises. Keep the order stable: it is the
/// `tools/list` order an agent sees.
pub(super) fn list() -> Value {
    json!({
        "tools": [
            tool(
                "project_show",
                "Read the whole project JSON (the same document `nile show --json` prints).",
                no_args(),
            ),
            tool(
                "sequence_list",
                "List every sequence, the active sequence id, and the current revision.",
                no_args(),
            ),
            tool(
                "sequence_use",
                "Make a sequence the active edit scope. Session state: the revision does not change.",
                json!({
                    "type": "object",
                    "properties": {
                        "id": {
                            "type": "integer",
                            "minimum": 1,
                            "description": "The sequence id from `sequence_list`, not an array index."
                        }
                    },
                    "required": ["id"],
                    "additionalProperties": false
                }),
            ),
            tool(
                "action_preview",
                "Preview catalog actions against the current revision without saving anything. Returns the would-be outcome, the structural diff and any clamp warnings. Run `nile action catalog --json` for one canonical wire example per action slot.",
                json!({
                    "type": "object",
                    "properties": {
                        "actions": actions_schema()
                    },
                    "required": ["actions"],
                    "additionalProperties": false
                }),
            ),
            tool(
                "action_apply",
                "Apply catalog actions atomically as one undo step, then save. A stale base revision is a tool error; call `project_show` and retry. Run `nile action catalog --json` for one canonical wire example per action slot.",
                json!({
                    "type": "object",
                    "properties": {
                        "actions": actions_schema(),
                        "from": {
                            "type": "string",
                            "description": "Optional undo anchor: exact rational seconds (\"1/2\") \
                                            or a decimal time (\"0.5\"). Defaults to the shared playhead."
                        },
                        "base_revision": {
                            "type": "integer",
                            "minimum": 0,
                            "description": "Optional compare-and-swap override. Defaults to the \
                                            revision this adapter last saw; useful when the client \
                                            already holds a snapshot."
                        }
                    },
                    "required": ["actions"],
                    "additionalProperties": false
                }),
            ),
            tool(
                "annotation_list",
                "List notes, markers and expectations for a sequence (default: the active one).",
                json!({
                    "type": "object",
                    "properties": {
                        "sequence": {
                            "type": "integer",
                            "minimum": 1,
                            "description": "Sequence id; omit for the active sequence."
                        }
                    },
                    "additionalProperties": false
                }),
            ),
            tool(
                "history_list",
                "Read a sequence's undo/redo log (default: the active one), newest applied first. \
                 A read: the revision does not change.",
                json!({
                    "type": "object",
                    "properties": {
                        "sequence": {
                            "type": "integer",
                            "minimum": 1,
                            "description": "Sequence id; omit for the active sequence."
                        }
                    },
                    "additionalProperties": false
                }),
            ),
            tool(
                "job_list",
                "List durable render jobs, oldest first, plus the live project revision.",
                no_args(),
            ),
            tool(
                "job_get",
                "Inspect one durable render job by id.",
                json!({
                    "type": "object",
                    "properties": {
                        "id": {
                            "type": "integer",
                            "minimum": 0,
                            "description": "The job id from `job_list`, not an array index."
                        }
                    },
                    "required": ["id"],
                    "additionalProperties": false
                }),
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
    json!({
        "type": "object",
        "properties": {},
        "additionalProperties": false
    })
}

/// The action catalog is the wire DTO, so the element schema names only the
/// tag and leaves the variant fields to `nle_core::Action`'s own serde
/// (`deny_unknown_fields` turns a typo into invalid params).
fn actions_schema() -> Value {
    json!({
        "type": "array",
        "minItems": 1,
        "items": {
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "description": "Catalog action name, e.g. split, trim_in, delete."
                }
            },
            "required": ["action"]
        },
        "description": "One or more nile catalog actions, e.g. \
                        {\"action\":\"split\",\"track\":0,\"at\":2.0}. \
                        `nile action catalog --json` prints every slot's canonical form."
    })
}

/// A tool call's arguments, once the name is known. Each struct denies
/// unknown fields: a misspelled key is invalid params, not a silent default.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SequenceUseArgs {
    id: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewArgs {
    actions: Vec<Action>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplyArgs {
    actions: Vec<Action>,
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    base_revision: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnnotationListArgs {
    #[serde(default)]
    sequence: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryListArgs {
    #[serde(default)]
    sequence: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JobGetArgs {
    id: u64,
}

/// Translate one MCP `tools/call` into the typed wire call. `revision` is the
/// adapter's tracked CAS token; only `action_apply` lets a caller override it.
pub(super) fn decode(name: &str, arguments: &Value, revision: u64) -> Result<Call, RpcError> {
    let arguments = if arguments.is_null() {
        json!({})
    } else if arguments.is_object() {
        arguments.clone()
    } else {
        return Err(RpcError::invalid_params("arguments must be a JSON object"));
    };

    match name {
        "project_show" => {
            let _: NoArgs = decode_args(&arguments, "project_show")?;
            Ok(Call::ProjectShow)
        }
        "sequence_list" => {
            let _: NoArgs = decode_args(&arguments, "sequence_list")?;
            Ok(Call::SequenceList)
        }
        "sequence_use" => {
            let SequenceUseArgs { id } = decode_args(&arguments, "sequence_use")?;
            Ok(Call::SequenceUse { id })
        }
        "action_preview" => {
            let PreviewArgs { actions } = decode_args(&arguments, "action_preview")?;
            Ok(Call::ActionPreview {
                base_revision: revision,
                actions,
                from: None,
            })
        }
        "action_apply" => {
            let ApplyArgs {
                actions,
                from,
                base_revision,
            } = decode_args(&arguments, "action_apply")?;
            Ok(Call::ActionApply {
                base_revision: base_revision.unwrap_or(revision),
                actions,
                from: parse_from(from)?,
            })
        }
        "annotation_list" => {
            let AnnotationListArgs { sequence } = decode_args(&arguments, "annotation_list")?;
            Ok(Call::AnnotationList { sequence })
        }
        "history_list" => {
            let HistoryListArgs { sequence } = decode_args(&arguments, "history_list")?;
            Ok(Call::HistoryList { sequence })
        }
        "job_list" => {
            let _: NoArgs = decode_args(&arguments, "job_list")?;
            Ok(Call::JobList)
        }
        "job_get" => {
            let JobGetArgs { id } = decode_args(&arguments, "job_get")?;
            Ok(Call::JobGet { id })
        }
        other => Err(RpcError::invalid_params(format!(
            "unknown tool {other:?}; call tools/list for the catalog"
        ))),
    }
}

fn decode_args<T: DeserializeOwned>(arguments: &Value, what: &str) -> Result<T, RpcError> {
    serde_json::from_value(arguments.clone())
        .map_err(|e| RpcError::invalid_params(format!("{what}: {e}")))
}

/// `from` accepts the wire's exact rational spelling as well as the CLI's
/// decimal/time spellings. Both parse to the same exact `Seconds`.
fn parse_from(from: Option<String>) -> Result<Option<Seconds>, RpcError> {
    let Some(text) = from else {
        return Ok(None);
    };
    parse_rate(&text)
        .or_else(|| parse_time(&text).ok())
        .map(Some)
        .ok_or_else(|| {
            RpcError::invalid_params(format!(
                "action_apply: from must be rational seconds (\"1/2\") or a time (\"0.5\"), got {text:?}"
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
    fn the_catalog_lists_every_tool_with_a_typed_object_schema() {
        let list = list();
        assert_eq!(
            names(&list),
            [
                "project_show",
                "sequence_list",
                "sequence_use",
                "action_preview",
                "action_apply",
                "annotation_list",
                "history_list",
                "job_list",
                "job_get",
            ]
        );
        // Explicit split: the in-process adapter is the writer/editor
        // surface; the socket-backed review bridge never exposes these.
        for writer in ["sequence_use", "action_preview", "action_apply"] {
            assert!(names(&list).contains(&writer), "{writer}");
        }
        for tool in list["tools"].as_array().expect("tools") {
            assert_eq!(tool["inputSchema"]["type"], "object", "{tool}");
            assert!(tool["description"].as_str().is_some_and(|d| !d.is_empty()));
        }
    }

    #[test]
    fn sequence_use_maps_to_the_wire_call() {
        let call = decode("sequence_use", &json!({"id": 2}), 7).expect("decode");
        assert!(matches!(call, Call::SequenceUse { id: 2 }));
    }

    #[test]
    fn history_list_maps_to_the_wire_call_and_defaults_to_active() {
        let call = decode("history_list", &json!({}), 7).expect("decode");
        assert!(matches!(call, Call::HistoryList { sequence: None }));
        let call = decode("history_list", &json!({"sequence": 2}), 7).expect("decode");
        assert!(matches!(call, Call::HistoryList { sequence: Some(2) }));
    }

    #[test]
    fn apply_uses_the_tracked_revision_by_default_and_accepts_an_override() {
        let arguments = json!({
            "actions": [{"action": "split", "track": 0, "at": 2.0}],
            "from": "1/2"
        });
        let call = decode("action_apply", &arguments, 7).expect("decode");
        match call {
            Call::ActionApply {
                base_revision,
                actions,
                from,
            } => {
                assert_eq!(base_revision, 7);
                assert_eq!(actions, vec![Action::Split { track: 0, at: 2.0 }]);
                assert_eq!(from, Some(Seconds::new(1, 2)));
            }
            other => panic!("unexpected call {other:?}"),
        }

        let stale = json!({
            "actions": [{"action": "split", "track": 0, "at": 2.0}],
            "base_revision": 3
        });
        let call = decode("action_apply", &stale, 7).expect("decode");
        assert!(matches!(
            call,
            Call::ActionApply {
                base_revision: 3,
                ..
            }
        ));
    }

    #[test]
    fn preview_actions_are_typed_and_unknown_fields_refuse() {
        let call = decode(
            "action_preview",
            &json!({"actions": [{"action": "split", "track": 0, "at": 1.0}]}),
            4,
        )
        .expect("decode");
        assert!(matches!(
            call,
            Call::ActionPreview {
                base_revision: 4,
                ..
            }
        ));

        let typo = json!({"actions": [{"action": "split", "track": 0, "att": 1.0}]});
        let error = decode("action_preview", &typo, 4).expect_err("typo must refuse");
        assert_eq!(error.code, nle_protocol::INVALID_PARAMS);
    }

    #[test]
    fn an_unknown_tool_is_invalid_params() {
        let error = decode("nope", &json!({}), 0).expect_err("unknown tool");
        assert_eq!(error.code, nle_protocol::INVALID_PARAMS);
        assert!(error.message.contains("unknown tool"), "{error}");
    }

    #[test]
    fn from_accepts_rational_and_decimal_time() {
        assert_eq!(
            parse_from(Some("30000/1001".into())).expect("rational"),
            Some(Seconds::new(30000, 1001))
        );
        assert_eq!(
            parse_from(Some("0.5".into())).expect("decimal"),
            Some(Seconds::new(1, 2))
        );
        assert_eq!(parse_from(None).expect("absent"), None);
        let error = parse_from(Some("soon".into())).expect_err("garbage");
        assert_eq!(error.code, nle_protocol::INVALID_PARAMS);
    }
}
