use std::fmt;

use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};

#[derive(Debug, Clone, PartialEq)]
pub enum JsValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<JsValue>),
    Object(Vec<(String, JsValue)>),
}

struct ParsedJsValue<const STRICT: bool>(JsValue);

impl<'de, const STRICT: bool> Deserialize<'de> for ParsedJsValue<STRICT> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ValueVisitor<const STRICT: bool>;

        impl<'de, const STRICT: bool> Visitor<'de> for ValueVisitor<STRICT> {
            type Value = ParsedJsValue<STRICT>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                if STRICT {
                    f.write_str("any JSON value without duplicate object keys")
                } else {
                    f.write_str("any JSON value")
                }
            }

            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(ParsedJsValue(JsValue::Null))
            }

            fn visit_bool<E: de::Error>(self, v: bool) -> Result<Self::Value, E> {
                Ok(ParsedJsValue(JsValue::Bool(v)))
            }

            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
                Ok(ParsedJsValue(JsValue::Number(v as f64)))
            }

            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
                Ok(ParsedJsValue(JsValue::Number(v as f64)))
            }

            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Self::Value, E> {
                Ok(ParsedJsValue(JsValue::Number(v)))
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(ParsedJsValue(JsValue::String(v.to_string())))
            }

            fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(ParsedJsValue(JsValue::String(v)))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut items = Vec::new();
                while let Some(ParsedJsValue(item)) = seq.next_element::<ParsedJsValue<STRICT>>()? {
                    items.push(item);
                }
                Ok(ParsedJsValue(JsValue::Array(items)))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut entries: Vec<(String, JsValue)> = Vec::new();
                while let Some((key, ParsedJsValue(value))) =
                    map.next_entry::<String, ParsedJsValue<STRICT>>()?
                {
                    match entries.iter_mut().find(|(k, _)| *k == key) {
                        Some(_) if STRICT => {
                            return Err(de::Error::custom("duplicate object key"));
                        }
                        Some(slot) => slot.1 = value,
                        None => entries.push((key, value)),
                    }
                }
                Ok(ParsedJsValue(JsValue::Object(entries)))
            }
        }

        deserializer.deserialize_any(ValueVisitor::<STRICT>)
    }
}

impl<'de> Deserialize<'de> for JsValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        ParsedJsValue::<false>::deserialize(deserializer).map(|v| v.0)
    }
}

impl JsValue {
    pub fn parse(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }

    pub fn parse_strict(text: &str) -> Option<Self> {
        serde_json::from_str::<ParsedJsValue<true>>(text)
            .ok()
            .map(|v| v.0)
    }

    pub fn get(&self, key: &str) -> Option<&JsValue> {
        match self {
            JsValue::Object(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            JsValue::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn is_array(&self) -> bool {
        matches!(self, JsValue::Array(_))
    }

    pub fn stringify(&self) -> String {
        let mut out = String::new();
        write_value(self, &mut out);
        out
    }
}

fn is_array_index(key: &str) -> Option<u32> {
    if key.is_empty() || key.len() > 10 {
        return None;
    }
    if key.len() > 1 && key.starts_with('0') {
        return None;
    }
    if !key.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    key.parse::<u64>()
        .ok()
        .filter(|n| *n < u64::from(u32::MAX))
        .map(|n| n as u32)
}

fn write_value(value: &JsValue, out: &mut String) {
    match value {
        JsValue::Null => out.push_str("null"),
        JsValue::Bool(true) => out.push_str("true"),
        JsValue::Bool(false) => out.push_str("false"),
        JsValue::Number(n) => out.push_str(&number_to_js(*n)),
        JsValue::String(s) => write_string(s, out),
        JsValue::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_value(item, out);
            }
            out.push(']');
        }
        JsValue::Object(entries) => {
            let mut indexed: Vec<(u32, &(String, JsValue))> = Vec::new();
            let mut named: Vec<&(String, JsValue)> = Vec::new();
            for entry in entries {
                match is_array_index(&entry.0) {
                    Some(idx) => indexed.push((idx, entry)),
                    None => named.push(entry),
                }
            }
            indexed.sort_by_key(|(idx, _)| *idx);
            out.push('{');
            let mut first = true;
            let ordered = indexed.into_iter().map(|(_, entry)| entry).chain(named);
            for (key, val) in ordered {
                if !first {
                    out.push(',');
                }
                first = false;
                write_string(key, out);
                out.push(':');
                write_value(val, out);
            }
            out.push('}');
        }
    }
}

fn write_string(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

pub fn number_to_js(n: f64) -> String {
    if n == 0.0 {
        return "0".to_string();
    }
    if !n.is_finite() {
        return "null".to_string();
    }
    let sign = if n < 0.0 { "-" } else { "" };
    let magnitude = n.abs();
    let shortest = format!("{:e}", magnitude);
    let precision = shortest
        .split_once('e')
        .map_or(0, |(mantissa, _)| {
            mantissa.chars().filter(|c| c.is_ascii_digit()).count()
        })
        .saturating_sub(1);
    let closest = format!("{:.*e}", precision, magnitude);
    let sci = if closest.parse::<f64>().is_ok_and(|v| v == magnitude) {
        closest
    } else {
        shortest
    };
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    let point = exp + 1;
    let body = if k <= point && point <= 21 {
        format!("{digits}{}", "0".repeat((point - k) as usize))
    } else if 0 < point && point <= 21 {
        format!(
            "{}.{}",
            &digits[..point as usize],
            &digits[point as usize..]
        )
    } else if -6 < point && point <= 0 {
        format!("0.{}{digits}", "0".repeat((-point) as usize))
    } else {
        let e = point - 1;
        let exp_text = format!("{}{}", if e < 0 { "-" } else { "+" }, e.abs());
        if k == 1 {
            format!("{digits}e{exp_text}")
        } else {
            format!("{}.{}e{exp_text}", &digits[..1], &digits[1..])
        }
    };
    format!("{sign}{body}")
}
