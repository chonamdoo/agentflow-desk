use super::{ModelPrice, price};

pub(crate) const MODELS: &[ModelPrice] = &[
    price("gemini-5-pro", "Gemini 5 Pro", 1.25, 10.0, 0.125, 0.0),
    price("gemini-4-neon", "Gemini 4 Neon", 1.25, 10.0, 0.125, 0.0),
    price("gemini-4-flash", "Gemini 4 Flash", 0.3, 2.5, 0.03, 0.0),
    price("gemini-4-draft", "Gemini 4 Draft", 0.3, 2.5, 0.03, 0.0),
    price("gemini-4", "Gemini 4", 1.25, 10.0, 0.125, 0.0),
    price("gemini-3.8-flash", "Gemini 3.8 Flash", 0.3, 2.5, 0.03, 0.0),
    price("gemini-2.5-pro", "Gemini 2.5 Pro", 1.25, 10.0, 0.125, 0.0),
    price("gemini-2.5-flash", "Gemini 2.5 Flash", 0.3, 2.5, 0.03, 0.0),
];
