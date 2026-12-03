use af_redact::redact_spans;

pub fn scrub(input: &str) -> String {
    redact_spans(input)
}
