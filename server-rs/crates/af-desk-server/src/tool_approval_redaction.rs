use std::sync::Arc;

use af_redact::{is_sensitive_key, is_sensitive_key_value};
use serde_json::{Map, Value};

use crate::command_text_redaction::{
    hide_secret_value, is_option, is_secret_flag, redact_command_text,
};

pub type HideKnownSecrets = Arc<dyn Fn(&str) -> String + Send + Sync>;

pub(crate) struct ToolInputRedactor<'a> {
    pub(crate) hide_known: Option<&'a HideKnownSecrets>,
}

impl ToolInputRedactor<'_> {
    pub(crate) fn text(&self, text: &str) -> String {
        match self.hide_known {
            Some(hide) => redact_command_text(&hide(text)),
            None => redact_command_text(text),
        }
    }

    pub(crate) fn value(&self, value: &Value) -> Value {
        match value {
            Value::Object(fields) => Value::Object(self.fields(fields)),
            Value::Array(items) => Value::Array(self.items(items)),
            Value::String(text) => Value::String(self.text(text)),
            Value::Number(number) => {
                let plain = number.to_string();
                let shown = self.text(&plain);
                if shown == plain {
                    value.clone()
                } else {
                    Value::String(shown)
                }
            }
            Value::Bool(_) | Value::Null => value.clone(),
        }
    }

    fn fields(&self, fields: &Map<String, Value>) -> Map<String, Value> {
        let names_a_secret = ["name", "key"]
            .iter()
            .filter_map(|label| fields.get(*label).and_then(Value::as_str))
            .any(is_sensitive_key);
        fields
            .iter()
            .map(|(key, value)| {
                let secret = match value {
                    Value::String(text) => is_sensitive_key_value(key, text),
                    _ => is_sensitive_key(key),
                };
                let shown = if secret || (names_a_secret && key == "value") {
                    self.hide_leaves(value)
                } else {
                    self.value(value)
                };
                (self.text(key), shown)
            })
            .collect()
    }

    fn items(&self, items: &[Value]) -> Vec<Value> {
        let mut after_secret_flag = false;
        items
            .iter()
            .map(|item| {
                let text = item.as_str().unwrap_or_default();
                let hide = after_secret_flag && !is_option(text);
                after_secret_flag = is_secret_flag(text);
                if hide {
                    self.hide_leaves(item)
                } else {
                    self.value(item)
                }
            })
            .collect()
    }

    fn hide_leaves(&self, value: &Value) -> Value {
        match value {
            Value::Object(fields) => Value::Object(
                fields
                    .iter()
                    .map(|(key, value)| (self.text(key), self.hide_leaves(value)))
                    .collect(),
            ),
            Value::Array(items) => {
                Value::Array(items.iter().map(|item| self.hide_leaves(item)).collect())
            }
            Value::String(text) => Value::String(hide_secret_value(text)),
            Value::Number(number) => Value::String(hide_secret_value(&number.to_string())),
            Value::Bool(_) | Value::Null => value.clone(),
        }
    }
}
