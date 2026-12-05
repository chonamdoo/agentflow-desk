use gpui::{Styled, px};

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

pub mod surface {
    use super::Inset;
    use crate::theme::space;

    pub const COMPOSER: Inset = Inset {
        x: space::S3_5U,
        top: space::S3U,
        bottom: space::S3U,
    };
}

pub mod text_role {
    use super::TextRole;
    use crate::theme::type_scale;

    pub const HERO: TextRole = TextRole {
        size: type_scale::HERO,
        line_height: type_scale::LH_HERO,
    };
    pub const DISPLAY: TextRole = TextRole {
        size: type_scale::DISPLAY,
        line_height: type_scale::LH_DISPLAY,
    };
    pub const H2: TextRole = TextRole {
        size: type_scale::H2,
        line_height: type_scale::LH_H2,
    };
    pub const TITLE: TextRole = TextRole {
        size: type_scale::TITLE,
        line_height: type_scale::LH_TITLE,
    };
    pub const BODY: TextRole = TextRole {
        size: type_scale::BODY,
        line_height: type_scale::LH_BODY,
    };
    pub const UI: TextRole = TextRole {
        size: type_scale::UI,
        line_height: type_scale::LH_UI,
    };
    pub const XS2: TextRole = TextRole {
        size: type_scale::XS2,
        line_height: type_scale::LH_XS2,
    };
    pub const XS3: TextRole = TextRole {
        size: type_scale::XS3,
        line_height: type_scale::LH_XS3,
    };
}

pub mod dim {
    pub const UNSENT_PANEL_MAX_H: f32 = 180.0;
}

pub trait TokenStyled: Styled + Sized {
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

impl<E: Styled> TokenStyled for E {}

#[cfg(test)]
mod tests {
    use gpui::{AbsoluteLength, DefiniteLength, Length, StyleRefinement};

    use super::*;
    use crate::theme::{TYPE_SCALE, radius, space};

    #[derive(Default)]
    struct Probe(StyleRefinement);

    impl Styled for Probe {
        fn style(&mut self) -> &mut StyleRefinement {
            &mut self.0
        }
    }

    fn definite(value: f32) -> Option<DefiniteLength> {
        Some(px(value).into())
    }

    #[test]
    fn surface_inset_pads_inner_edge_with_token_values() {
        let mut element = Probe::default().surface_inset(surface::COMPOSER);
        let style = element.style();
        assert_eq!(style.padding.left, definite(14.0));
        assert_eq!(style.padding.right, definite(14.0));
        assert_eq!(style.padding.top, definite(12.0));
        assert_eq!(style.padding.bottom, definite(12.0));
        assert_eq!(surface::COMPOSER.x, space::S3_5U);
        assert_eq!(surface::COMPOSER.top, space::S3U);
        assert_eq!(surface::COMPOSER.bottom, space::S3U);
    }

    #[test]
    fn text_roles_cover_every_type_scale_pair() {
        let roles = [
            text_role::XS3,
            text_role::XS2,
            text_role::UI,
            text_role::BODY,
            text_role::TITLE,
            text_role::H2,
            text_role::DISPLAY,
            text_role::HERO,
        ];
        for (role, (size, line_height)) in roles.iter().zip(TYPE_SCALE) {
            assert_eq!((role.size, role.line_height), (size, line_height));
        }

        let mut element = Probe::default().text_role(text_role::UI);
        let text = element.style().text.clone().expect("text style");
        assert_eq!(text.font_size, Some(AbsoluteLength::Pixels(px(12.5))));
        assert_eq!(text.line_height, definite(18.0));
    }

    #[test]
    fn control_applies_height_padding_gap_radius_and_text() {
        let spec = ControlSpec {
            height: 28.0,
            pad_x: space::S2_5U,
            gap: space::S1_5U,
            radius: radius::SM,
            text: text_role::UI,
        };
        let mut element = Probe::default().control(spec);
        let style = element.style();
        assert_eq!(style.size.height, Some(Length::Definite(px(28.0).into())));
        assert_eq!(style.padding.left, definite(10.0));
        assert_eq!(style.padding.right, definite(10.0));
        assert_eq!(style.gap.width, definite(6.0));
        assert_eq!(
            style.corner_radii.top_left,
            Some(AbsoluteLength::Pixels(px(7.0)))
        );
        let text = style.text.clone().expect("text style");
        assert_eq!(text.font_size, Some(AbsoluteLength::Pixels(px(12.5))));
        assert_eq!(dim::UNSENT_PANEL_MAX_H, 180.0);
    }
}
