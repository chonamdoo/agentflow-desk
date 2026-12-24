pub(crate) mod anthropic;
pub(crate) mod google;
pub(crate) mod openai;

/// One bundled list price, in US dollars per million tokens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelPrice {
    pub model: &'static str,
    pub label: &'static str,
    pub input_per_m_tok: f64,
    pub output_per_m_tok: f64,
    pub cache_read_per_m_tok: f64,
    pub cache_write_per_m_tok: f64,
}

const fn price(
    model: &'static str,
    label: &'static str,
    input_per_m_tok: f64,
    output_per_m_tok: f64,
    cache_read_per_m_tok: f64,
    cache_write_per_m_tok: f64,
) -> ModelPrice {
    ModelPrice {
        model,
        label,
        input_per_m_tok,
        output_per_m_tok,
        cache_read_per_m_tok,
        cache_write_per_m_tok,
    }
}
