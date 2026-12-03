use af_redact::{MarkerStyle, is_sensitive_key, redact_spans};

pub fn sanitize_text(input: &str) -> String {
    redact_spans(input, MarkerStyle::Static).as_str().to_string()
}

pub fn should_mask_field(key: &str) -> bool {
    is_sensitive_key(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_assertions_may_reference_prefix_literals() {
        let out = sanitize_text("plain text");
        assert!(!out.contains("sk-"));
    }
}
