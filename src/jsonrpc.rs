//! Helpers for inspecting JSON-RPC 2.0 messages without changing forwarded data.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The request information relevant to a `tools/call` request.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolCall {
    /// Request identifier, or `None` for a JSON-RPC notification.
    pub id: Option<Value>,
    /// Tool name from `params.name`.
    pub name: String,
    /// Tool arguments from `params.arguments`, if supplied.
    pub arguments: Option<Value>,
}

#[derive(Deserialize)]
struct Request {
    #[serde(default)]
    jsonrpc: Option<String>,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    params: Option<Value>,
    #[serde(default)]
    id: Option<Value>,
}

#[derive(Deserialize)]
struct Response {
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    id: Option<Value>,
}

#[derive(Serialize)]
struct ErrorResponse<'a> {
    jsonrpc: &'static str,
    id: &'a Value,
    error: ErrorObject<'a>,
}

#[derive(Serialize)]
struct ErrorObject<'a> {
    code: i32,
    message: &'a str,
}

/// Parse a JSON-RPC request and return tool details if it is a valid
/// `tools/call` request.
pub fn parse_tool_call(line: &str) -> Option<ToolCall> {
    let request: Request = serde_json::from_str(line).ok()?;
    if request.jsonrpc.as_deref() != Some("2.0") || request.method.as_deref() != Some("tools/call")
    {
        return None;
    }
    let params = request.params?.as_object()?.clone();
    let name = params.get("name")?.as_str()?.to_owned();
    let arguments = params.get("arguments").cloned();
    Some(ToolCall {
        id: request.id,
        name,
        arguments,
    })
}

/// Return an ID for a JSON-RPC response line, excluding request messages.
pub fn response_id(line: &str) -> Option<Value> {
    let response: Response = serde_json::from_str(line).ok()?;
    if response.method.is_none() {
        response.id
    } else {
        None
    }
}

/// Serialize a JSON-RPC server error response for a request with an ID.
pub fn error_response(id: &Value, code: i32, message: &str) -> Result<String, serde_json::Error> {
    serde_json::to_string(&ErrorResponse {
        jsonrpc: "2.0",
        id,
        error: ErrorObject { code, message },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extracts_tool_name_arguments_and_id() {
        let call = parse_tool_call(
            r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"read","arguments":{"path":"/tmp"}}}"#,
        )
        .expect("tool call");
        assert_eq!(call.name, "read");
        assert_eq!(call.id, Some(json!(9)));
        assert_eq!(call.arguments, Some(json!({"path": "/tmp"})));
    }

    #[test]
    fn creates_jsonrpc_error_response() {
        let response =
            error_response(&json!("req-1"), -32001, "blocked").expect("serializable response");
        assert_eq!(
            serde_json::from_str::<Value>(&response).expect("valid JSON"),
            json!({"jsonrpc":"2.0","id":"req-1","error":{"code":-32001,"message":"blocked"}})
        );
    }
}
