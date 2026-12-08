fn argv() -> Vec<&'static str> {
    vec!["--fallback-model", "sonnet"]
}

fn split() -> Vec<&'static str> {
    vec!["--", "fallback-model"]
}
