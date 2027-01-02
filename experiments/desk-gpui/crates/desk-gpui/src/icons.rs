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

pub(crate) fn provider_mark_with_ring(
    id: &str,
    size: f32,
    palette: &crate::theme::ThemePalette,
) -> gpui::AnyElement {
    use crate::theme::{border, radius};
    use gpui::{IntoElement, rgb, rgba};
    let mut wrap = div()
        .size(px(size))
        .flex_shrink_0()
        .rounded(px(radius::XS))
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .text_color(rgb(palette.fg2))
        .child(provider_mark(id, size));
    if (palette.mkl & 0xff) != 0 {
        wrap = wrap
            .border(px(border::HAIRLINE))
            .border_color(rgba(palette.mkl));
    }
    wrap.into_any_element()
}
