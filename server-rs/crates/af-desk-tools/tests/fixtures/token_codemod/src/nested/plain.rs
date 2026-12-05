use gpui::{Styled, div, px};

use crate::state::Model;
use crate::ui_components::chip;

pub fn cell(model: &Model) -> impl Styled {
    div()
        .gap(px(8.0))
        .rounded(px(5.0))
        .child(chip(model.name()))
}
