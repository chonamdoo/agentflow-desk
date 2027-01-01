//! Structural reading of a torn JSON line (design §5 `provider.error` rule
//! (iv)): the *top-level* `type` of an event — and of its `event` object —
//! found by a token scan of the prefix that survived. Body text never
//! counts: `"assistant"` inside a string value, a nested object's `type` or
//! an incomplete string is not a type.

/// What a (possibly truncated) JSON object prefix says about its types.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Types {
    /// The complete string value of the top-level `type` key.
    pub top: Option<String>,
    /// The complete string value of `event.type` (the top-level `event`).
    pub event: Option<String>,
}

struct Scanner<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Scanner<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn eat(&mut self, byte: u8) -> Option<()> {
        self.ws();
        (self.peek()? == byte).then(|| self.at += 1)
    }

    /// A complete string token; escapes are kept verbatim (types are plain
    /// ASCII names, so an escaped name never matches one).
    fn string(&mut self) -> Option<&[u8]> {
        self.eat(b'"')?;
        let start = self.at;
        loop {
            match self.peek()? {
                b'"' => {
                    let token = &self.bytes[start..self.at];
                    self.at += 1;
                    return Some(token);
                }
                b'\\' => self.at += 2,
                _ => self.at += 1,
            }
        }
    }

    /// Skip one complete value; `None` when the prefix ends inside it.
    fn skip_value(&mut self) -> Option<()> {
        self.ws();
        match self.peek()? {
            b'"' => self.string().map(|_| ()),
            b'{' | b'[' => {
                let mut depth = 0usize;
                loop {
                    match self.peek()? {
                        b'"' => {
                            self.string()?;
                            continue;
                        }
                        b'{' | b'[' => depth += 1,
                        b'}' | b']' => {
                            depth -= 1;
                            if depth == 0 {
                                self.at += 1;
                                return Some(());
                            }
                        }
                        _ => {}
                    }
                    self.at += 1;
                }
            }
            _ => {
                let start = self.at;
                while matches!(self.peek(), Some(b) if b.is_ascii_alphanumeric() || b"+-.".contains(&b))
                {
                    self.at += 1;
                }
                // A scalar is complete only when a delimiter follows it.
                (self.at > start && self.peek().is_some()).then_some(())
            }
        }
    }

    /// Scan one object; collect its `type` and, if wanted, `event.type`.
    fn object(&mut self, want_event: bool, types: &mut Types) -> Option<()> {
        self.eat(b'{')?;
        loop {
            self.ws();
            if self.peek()? == b'}' {
                return Some(());
            }
            let key = self.string()?.to_vec();
            self.eat(b':')?;
            self.ws();
            match (key.as_slice(), self.peek()?) {
                (b"type", b'"') => {
                    let value = String::from_utf8_lossy(self.string()?).into_owned();
                    let slot = if want_event {
                        &mut types.top
                    } else {
                        &mut types.event
                    };
                    slot.get_or_insert(value);
                }
                (b"event", b'{') if want_event => {
                    let mut inner = Types::default();
                    let done = self.object(false, &mut inner);
                    if types.event.is_none() {
                        types.event = inner.event;
                    }
                    done?;
                }
                _ => self.skip_value()?,
            }
            self.ws();
            match self.peek()? {
                b',' => self.at += 1,
                b'}' => return Some(()),
                _ => return None,
            }
        }
    }
}

/// The types an object prefix states before it ends or breaks.
pub fn types(prefix: &[u8]) -> Types {
    let mut types = Types::default();
    let _ = Scanner {
        bytes: prefix,
        at: 0,
    }
    .object(true, &mut types);
    types
}

#[cfg(test)]
mod tests {
    use super::*;

    fn top(text: &str) -> Option<String> {
        types(text.as_bytes()).top
    }

    #[test]
    fn finds_the_top_level_type_anywhere_in_the_prefix() {
        assert_eq!(
            top(r#"{"type": "assistant", "message": {"#).as_deref(),
            Some("assistant")
        );
        assert_eq!(
            top(r#"{"a": [1, {"type": "x"}], "b": "}", "type": "assistant""#).as_deref(),
            Some("assistant")
        );
        assert_eq!(
            top(r#"{"message": {"type": "assistant"}, "type": "user", "x": 1"#).as_deref(),
            Some("user")
        );
    }

    #[test]
    fn body_text_and_incomplete_tokens_are_not_types() {
        for text in [
            r#"{"type": "user", "content": "assistant""#,
            r#"{"message": {"type": "assistant", "content": "assistant"}, "type": "us"#,
            r#"{"x": "{\"type\": \"assistant\"", "y":"#,
            r#"{"type": "assist"#,
            r#"{"typ"#,
            r#"["assistant"]"#,
            r#""type": "assistant""#,
        ] {
            assert_ne!(top(text).as_deref(), Some("assistant"), "{text}");
        }
    }

    #[test]
    fn reads_the_event_type_of_a_stream_event() {
        let t = types(
            br#"{"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"te"#,
        );
        assert_eq!(t.top.as_deref(), Some("stream_event"));
        assert_eq!(t.event.as_deref(), Some("content_block_delta"));
        let t = types(
            br#"{"event": {"delta": {"type": "x"}, "type": "ping"}, "type": "stream_event"}"#,
        );
        assert_eq!(t.event.as_deref(), Some("ping"));
        let t = types(br#"{"type": "stream_event", "event": {"type": "message_st"#);
        assert_eq!(t.event, None);
    }

    #[test]
    fn hostile_prefixes_do_not_panic() {
        for text in [
            "",
            "{",
            "{\"",
            "{\"a\":",
            "{\"a\": [[[[",
            "{\"a\": \"\\",
            "}}}",
            "{\"a\": 1e",
        ] {
            let _ = types(text.as_bytes());
        }
    }
}
