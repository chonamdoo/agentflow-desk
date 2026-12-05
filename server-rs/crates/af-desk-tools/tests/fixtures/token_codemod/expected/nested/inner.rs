use gpui::{Styled, div, px};

use crate::theme::space;

pub fn row() -> impl Styled {
    div()
        .p(px(space::S3_5U))
        .gap(px(space::S0_5U))
        .text_size(px(crate::theme::type_scale::legacy::T12))
        .child(super::label())
}
