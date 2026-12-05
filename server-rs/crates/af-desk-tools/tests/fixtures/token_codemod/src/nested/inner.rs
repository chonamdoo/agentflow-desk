use gpui::{Styled, div, px};

use crate::theme::space;

pub fn row() -> impl Styled {
    div()
        .p(px(14.0))
        .gap(px(2.))
        .text_size(px(12.0))
        .child(super::label())
}
