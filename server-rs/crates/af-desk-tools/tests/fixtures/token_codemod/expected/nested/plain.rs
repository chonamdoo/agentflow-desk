use gpui::{Styled, div, px};

use crate::state::Model;
use crate::theme::{radius, space};
use crate::ui_components::chip;

pub fn cell(model: &Model) -> impl Styled {
    div()
        .gap(px(space::S2U))
        .rounded(px(radius::XS))
        .child(chip(model.name()))
}
