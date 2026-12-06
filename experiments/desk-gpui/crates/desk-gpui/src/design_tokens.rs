use gpui::{Styled, px};

use crate::theme::{radius, space, type_scale};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Inset {
    pub x: f32,
    pub top: f32,
    pub bottom: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextRole {
    pub size: f32,
    pub line_height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ControlSpec {
    pub height: f32,
    pub pad_x: f32,
    pub gap: f32,
    pub radius: f32,
    pub text: TextRole,
}

pub trait StyledTokens: Styled + Sized {
    fn surface_inset(self, inset: Inset) -> Self {
        self.px(px(inset.x)).pt(px(inset.top)).pb(px(inset.bottom))
    }

    fn text_role(self, role: TextRole) -> Self {
        self.text_size(px(role.size))
            .line_height(px(role.line_height))
    }

    fn control(self, spec: ControlSpec) -> Self {
        self.h(px(spec.height))
            .px(px(spec.pad_x))
            .gap(px(spec.gap))
            .rounded(px(spec.radius))
            .text_role(spec.text)
    }
}

impl<T: Styled> StyledTokens for T {}

pub mod text_role {
    use super::{TextRole, type_scale};

    pub const XS3: TextRole = TextRole {
        size: type_scale::XS3,
        line_height: type_scale::LH_XS3,
    };
    pub const XS2: TextRole = TextRole {
        size: type_scale::XS2,
        line_height: type_scale::LH_XS2,
    };
    pub const UI: TextRole = TextRole {
        size: type_scale::UI,
        line_height: type_scale::LH_UI,
    };
    pub const BODY: TextRole = TextRole {
        size: type_scale::BODY,
        line_height: type_scale::LH_BODY,
    };
    pub const TITLE: TextRole = TextRole {
        size: type_scale::TITLE,
        line_height: type_scale::LH_TITLE,
    };
}

pub mod surface {
    use super::{Inset, space};

    pub const COMPOSER: Inset = Inset {
        x: space::S3_5U,
        top: space::S3U,
        bottom: space::S3U,
    };
    pub const CARD: Inset = Inset {
        x: space::S4U,
        top: space::S3U,
        bottom: space::S3U,
    };
    pub const PANEL: Inset = Inset {
        x: space::S4U,
        top: space::S4U,
        bottom: space::S4U,
    };
    pub const POPOVER: Inset = Inset {
        x: space::S2U,
        top: space::S2U,
        bottom: space::S2U,
    };
    pub const LIST_ROW: Inset = Inset {
        x: space::S3U,
        top: space::S2U,
        bottom: space::S2U,
    };
}

pub mod control {
    use super::{ControlSpec, dim, radius, space, text_role};

    pub const CHIP: ControlSpec = ControlSpec {
        height: dim::CHIP_H,
        pad_x: space::S2U,
        gap: space::S1U,
        radius: radius::PILL,
        text: text_role::XS2,
    };
    pub const BUTTON_SM: ControlSpec = ControlSpec {
        height: dim::CONTROL_SM_H,
        pad_x: space::S2_5U,
        gap: space::S1_5U,
        radius: radius::SM,
        text: text_role::XS2,
    };
    pub const BUTTON_MD: ControlSpec = ControlSpec {
        height: dim::CONTROL_MD_H,
        pad_x: space::S3U,
        gap: space::S1_5U,
        radius: radius::SM,
        text: text_role::UI,
    };
    pub const INPUT: ControlSpec = ControlSpec {
        height: dim::CONTROL_LG_H,
        pad_x: space::S3U,
        gap: space::S2U,
        radius: radius::SM,
        text: text_role::UI,
    };
}

pub mod dim {
    pub const UNSENT_PANEL_MAX_H: f32 = 180.0;
    pub const CHIP_H: f32 = 22.0;
    pub const CONTROL_SM_H: f32 = 24.0;
    pub const CONTROL_MD_H: f32 = 30.0;
    pub const CONTROL_LG_H: f32 = 34.0;
}

#[cfg(test)]
mod tests {
    use gpui::{AbsoluteLength, DefiniteLength, Length, StyleRefinement, Styled, px};

    use super::{StyledTokens, control, dim, surface, text_role};
    use crate::theme::{TYPE_SCALE, radius, space, type_scale};

    #[derive(Default)]
    struct TestStyled(StyleRefinement);

    impl Styled for TestStyled {
        fn style(&mut self) -> &mut StyleRefinement {
            &mut self.0
        }
    }

    #[test]
    fn surface_and_text_roles_reference_theme_scales() {
        assert_eq!(surface::COMPOSER.x, space::S3_5U);
        assert_eq!(surface::COMPOSER.top, space::S3U);
        assert_eq!(surface::COMPOSER.bottom, space::S3U);
        assert_eq!(
            (text_role::UI.size, text_role::UI.line_height),
            (type_scale::UI, type_scale::LH_UI)
        );
        for role in [
            text_role::XS3,
            text_role::XS2,
            text_role::UI,
            text_role::BODY,
            text_role::TITLE,
        ] {
            assert!(TYPE_SCALE.contains(&(role.size, role.line_height)));
        }
    }

    #[test]
    fn styled_tokens_apply_exact_pixel_values() {
        let mut container = TestStyled::default().surface_inset(surface::COMPOSER);
        let style = container.style();
        assert_eq!(
            style.padding.left,
            Some(DefiniteLength::Absolute(AbsoluteLength::Pixels(px(
                space::S3_5U
            ))))
        );
        assert_eq!(
            style.padding.top,
            Some(DefiniteLength::Absolute(AbsoluteLength::Pixels(px(
                space::S3U
            ))))
        );
        assert_eq!(
            style.padding.bottom,
            Some(DefiniteLength::Absolute(AbsoluteLength::Pixels(px(
                space::S3U
            ))))
        );

        let mut btn = TestStyled::default().control(control::BUTTON_SM);
        let btn_style = btn.style();
        assert_eq!(
            btn_style.size.height,
            Some(Length::Definite(DefiniteLength::Absolute(
                AbsoluteLength::Pixels(px(dim::CONTROL_SM_H))
            )))
        );
        assert_eq!(
            btn_style.corner_radii.top_left,
            Some(AbsoluteLength::Pixels(px(radius::SM)))
        );
        assert_eq!(dim::UNSENT_PANEL_MAX_H, 180.0);
    }
}
