use gpui::{Styled, div, px};

use crate::theme::space;

pub fn strip() -> impl Styled {
    let row = div()
        .w_full()
        .flex()
        .gap(px(space::S2U))
        .p(px(space::S1_5U));
    row
}
