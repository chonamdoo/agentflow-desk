use gpui::{Styled, div, px};

use crate::theme::{ThemePalette, radius, space};

pub fn render(palette: &ThemePalette) -> impl Styled {
    let label = "px(10.0)";
    let raw = r#"px(6.0)"#;
    let quote = ['\'', '"'];
    let limit = px(120.0).max(px(4.0));
    div()
        .gap(px(6.0))
        .px(px(10.0))
        .pt(px(5.0))
        .pb(px(13.0))
        .mt(px(2.0))
        .gap(px(16.0))
        .text_size(px(11.5))
        .text_size(px(12.5))
        .text_size(px(13.0))
        .line_height(px(18.0))
        .line_height(px(19.0))
        .line_height(px(22.0))
        .rounded(px(7.0))
        .rounded(px(6.0))
        .w(px(240.0))
        .w(px(2.0))
        .h(px(1.0))
        .top(px(-2.0))
        .left(px(0.0))
        .gap(px(8.0))
        .pl(px(12.))
        .pr(px(12.00))
        .mb(px(1.2e1))
        .ml(px(12.0_f32))
        .gap(gpui::px(4.0))
        .p(px(space::S2U * 2.0))
        .p_2()
        .px_2p5()
        .gap_1p5()
        .rounded_sm()
        .rounded_md()
        .rounded_lg()
        .rounded_xl()
        .text_xs()
        .text_sm()
        .text_lg()
        .border_2()
        .border_l_2()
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
            .gap(px(12.0))
            .rounded(px(9.0))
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
