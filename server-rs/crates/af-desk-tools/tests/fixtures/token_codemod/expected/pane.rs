use gpui::{Styled, div, px};

use crate::theme::{ThemePalette, border, radius, space, type_scale};

pub fn render(palette: &ThemePalette) -> impl Styled {
    let label = "px(10.0)";
    let raw = r#"px(6.0)"#;
    let quote = ['\'', '"'];
    let limit = px(120.0).max(px(4.0));
    div()
        .gap(px(space::S1_5U))
        .px(px(space::S2_5U))
        .pt(px(space::legacy::PX5))
        .pb(px(space::legacy::PX13))
        .mt(px(space::S0_5U))
        .gap(px(16.0))
        .text_size(px(type_scale::legacy::T11_5))
        .text_size(px(type_scale::UI))
        .text_size(px(13.0))
        .line_height(px(type_scale::LH_UI))
        .line_height(px(type_scale::legacy::LH_19))
        .line_height(px(22.0))
        .rounded(px(radius::SM))
        .rounded(px(radius::legacy::R6))
        .w(px(240.0))
        .w(px(2.0))
        .h(px(border::HAIRLINE))
        .top(px(-2.0))
        .left(px(0.0))
        .gap(px(space::S2U))
        .pl(px(space::S3U))
        .pr(px(space::S3U))
        .mb(px(space::S3U))
        .ml(px(space::S3U))
        .gap(gpui::px(space::S1U))
        .p(px(space::S2U * 2.0))
        .p(px(space::S2U))
        .px(px(space::S2_5U))
        .gap(px(space::S1_5U))
        .rounded(px(radius::legacy::R4))
        .rounded(px(radius::legacy::R6))
        .rounded(px(radius::legacy::R8))
        .rounded(px(radius::LG))
        .text_size(px(type_scale::legacy::T12))
        .text_size(px(type_scale::BODY))
        .text_lg()
        .border(px(border::THICK))
        .border_l(px(border::THICK))
        .w_2()
        .min_w(px(14.0))
        .max_h(limit)
        .child(label)
        .child(raw)
        .child(quote.len().to_string())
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
fn probe() -> impl Styled {
    div().gap(px(6.0))
}

#[cfg(test)]
mod tests {
    use gpui::{Styled, div, px};

    #[test]
    fn keeps_test_literals() {
        let _ = div().gap(px(6.0));
    }
}
