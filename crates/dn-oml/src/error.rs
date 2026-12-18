//! The OML error body (OML §4.9): the OpenAI error shape, with OML details in `oml`.

use serde_json::{Map, Value, json};

/// The most characters of an app-sent name echoed back in `param` or `message`.
pub const MAX_ECHOED_PARAM_CHARS: usize = 64;

/// `s`, cut to at most `max` characters, with `…` when cut.
pub(crate) fn truncate(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

/// The §4.9 error types this host answers with. Only the ones it uses are listed; the rest
/// arrive with the endpoints that need them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorType {
    InvalidRequest,
    ManifestInvalid,
    UnsupportedParameter,
    GrantRevoked,
    PayloadTooLarge,
    Internal,
}

impl ErrorType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalid_request",
            Self::ManifestInvalid => "manifest_invalid",
            Self::UnsupportedParameter => "unsupported_parameter",
            Self::GrantRevoked => "grant_revoked",
            Self::PayloadTooLarge => "payload_too_large",
            Self::Internal => "internal",
        }
    }

    /// The HTTP status §4.9 gives the type.
    pub fn status(self) -> u16 {
        match self {
            Self::InvalidRequest | Self::ManifestInvalid | Self::UnsupportedParameter => 400,
            Self::GrantRevoked => 401,
            Self::PayloadTooLarge => 413,
            Self::Internal => 500,
        }
    }
}

/// One error answer. `message` never holds the person's data, another app's data or file
/// paths (OML §4.9).
#[derive(Clone, Debug, PartialEq)]
pub struct ApiError {
    pub kind: ErrorType,
    pub status: u16,
    pub code: String,
    pub message: String,
    pub param: Option<String>,
    pub oml: Map<String, Value>,
}

impl ApiError {
    /// An error with the type's own status and `code` equal to the type.
    pub fn new(kind: ErrorType, message: impl Into<String>) -> Self {
        Self {
            kind,
            status: kind.status(),
            code: kind.as_str().to_string(),
            message: message.into(),
            param: None,
            oml: Map::new(),
        }
    }

    /// Sets `param`, cut to [`MAX_ECHOED_PARAM_CHARS`] characters.
    pub fn with_param(mut self, param: impl Into<String>) -> Self {
        self.param = Some(truncate(&param.into(), MAX_ECHOED_PARAM_CHARS));
        self
    }

    /// Echoes at most [`MAX_ECHOED_PARAM_CHARS`] characters of the parameter's name.
    pub fn unsupported_parameter(param: &str) -> Self {
        let param = truncate(param, MAX_ECHOED_PARAM_CHARS);
        let param = param.as_str();
        Self::new(
            ErrorType::UnsupportedParameter,
            format!("This host does not support the parameter `{param}` here."),
        )
        .with_param(param)
    }

    /// A path this host knows from the specification but doesn't serve yet. §4.9 has no
    /// type for it, so it is `internal` with HTTP 501, `code` `not_implemented` and the
    /// reason in `oml.reason`, so an app can tell it from a failure.
    pub fn not_implemented(reason: &'static str, message: &'static str) -> Self {
        let mut e = Self::new(ErrorType::Internal, message);
        e.status = 501;
        e.code = "not_implemented".into();
        e.oml.insert("reason".into(), Value::String(reason.into()));
        e
    }

    /// The JSON body: `{"error": {type, code, message, param, oml?}}`.
    pub fn body(&self) -> Value {
        let mut error = json!({
            "type": self.kind.as_str(),
            "code": self.code,
            "message": self.message,
            "param": self.param,
        });
        if !self.oml.is_empty() {
            error["oml"] = Value::Object(self.oml.clone());
        }
        json!({ "error": error })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_has_the_openai_shape_with_oml_details() {
        let e = ApiError::unsupported_parameter("limit");
        assert_eq!(e.status, 400);
        assert_eq!(
            e.body(),
            json!({"error": {
                "type": "unsupported_parameter",
                "code": "unsupported_parameter",
                "message": "This host does not support the parameter `limit` here.",
                "param": "limit",
            }})
        );
        let e = ApiError::not_implemented("needs_inference_queue", "Not yet.");
        assert_eq!(e.status, 501);
        assert_eq!(e.body()["error"]["type"], "internal");
        assert_eq!(e.body()["error"]["code"], "not_implemented");
        assert_eq!(e.body()["error"]["param"], Value::Null);
        assert_eq!(e.body()["error"]["oml"]["reason"], "needs_inference_queue");
    }

    #[test]
    fn echoed_names_are_truncated() {
        let long = "p".repeat(500);
        let e = ApiError::unsupported_parameter(&long);
        let param = e.param.unwrap();
        assert_eq!(param.chars().count(), MAX_ECHOED_PARAM_CHARS + 1);
        assert!(param.ends_with('…'));
        assert!(e.message.len() < 200);
        assert_eq!(truncate("éé", 1), "é…");
        assert_eq!(truncate("ab", 2), "ab");
    }

    #[test]
    fn statuses_follow_the_table() {
        for (t, s) in [
            (ErrorType::InvalidRequest, 400),
            (ErrorType::ManifestInvalid, 400),
            (ErrorType::UnsupportedParameter, 400),
            (ErrorType::GrantRevoked, 401),
            (ErrorType::PayloadTooLarge, 413),
            (ErrorType::Internal, 500),
        ] {
            assert_eq!(t.status(), s, "{}", t.as_str());
        }
    }
}
