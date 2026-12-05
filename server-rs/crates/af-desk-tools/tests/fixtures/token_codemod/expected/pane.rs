use gpui::{Styled, div, px};

use crate::theme::{ThemePalette, radius, space};

pub fn render(palette: &ThemePalette) -> impl Styled {
    let label = "px(10.0)";
    let raw = r#"px(6.0)"#;
    let limit = px(120.0).max(px(4.0));
    div()
        .gap(px(space::S1_5U))
        .px(px(space::S2_5U))
        .pt(px(space::legacy::PX5))
        .pb(px(space::legacy::PX13))
        .mt(px(space::S0_5U))
        .gap(px(16.0))
        .text_size(px(crate::theme::type_scale::legacy::T11_5))
        .text_size(px(crate::theme::type_scale::UI))
        .text_size(px(13.0))
        .line_height(px(crate::theme::type_scale::LH_UI))
        .line_height(px(22.0))
        .rounded(px(radius::SM))
        .rounded(px(6.0))
        .w(px(240.0))
        .h(px(crate::theme::border::HAIRLINE))
        .top(px(-2.0))
        .left(px(0.0))
        .gap(px(space::S2U))
        .p(px(space::S2U * 2.0))
        .p_2()
        .rounded_md()
        .text_xs()
        .border_2()
        .min_w(px(14.0))
        .max_h(limit)
        .child(label)
        .child(raw)
        .child(palette.name())
}

mod inner {
    use gpui::{Styled, div, px};

    pub fn chip() -> impl Styled {
        div()
            .gap(px(crate::theme::space::S3U))
            .rounded(px(crate::theme::radius::MD))
            .child(super::render_label())
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Styled, div, px};

    #[test]
    fn keeps_test_literals() {
        let _ = div().gap(px(6.0));
    }
}
