//! Request helpers shared by the `serve_*` protocol targets.

use serde_json::{Value, json};

use super::Serve;

pub fn active(project: &Value) -> &Value {
    let id = project["active"].as_u64().expect("active sequence");
    project["sequences"]
        .as_array()
        .expect("sequences")
        .iter()
        .find(|sequence| sequence["id"].as_u64() == Some(id))
        .expect("active sequence")
}

pub fn call(serve: &mut Serve, id: u64, method: &str, params: Option<Value>) -> Value {
    let mut request = json!({"jsonrpc": "2.0", "id": id, "method": method});
    if let Some(params) = params {
        request["params"] = params;
    }
    serve.request(request)
}
