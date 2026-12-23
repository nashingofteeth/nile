//! Transport framing: envelopes, ids, parse errors and the client/server
//! mechanics that never reach a typed call.

mod common;

use std::io::Cursor;

use common::{Fake, responses};
use nle_core::Seconds;
use nle_protocol::{
    Call, Client, ClientError, INVALID_PARAMS, INVALID_REQUEST, Id, MAX_LINE, METHOD_NOT_FOUND,
    Outcome, PARSE_ERROR, Request, Response, RpcError, Server, ServerError,
};
use serde_json::json;

#[test]
fn golden_response_and_error_envelopes() {
    let ok = Response::Result {
        id: Id::from(1u64),
        result: serde_json::to_value(Outcome {
            revision: 8,
            depth: 0,
            desc: "applied".into(),
            changed: true,
            playhead: Some(Seconds::new(1, 2)),
            ..Default::default()
        })
        .expect("outcome"),
    };
    assert_eq!(
        serde_json::to_value(&ok).expect("serialize"),
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": {
                "changed": true,
                "depth": 0,
                "desc": "applied",
                "playhead": "1/2",
                "revision": 8
            }
        })
    );

    let err = Response::Error {
        id: None,
        error: RpcError::parse_error("expected value"),
    };
    assert_eq!(
        serde_json::to_string(&err).expect("serialize"),
        r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"parse error: expected value"}}"#
    );
}

#[test]
fn a_null_id_error_is_reported_as_the_server_error() {
    let line =
        r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"parse error: bad"}}"#;
    let mut client = Client::new(Cursor::new(format!("{line}\n")), Vec::new());
    match client.call(Call::ProjectShow).expect_err("null-id error") {
        ClientError::Server(error) => assert_eq!(error.code, PARSE_ERROR),
        other => panic!("expected the server error, got {other:?}"),
    }
}

#[test]
fn a_client_notification_is_ignored() {
    let mut fake = Fake::new(0);
    let input = concat!(
        r#"{"jsonrpc":"2.0","method":"project.show"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"project.show"}"#,
        "\n"
    );
    let responses = responses(input, &mut fake);
    assert_eq!(responses.len(), 1, "notifications get no response");
    assert_eq!(responses[0].id(), Some(&Id::from(2u64)));
}

#[test]
fn a_null_id_notification_is_ignored() {
    let mut fake = Fake::new(0);
    let input = concat!(
        r#"{"jsonrpc":"2.0","id":null,"method":"project.show"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"project.show"}"#,
        "\n"
    );
    let responses = responses(input, &mut fake);
    assert_eq!(responses.len(), 1);
    assert_eq!(responses[0].id(), Some(&Id::from(2u64)));
}

#[test]
fn malformed_requests_without_an_id_are_invalid_requests() {
    let mut fake = Fake::new(0);
    let input = concat!(
        r#"{"jsonrpc":"1.0","method":"project.show"}"#,
        "\n",
        r#"{"method":5}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":5}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":9,"method":"project.show"}"#,
        "\n"
    );
    let responses = responses(input, &mut fake);
    assert_eq!(responses.len(), 4, "three invalid requests then the result");
    for response in &responses[..3] {
        match response {
            Response::Error { id, error } => {
                assert_eq!(id, &None, "malformed id-less requests use id null");
                assert_eq!(error.code, INVALID_REQUEST, "{error}");
            }
            other => panic!("expected invalid request, got {other:?}"),
        }
    }
    match &responses[3] {
        Response::Result { id, .. } => assert_eq!(id, &Id::from(9u64)),
        other => panic!("serving should continue with the valid call, got {other:?}"),
    }
}

#[test]
fn a_batch_array_is_an_invalid_request() {
    let mut fake = Fake::new(0);
    let responses = responses("[]\n", &mut fake);
    match &responses[0] {
        Response::Error { id, error } => {
            assert_eq!(id, &None);
            assert_eq!(error.code, INVALID_REQUEST);
        }
        other => panic!("expected an invalid request, got {other:?}"),
    }
}

#[test]
fn a_string_id_is_echoed() {
    let mut fake = Fake::new(0);
    let responses = responses(
        r#"{"jsonrpc":"2.0","id":"abc","method":"project.show"}"#,
        &mut fake,
    );
    assert_eq!(responses[0].id(), Some(&Id::String("abc".into())));
}

#[test]
fn a_malformed_line_is_a_parse_error_and_serving_continues() {
    let mut fake = Fake::new(0);
    let input = concat!(
        "not json\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"project.show"}"#,
        "\n"
    );
    let responses = responses(input, &mut fake);
    assert_eq!(responses.len(), 2);
    match &responses[0] {
        Response::Error { id: None, error } => assert_eq!(error.code, PARSE_ERROR),
        other => panic!("expected a null-id parse error, got {other:?}"),
    }
    match &responses[1] {
        Response::Result { id, .. } => assert_eq!(id, &Id::from(2u64)),
        other => panic!("serving should continue, got {other:?}"),
    }
}

#[test]
fn invalid_utf8_is_a_parse_error_and_serving_continues() {
    let mut fake = Fake::new(0);
    let mut input = Vec::new();
    input.extend_from_slice(&[0xff, b'\n']);
    input.extend_from_slice(br#"{"jsonrpc":"2.0","id":9,"method":"project.show"}"#);
    input.push(b'\n');
    let mut server = Server::new(Cursor::new(input), Vec::new(), &mut fake);
    server.serve().expect("serve");
    let (_, output, _) = server.into_inner();
    let lines: Vec<&str> = std::str::from_utf8(&output)
        .expect("utf-8")
        .lines()
        .collect();
    assert_eq!(lines.len(), 2, "parse error, then the valid result");
    let first: Response = serde_json::from_str(lines[0]).expect("parse error");
    match first {
        Response::Error { id: None, error } => assert_eq!(error.code, PARSE_ERROR),
        other => panic!("expected a null-id parse error, got {other:?}"),
    }
    let second: Response = serde_json::from_str(lines[1]).expect("result");
    assert_eq!(second.id(), Some(&Id::from(9u64)));
}

#[test]
fn a_response_must_be_exactly_one_of_result_or_error() {
    assert!(
        serde_json::from_str::<Response>(
            r#"{"jsonrpc":"2.0","id":1,"result":{},"error":{"code":-1,"message":"x"}}"#
        )
        .is_err()
    );
    assert!(serde_json::from_str::<Response>(r#"{"jsonrpc":"2.0","id":1}"#).is_err());
    assert!(serde_json::from_str::<Response>(r#"{"jsonrpc":"1.0","id":1,"result":{}}"#).is_err());
}

#[test]
fn unknown_method_and_bad_params_are_distinct() {
    let mut fake = Fake::new(0);
    let input = concat!(
        r#"{"jsonrpc":"2.0","id":2,"method":"timeline.rewind"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":3,"method":"action.apply","params":{"base_revision":"x","actions":[{"action":"undo"}]}}"#,
        "\n"
    );
    let responses = responses(input, &mut fake);
    match &responses[0] {
        Response::Error { id, error } => {
            assert_eq!(id, &Some(Id::from(2u64)));
            assert_eq!(error.code, METHOD_NOT_FOUND);
        }
        other => panic!("expected method not found, got {other:?}"),
    }
    match &responses[1] {
        Response::Error { id, error } => {
            assert_eq!(id, &Some(Id::from(3u64)));
            assert_eq!(error.code, INVALID_PARAMS);
        }
        other => panic!("expected invalid params, got {other:?}"),
    }
}

#[test]
fn an_invalid_request_echoes_the_id() {
    let mut fake = Fake::new(0);
    let responses = responses(r#"{"jsonrpc":"2.0","id":4}"#, &mut fake);
    match &responses[0] {
        Response::Error { id, error } => {
            assert_eq!(id, &Some(Id::from(4u64)));
            assert_eq!(error.code, INVALID_REQUEST);
        }
        other => panic!("expected invalid request, got {other:?}"),
    }
}

#[test]
fn a_client_rejects_a_wrong_response_id() {
    let line = r#"{"jsonrpc":"2.0","id":99,"result":{"revision":1}}"#;
    let mut client = Client::new(Cursor::new(format!("{line}\n")), Vec::new());
    let error = client.call(Call::ProjectShow).expect_err("wrong id");
    match error {
        ClientError::IdMismatch { expected, got } => {
            assert_eq!(expected, "1");
            assert_eq!(got, "99");
        }
        other => panic!("expected an id mismatch, got {other:?}"),
    }
}

#[test]
fn a_client_rejects_invalid_utf8_from_the_server() {
    let mut client = Client::new(Cursor::new(vec![0xff, b'\n']), Vec::new());
    let error = client.show().expect_err("invalid utf-8");
    assert!(matches!(error, ClientError::Decode(_)), "got {error:?}");
}

#[test]
fn a_client_reports_eof() {
    let mut client = Client::new(Cursor::new(""), Vec::new());
    let error = client.call(Call::ProjectShow).expect_err("eof");
    assert!(matches!(error, ClientError::Eof), "got {error:?}");
}

#[test]
fn blank_lines_are_ignored() {
    let mut fake = Fake::new(0);
    let responses = responses(
        "\n  \n{\"jsonrpc\":\"2.0\",\"id\":6,\"method\":\"project.show\"}\n\n",
        &mut fake,
    );
    assert_eq!(responses.len(), 1);
}

#[test]
fn the_client_writes_one_request_per_call_and_numbers_them() {
    let input = concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":\"first\"}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":\"second\"}\n"
    );
    let mut output = Vec::new();
    {
        let mut client = Client::new(Cursor::new(input), &mut output);
        assert_eq!(client.edl(None).expect("first"), "first");
        assert_eq!(client.edl(None).expect("second"), "second");
    }
    let lines: Vec<&str> = std::str::from_utf8(&output)
        .expect("utf-8")
        .lines()
        .collect();
    assert_eq!(lines.len(), 2, "one request line per call");
    let first: Request = serde_json::from_str(lines[0]).expect("first request");
    let second: Request = serde_json::from_str(lines[1]).expect("second request");
    assert_eq!(first.id, Id::from(1u64));
    assert_eq!(second.id, Id::from(2u64));
    assert_eq!(first.method, "timeline.edl");
    assert_eq!(second.method, "timeline.edl");
    assert_eq!(output.last(), Some(&b'\n'), "the request ends in a newline");
}

#[test]
fn an_over_cap_line_ends_serving_with_line_too_long() {
    assert_eq!(MAX_LINE, 64 * 1024 * 1024, "the cap is 64 MiB of payload");
    let mut fake = Fake::new(0);
    let mut input = vec![b'a'; MAX_LINE + 1];
    input.push(b'\n');
    let mut server = Server::new(Cursor::new(input), Vec::new(), &mut fake);
    let error = server.serve().unwrap_err();
    assert!(matches!(error, ServerError::LineTooLong), "{error:?}");
    let (_, output, _) = server.into_inner();
    assert!(output.is_empty(), "an over-cap line gets no response");
}
