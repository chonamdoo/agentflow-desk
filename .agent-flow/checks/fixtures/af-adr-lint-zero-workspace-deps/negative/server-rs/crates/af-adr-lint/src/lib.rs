use af_redact::redact_spans;

pub fn invalid_dep(input: &str) -> String {
    redact_spans(input)
}
