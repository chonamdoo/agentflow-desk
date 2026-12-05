use gpui::{Styled, div, px};

use crate::theme::space;

pub fn strip() -> impl Styled {
    let row = div().w_full().flex().gap(px(8.0)).p(px(6.0));
    row
}
