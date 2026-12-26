use gpui::{Div, Hsla, ParentElement, Styled, div, px, rgb};

use crate::bot_avatars::composite_group_avatar_slots;
use crate::icons::{IconName, icon_svg};
use crate::theme::{ThemePalette, border, component_size, nara_layout, radius, space, type_scale};

use super::NaraDisplayLang;

pub const NARA_LIMIT_SWITCH_REASON: &str = "구독 계정은 저절로 바꾸지 않아요. 한도가 차면 작업을 멈춰요. 이어서 하려면 계정이나 모델을 직접 골라 주세요.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NaraBotFaceShape {
    Circle,
    Drop,
    Tri,
    Cloud,
}

impl NaraBotFaceShape {
    pub const ALL: [NaraBotFaceShape; 4] = [Self::Circle, Self::Drop, Self::Tri, Self::Cloud];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Circle => "circle",
            Self::Drop => "drop",
            Self::Tri => "tri",
            Self::Cloud => "cloud",
        }
    }

    pub const fn label(self, lang: NaraDisplayLang) -> &'static str {
        match (self, lang) {
            (Self::Circle, NaraDisplayLang::Ko) => "원형",
            (Self::Circle, NaraDisplayLang::En) => "Circle",
            (Self::Drop, NaraDisplayLang::Ko) => "물방울",
            (Self::Drop, NaraDisplayLang::En) => "Drop",
            (Self::Tri, NaraDisplayLang::Ko) => "삼각",
            (Self::Tri, NaraDisplayLang::En) => "Triangle",
            (Self::Cloud, NaraDisplayLang::Ko) => "구름",
            (Self::Cloud, NaraDisplayLang::En) => "Cloud",
        }
    }

    pub const fn icon(self) -> IconName {
        match self {
            Self::Circle => IconName::BotCharacter,
            Self::Drop => IconName::BotDrop,
            Self::Tri => IconName::BotTri,
            Self::Cloud => IconName::BotCloud,
        }
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

pub fn resolve_bot_face_identity(seed: &str) -> (NaraBotFaceShape, usize) {
    let lower = seed.trim().to_ascii_lowercase();
    if lower.contains("chief") || lower.contains("shield") {
        return (NaraBotFaceShape::Tri, 6);
    }
    if lower.contains("finance") || lower.contains("recon") {
        return (NaraBotFaceShape::Drop, 2);
    }
    if lower.contains("research") || lower.contains("watch") {
        return (NaraBotFaceShape::Cloud, 5);
    }
    if lower.contains("coder") || lower.contains("bridge") {
        return (NaraBotFaceShape::Circle, 1);
    }
    let key = if lower.is_empty() {
        "nara-bot"
    } else {
        lower.as_str()
    };
    let hash = fnv1a_64(key.as_bytes()) as usize;
    (
        NaraBotFaceShape::ALL[hash % NaraBotFaceShape::ALL.len()],
        hash % 7,
    )
}

pub fn nara_bot_face_shaped(
    shape: NaraBotFaceShape,
    hue_slot: usize,
    size_px: f32,
    palette: &ThemePalette,
) -> Div {
    let color_hex = palette.agents[hue_slot % palette.agents.len()];
    div()
        .size(px(size_px))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(icon_svg(shape.icon(), size_px, Hsla::from(rgb(color_hex))))
}

pub fn nara_bot_face(seed: &str, size_px: f32, palette: &ThemePalette) -> Div {
    let (shape, hue_slot) = resolve_bot_face_identity(seed);
    nara_bot_face_shaped(shape, hue_slot, size_px, palette)
}

fn render_status_pip(size_px: f32, pip_hex: u32, ground_hex: u32) -> Div {
    let pip_px = if size_px >= component_size::AVATAR_MD {
        nara_layout::STATUS_DOT_PX
    } else {
        space::S1_5U
    };
    div()
        .absolute()
        .right(px(nara_layout::ZERO_PX))
        .bottom(px(nara_layout::ZERO_PX))
        .size(px(pip_px))
        .rounded(px(radius::PILL))
        .bg(rgb(pip_hex))
        .border(px(border::HAIRLINE))
        .border_color(rgb(ground_hex))
}

pub fn nara_bot_face_with_status(
    seed: &str,
    size_px: f32,
    status_hex: Option<u32>,
    ground_hex: u32,
    palette: &ThemePalette,
) -> Div {
    let mut wrap = div()
        .relative()
        .size(px(size_px))
        .flex_shrink_0()
        .child(nara_bot_face(seed, size_px, palette));
    if let Some(pip_hex) = status_hex {
        wrap = wrap.child(render_status_pip(size_px, pip_hex, ground_hex));
    }
    wrap
}

pub fn nara_group_faces(
    seeds: &[&str],
    size_px: f32,
    ground_hex: u32,
    palette: &ThemePalette,
) -> Div {
    nara_group_faces_with_status(seeds, size_px, None, ground_hex, palette)
}

pub fn nara_group_faces_with_status(
    seeds: &[&str],
    size_px: f32,
    status_hex: Option<u32>,
    ground_hex: u32,
    palette: &ThemePalette,
) -> Div {
    let visible: Vec<&str> = seeds.iter().copied().take(3).collect();
    if visible.is_empty() {
        let mut empty = div()
            .relative()
            .size(px(size_px))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .child(icon_svg(
                IconName::Bots,
                size_px.min(component_size::ICON_MD),
                Hsla::from(rgb(palette.fg3)),
            ));
        if let Some(pip_hex) = status_hex {
            empty = empty.child(render_status_pip(size_px, pip_hex, ground_hex));
        }
        return empty;
    }
    if visible.len() == 1 {
        return nara_bot_face_with_status(visible[0], size_px, status_hex, ground_hex, palette);
    }
    let slots = composite_group_avatar_slots(visible.len(), size_px);
    let mut cluster = div().relative().size(px(size_px)).flex_shrink_0();
    for (seed, slot) in visible.into_iter().zip(slots) {
        cluster = cluster.child(
            div()
                .absolute()
                .left(px(slot.x))
                .top(px(slot.y))
                .size(px(slot.diameter))
                .rounded(px(radius::PILL))
                .bg(rgb(ground_hex))
                .flex()
                .items_center()
                .justify_center()
                .child(nara_bot_face(seed, slot.diameter, palette)),
        );
    }
    if let Some(pip_hex) = status_hex {
        cluster = cluster.child(render_status_pip(size_px, pip_hex, ground_hex));
    }
    cluster
}

pub fn nara_limit_switch_reason(palette: &ThemePalette) -> Div {
    div()
        .w_full()
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .text_color(rgb(palette.fg3))
        .child(NARA_LIMIT_SWITCH_REASON)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{DARK_PALETTE, LIGHT_PALETTE};

    #[test]
    fn nara_bot_face_shapes_cover_four_distinct_variants() {
        let mut slugs = std::collections::HashSet::new();
        for shape in NaraBotFaceShape::ALL {
            assert!(slugs.insert(shape.slug()));
        }
        assert_eq!(slugs.len(), 4);
        assert!(slugs.contains("circle"));
        assert!(slugs.contains("drop"));
        assert!(slugs.contains("tri"));
        assert!(slugs.contains("cloud"));
    }

    #[test]
    fn nara_bot_face_identity_maps_roles_and_stays_in_palette_bounds() {
        assert_eq!(
            resolve_bot_face_identity("chief-bot").0,
            NaraBotFaceShape::Tri
        );
        assert_eq!(
            resolve_bot_face_identity("finance-recon").0,
            NaraBotFaceShape::Drop
        );
        assert_eq!(
            resolve_bot_face_identity("research-watch").0,
            NaraBotFaceShape::Cloud
        );
        assert_eq!(
            resolve_bot_face_identity("coder-bridge").0,
            NaraBotFaceShape::Circle
        );
        for seed in [
            "",
            "alpha",
            "beta",
            "입금 봇",
            "chief",
            "finance",
            "research",
            "coder",
        ] {
            let (shape_a, slot_a) = resolve_bot_face_identity(seed);
            let (shape_b, slot_b) = resolve_bot_face_identity(seed);
            assert_eq!(shape_a, shape_b);
            assert_eq!(slot_a, slot_b);
            assert!(slot_a < DARK_PALETTE.agents.len());
            assert!(slot_a < LIGHT_PALETTE.agents.len());
        }
    }

    #[test]
    fn nara_limit_switch_reason_explains_manual_switch() {
        assert!(NARA_LIMIT_SWITCH_REASON.contains("구독 계정"));
        assert!(NARA_LIMIT_SWITCH_REASON.contains("직접 골라"));
    }
}
