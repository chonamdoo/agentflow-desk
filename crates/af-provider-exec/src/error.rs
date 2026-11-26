use std::collections::BTreeMap;

use crate::json::JsonValue;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecError {
    pub code: &'static str,
    pub message: String,
    pub exit_code: i32,
    pub details: BTreeMap<String, JsonValue>,
}

impl ExecError {
    pub fn invalid_args(message: impl Into<String>) -> Self {
        Self::new("invalid_args", message, 2)
    }

    pub fn io(message: impl Into<String>) -> Self {
        Self::new("io_error", message, 1)
    }

    pub fn new(code: &'static str, message: impl Into<String>, exit_code: i32) -> Self {
        Self::new_owned(code, message.into(), exit_code)
    }

    #[inline(never)]
    fn new_owned(code: &'static str, message: String, exit_code: i32) -> Self {
        Self {
            code,
            message,
            exit_code,
            details: BTreeMap::new(),
        }
    }

    pub fn with_detail(self, key: impl Into<String>, value: JsonValue) -> Self {
        self.insert_detail(key.into(), value)
    }

    #[inline(never)]
    fn insert_detail(mut self, key: String, value: JsonValue) -> Self {
        self.details.insert(key, value);
        self
    }

    pub fn to_json(&self) -> JsonValue {
        let mut map = self.details.clone();
        map.insert("ok".to_string(), JsonValue::Bool(false));
        map.insert("code".to_string(), JsonValue::String(self.code.to_string()));
        map.insert(
            "message".to_string(),
            JsonValue::String(self.message.clone()),
        );
        JsonValue::Object(map)
    }
}

pub type ExecResult<T> = Result<T, ExecError>;
