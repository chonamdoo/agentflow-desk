pub use desk_ui_kit::icons::*;

use std::sync::{Arc, LazyLock};

use gpui::{ParentElement, Styled, div, px};

pub(crate) fn provider_mark(id: &str, size: f32) -> gpui::AnyElement {
    use crate::theme::type_scale;
    use gpui::IntoElement;
    macro_rules! logo {
        ($kind:ident,$name:literal) => {{
            static IMAGE: LazyLock<Arc<gpui::Image>> = LazyLock::new(|| {
                Arc::new(gpui::Image::from_bytes(
                    gpui::ImageFormat::$kind,
                    include_bytes!(concat!(
                        "../../../../../design/ui/agentflow/assets/brands/",
                        $name
                    ))
                    .to_vec(),
                ))
            });
            gpui::img(Arc::clone(&IMAGE))
                .size(px(size))
                .into_any_element()
        }};
    }
    match id {
        "claude" => logo!(Png, "Claude.png"),
        "agy" => logo!(Png, "AGY.png"),
        "codex" => logo!(Webp, "Codex.webp"),
        "gemini" => logo!(Png, "Gemini.png"),
        _ => div()
            .text_size(px(type_scale::XS2))
            .child(id.chars().take(1).collect::<String>().to_uppercase())
            .into_any_element(),
    }
}
