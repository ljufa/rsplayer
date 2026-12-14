//! JSON-RPC 2.0 messages, one per line.
//!
//! One struct for all four kinds (request, notification, result, error):
//! the protocol is small, and both sides only need to tell them apart and
//! build them.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Error codes from the JSON-RPC 2.0 specification.
pub mod code {
    pub const PARSE_ERROR: i64 = -32700;
    pub const INVALID_PARAMS: i64 = -32602;
    pub const METHOD_NOT_FOUND: i64 = -32601;
    /// The plugin could not start (bad settings, a service unreachable, ...).
    pub const INITIALIZE_FAILED: i64 = -32000;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub jsonrpc: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

impl Message {
    fn empty() -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id: None,
            method: None,
            params: None,
            result: None,
            error: None,
        }
    }

    /// A request: an answer is expected.
    pub fn request(id: u64, method: &str, params: &impl Serialize) -> Self {
        Self {
            id: Some(id.into()),
            method: Some(method.to_string()),
            params: Some(serde_json::to_value(params).unwrap_or(Value::Null)),
            ..Self::empty()
        }
    }

    /// A notification: no answer.
    pub fn notification(method: &str, params: &impl Serialize) -> Self {
        Self {
            method: Some(method.to_string()),
            params: Some(serde_json::to_value(params).unwrap_or(Value::Null)),
            ..Self::empty()
        }
    }

    /// A successful answer to the request with `id`.
    pub fn result(id: Value, result: &impl Serialize) -> Self {
        Self {
            id: Some(id),
            result: Some(serde_json::to_value(result).unwrap_or(Value::Null)),
            ..Self::empty()
        }
    }

    /// An error answer to the request with `id`.
    pub fn error(id: Value, code: i64, message: impl Into<String>) -> Self {
        Self {
            id: Some(id),
            error: Some(RpcError {
                code,
                message: message.into(),
            }),
            ..Self::empty()
        }
    }

    /// Parse one line.
    pub fn parse(line: &str) -> serde_json::Result<Self> {
        serde_json::from_str(line.trim_end())
    }

    /// The message as one line, without the newline.
    #[must_use]
    pub fn to_line(&self) -> String {
        serde_json::to_string(self).expect("a message always serializes")
    }

    /// A request or a notification (it has a method).
    #[must_use]
    pub const fn is_call(&self) -> bool {
        self.method.is_some()
    }

    /// The params of a call, as `T`.
    pub fn params_as<T: DeserializeOwned>(&self) -> serde_json::Result<T> {
        serde_json::from_value(self.params.clone().unwrap_or(Value::Null))
    }

    /// The result of an answer, as `T`, or the error the other side sent.
    pub fn result_as<T: DeserializeOwned>(&self) -> Result<T, RpcError> {
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        serde_json::from_value(self.result.clone().unwrap_or(Value::Null)).map_err(|e| RpcError {
            code: code::PARSE_ERROR,
            message: e.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{InitializeResult, NotifyLevel, NotifyParams};
    use serde_json::json;

    #[test]
    fn kinds_round_trip_through_a_line() {
        let request = Message::request(1, "initialize", &json!({"a": 1}));
        assert_eq!(
            request.to_line(),
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"a":1}}"#
        );
        assert_eq!(Message::parse(&request.to_line()).unwrap(), request);

        let notify = Message::notification(
            "notify",
            &NotifyParams {
                level: NotifyLevel::Info,
                message: "hi".into(),
            },
        );
        let parsed = Message::parse(&notify.to_line()).unwrap();
        assert!(parsed.is_call() && parsed.id.is_none());
        assert_eq!(parsed.params_as::<NotifyParams>().unwrap().message, "hi");

        let ok = Message::parse(r#"{"jsonrpc":"2.0","id":1,"result":{"api_version":1}}"#).unwrap();
        assert!(!ok.is_call());
        assert_eq!(ok.result_as::<InitializeResult>().unwrap().api_version, 1);

        let err = Message::error(json!(1), code::INITIALIZE_FAILED, "no token");
        assert_eq!(Message::parse(&err.to_line()).unwrap().result_as::<InitializeResult>().unwrap_err().message, "no token");
    }
}
