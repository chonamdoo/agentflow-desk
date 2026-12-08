fn argv(fallback_models: &[String]) -> String {
    let turn = format!("{}:codex-fallback-model", fallback_models.len());
    turn
}
