pub fn is_codebase_gardener_bot(slug: &str, origin_template_id: Option<&str>) -> bool {
    slug == "codebase-gardener" || origin_template_id == Some("codebase-gardener")
}

pub fn default_skill_spec_for_bot(
    slug: &str,
    origin_template_id: Option<&str>,
) -> Option<(&'static str, &'static str)> {
    if is_codebase_gardener_bot(slug, origin_template_id) {
        Some(("codebase-gardener", "1.0.0"))
    } else {
        None
    }
}
