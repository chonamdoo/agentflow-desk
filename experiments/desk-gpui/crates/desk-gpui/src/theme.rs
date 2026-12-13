#![allow(dead_code)]

use gpui::{
    BoxShadow, Div, FontWeight, Hsla, IntoElement, ParentElement, Rgba, SharedString, Styled, div,
    point, px, rgb, rgba,
};

pub(crate) const SIDEBAR_WIDTH_PX: f32 = 260.0;
pub const BRAND_AMBER_HEX: u32 = 0xf5a93c;
pub const BRAND_TILE_BG_HEX: u32 = 0x0b0d12;

#[cfg(target_os = "macos")]
pub const MONO_FONT_FAMILY: &str = "Menlo";
#[cfg(target_os = "windows")]
pub const MONO_FONT_FAMILY: &str = "Cascadia Mono";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub const MONO_FONT_FAMILY: &str = "monospace";

#[cfg(target_os = "macos")]
pub const IS_MACOS: bool = true;
#[cfg(not(target_os = "macos"))]
pub const IS_MACOS: bool = false;

#[cfg(target_os = "macos")]
pub const ACTIVE_OS_SHORTCUT_LABEL: &str = "macOS";
#[cfg(not(target_os = "macos"))]
pub const ACTIVE_OS_SHORTCUT_LABEL: &str = "Windows · Linux";

#[cfg(target_os = "macos")]
pub const PRIMARY_MOD_GLYPH: &str = "⌘";
#[cfg(not(target_os = "macos"))]
pub const PRIMARY_MOD_GLYPH: &str = "Ctrl+";

#[cfg(target_os = "macos")]
pub const ALT_MOD_GLYPH: &str = "⌥";
#[cfg(not(target_os = "macos"))]
pub const ALT_MOD_GLYPH: &str = "Alt+";

#[cfg(target_os = "macos")]
pub const SHIFT_MOD_GLYPH: &str = "⇧";
#[cfg(not(target_os = "macos"))]
pub const SHIFT_MOD_GLYPH: &str = "Shift+";

#[cfg(target_os = "macos")]
pub const CTRL_MOD_GLYPH: &str = "⌃";
#[cfg(not(target_os = "macos"))]
pub const CTRL_MOD_GLYPH: &str = "Ctrl+";

#[cfg(target_os = "macos")]
pub const TRAFFIC_LIGHT_INSET_PX: f32 = 76.0;
#[cfg(not(target_os = "macos"))]
pub const TRAFFIC_LIGHT_INSET_PX: f32 = 0.0;

#[cfg(target_os = "macos")]
pub const SHORTCUT_COPY_HINT: &str = "⌘C";
#[cfg(not(target_os = "macos"))]
pub const SHORTCUT_COPY_HINT: &str = "Ctrl+C";

#[cfg(target_os = "macos")]
pub const SHORTCUT_PASTE_HINT: &str = "⌘V";
#[cfg(not(target_os = "macos"))]
pub const SHORTCUT_PASTE_HINT: &str = "Ctrl+V";

#[cfg(target_os = "macos")]
pub const SHORTCUT_SELECT_ALL_HINT: &str = "⌘A";
#[cfg(not(target_os = "macos"))]
pub const SHORTCUT_SELECT_ALL_HINT: &str = "Ctrl+A";

#[cfg(target_os = "macos")]
pub const SHORTCUT_FIND_HINT: &str = "⌘F";
#[cfg(not(target_os = "macos"))]
pub const SHORTCUT_FIND_HINT: &str = "Ctrl+F";

#[cfg(target_os = "macos")]
pub const SHORTCUT_SEARCH_HINT: &str = "⌘K";
#[cfg(not(target_os = "macos"))]
pub const SHORTCUT_SEARCH_HINT: &str = "Ctrl+K";

#[cfg(target_os = "macos")]
pub const SHORTCUT_SIDEBAR_HINT: &str = "⌘\\";
#[cfg(not(target_os = "macos"))]
pub const SHORTCUT_SIDEBAR_HINT: &str = "Ctrl+\\";

#[cfg(target_os = "macos")]
pub const SHORTCUT_NEW_SESSION_HINT: &str = "⌘N";
#[cfg(not(target_os = "macos"))]
pub const SHORTCUT_NEW_SESSION_HINT: &str = "Ctrl+N";

#[cfg(target_os = "macos")]
pub const SHORTCUT_ATTACH_HINT: &str = "⌘U";
#[cfg(not(target_os = "macos"))]
pub const SHORTCUT_ATTACH_HINT: &str = "Ctrl+U";

#[cfg(target_os = "macos")]
pub const SHORTCUT_THEME_HINT: &str = "⇧⌘T";
#[cfg(not(target_os = "macos"))]
pub const SHORTCUT_THEME_HINT: &str = "Ctrl+Shift+T";

#[cfg(target_os = "macos")]
pub const SHORTCUT_WEB_UI_HINT: &str = "⇧⌘W";
#[cfg(not(target_os = "macos"))]
pub const SHORTCUT_WEB_UI_HINT: &str = "Ctrl+Shift+W";

#[cfg(target_os = "macos")]
pub const SHORTCUT_HALT_HINT: &str = "⌃⌥⌘.";
#[cfg(not(target_os = "macos"))]
pub const SHORTCUT_HALT_HINT: &str = "Ctrl+Alt+.";

#[cfg(target_os = "macos")]
pub const SHORTCUT_CLOSE_WINDOW_HINT: &str = "⌘W";
#[cfg(not(target_os = "macos"))]
pub const SHORTCUT_CLOSE_WINDOW_HINT: &str = "Ctrl+W";

#[cfg(target_os = "macos")]
pub const SHORTCUT_QUIT_HINT: &str = "⌘Q";
#[cfg(not(target_os = "macos"))]
pub const SHORTCUT_QUIT_HINT: &str = "Ctrl+Q";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ShortcutMods {
    pub primary: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl ShortcutMods {
    pub const PRIMARY: Self = Self {
        primary: true,
        ctrl: false,
        alt: false,
        shift: false,
    };

    pub const PRIMARY_SHIFT: Self = Self {
        primary: true,
        ctrl: false,
        alt: false,
        shift: true,
    };

    pub const HALT: Self = Self {
        primary: true,
        ctrl: true,
        alt: true,
        shift: false,
    };
}

pub fn format_shortcut_for_os(is_mac: bool, mods: ShortcutMods, key: &str) -> String {
    if is_mac {
        let mut out = String::new();
        if mods.ctrl {
            out.push('⌃');
        }
        if mods.alt {
            out.push('⌥');
        }
        if mods.shift {
            out.push('⇧');
        }
        if mods.primary {
            out.push('⌘');
        }
        out.push_str(key);
        return out;
    }

    let mut parts: Vec<&str> = Vec::with_capacity(4);
    if mods.primary || mods.ctrl {
        parts.push("Ctrl");
    }
    if mods.alt {
        parts.push("Alt");
    }
    if mods.shift {
        parts.push("Shift");
    }
    parts.push(key);
    parts.join("+")
}

pub fn primary_shortcut_hint_for_os(is_mac: bool, key: &str) -> String {
    format_shortcut_for_os(is_mac, ShortcutMods::PRIMARY, key)
}

pub fn primary_shortcut_hint(key: &str) -> String {
    primary_shortcut_hint_for_os(IS_MACOS, key)
}

pub fn is_primary_shortcut_modifier_for_os(is_mac: bool, mods: &gpui::Modifiers) -> bool {
    if is_mac {
        mods.platform
    } else {
        mods.control || mods.platform
    }
}

pub fn is_primary_shortcut_modifier(mods: &gpui::Modifiers) -> bool {
    is_primary_shortcut_modifier_for_os(IS_MACOS, mods)
}

pub mod space {
    pub const S0_5U: f32 = 2.0;
    pub const S1U: f32 = 4.0;
    pub const S1_5U: f32 = 6.0;
    pub const S2U: f32 = 8.0;
    pub const S2_5U: f32 = 10.0;
    pub const S3U: f32 = 12.0;
    pub const S3_5U: f32 = 14.0;
    pub const S4U: f32 = 16.0;
    pub const S5U: f32 = 20.0;
    pub const S6U: f32 = 24.0;
    pub const S7U: f32 = 32.0;
    pub const S8U: f32 = 48.0;
    pub const S9U: f32 = 72.0;

    pub mod legacy {
        pub const PX0_5: f32 = 0.5;
        pub const PX1: f32 = 1.0;
        pub const PX1_5: f32 = 1.5;
        pub const PX2_5: f32 = 2.5;
        pub const PX3: f32 = 3.0;
        pub const PX3_5: f32 = 3.5;
        pub const PX4_5: f32 = 4.5;
        pub const PX5: f32 = 5.0;
        pub const PX5_5: f32 = 5.5;
        pub const PX6_5: f32 = 6.5;
        pub const PX7: f32 = 7.0;
        pub const PX7_5: f32 = 7.5;
        pub const PX8_5: f32 = 8.5;
        pub const PX9: f32 = 9.0;
        pub const PX11: f32 = 11.0;
        pub const PX13: f32 = 13.0;
        pub const PX15: f32 = 15.0;
        pub const PX18: f32 = 18.0;
        pub const PX22: f32 = 22.0;
        pub const PX26: f32 = 26.0;
        pub const PX28: f32 = 28.0;
        pub const PX34: f32 = 34.0;
        pub const PX36: f32 = 36.0;
    }
}

pub const SPACE_SCALE: [f32; 13] = [
    space::S0_5U,
    space::S1U,
    space::S1_5U,
    space::S2U,
    space::S2_5U,
    space::S3U,
    space::S3_5U,
    space::S4U,
    space::S5U,
    space::S6U,
    space::S7U,
    space::S8U,
    space::S9U,
];

pub mod border {
    pub const HAIRLINE: f32 = 1.0;
    pub const THICK: f32 = 2.0;
}

pub mod spacing {
    pub const CHAT_TAIL_BREATHING_PX: f32 = 28.0;
    pub const COMPOSER_TOP_GAP_PX: f32 = 16.0;
    pub const COMPOSER_BOTTOM_PAD_PX: f32 = 24.0;
}

pub mod sidebar_scroll {
    pub const LIST_MIN_HEIGHT_PX: f32 = super::space::S8U * 2.0;
    pub const SCROLLBAR_WIDTH_PX: f32 = super::space::S1U;
    pub const SCROLLBAR_INSET_PX: f32 = super::space::S0_5U;
    pub const SCROLLBAR_THUMB_MIN_PX: f32 = super::space::S6U;
}

pub mod genui {
    pub const FORM_FIELD_MIN_HEIGHT_PX: f32 = 34.0;
    pub const PROPOSAL_TITLE_MIN_WIDTH_PX: f32 = 160.0;
}

pub mod channels_ops {
    pub const MAX_WIDTH_PX: f32 = 860.0;
    pub const CONFIRM_CODE_INPUT_W_PX: f32 = 170.0;
}

pub mod settings_layout {
    pub const CARD_MAX_WIDTH_PX: f32 = 760.0;
}

pub mod thread_layout {
    pub const READING_MAX_WIDTH_PX: f32 = 780.0;
    pub const OTHER_BODY_LINE_HEIGHT_PX: f32 = 19.0;
    pub const SLASH_POPUP_WIDTH_PX: f32 = 380.0;
    pub const SLASH_FALLBACK_ANCHOR_X_PX: f32 = 280.0;
    pub const SLASH_FALLBACK_ANCHOR_Y_PX: f32 = 420.0;
}

pub mod modal_layout {
    pub const LIMIT_SWITCH_MAX_WIDTH_PX: f32 = 480.0;
}

pub mod workspace_empty {
    pub const CARD_MAX_WIDTH_PX: f32 = 380.0;
    pub const BRAND_TILE_SIZE_PX: f32 = 56.0;
    pub const BRAND_MARK_ICON_PX: f32 = 28.0;
    pub const BUTTON_ICON_PX: f32 = 13.5;
    pub const SHORTCUTS_MAX_WIDTH_PX: f32 = 270.0;
}

pub mod bot_slash_popup {
    pub const POPUP_WIDTH_PX: f32 = 360.0;
    pub const FALLBACK_BOTTOM_PX: f32 = 64.0;
}

pub mod diff_layout {
    pub const TOOLBAR_ROW_HEIGHT_PX: f32 = 26.0;
}

pub mod factory_incidents_layout {
    pub const FIELD_MULTILINE_MIN_HEIGHT_PX: f32 = 240.0;
    pub const FIELD_SINGLELINE_HEIGHT_PX: f32 = 36.0;
}

pub mod recovery_layout {
    pub const FIELD_MAX_HEIGHT_PX: f32 = 44.0;
    pub const LIST_MAX_HEIGHT_PX: f32 = 180.0;
}

pub mod target_switcher {
    pub const MENU_WIDTH_PX: f32 = 320.0;
    pub const MENU_TOP_OFFSET_PX: f32 = 46.0;
    pub const MENU_LEFT_OFFSET_PX: f32 = 14.0;
    pub const PILL_MAX_WIDTH_PX: f32 = 188.0;
    pub const HEADER_ICON_PX: f32 = 12.5;
    pub const CHEVRON_ICON_PX: f32 = 10.5;
    pub const CHECK_ICON_PX: f32 = 12.0;
}

pub mod radius {
    pub const XS: f32 = 5.0;
    pub const SM: f32 = 7.0;
    pub const MD: f32 = 9.0;
    pub const LG: f32 = 12.0;
    pub const XL: f32 = 16.0;
    pub const XXL: f32 = 22.0;
    pub const PILL: f32 = 999.0;

    pub mod legacy {
        pub const R4: f32 = 4.0;
        pub const R6: f32 = 6.0;
        pub const R8: f32 = 8.0;
    }
}

pub const RADIUS_SCALE: [f32; 7] = [
    radius::XS,
    radius::SM,
    radius::MD,
    radius::LG,
    radius::XL,
    radius::XXL,
    radius::PILL,
];

pub mod motion {
    use std::time::Duration;

    pub const DUR_1: Duration = Duration::from_millis(120);
    pub const DUR_2: Duration = Duration::from_millis(180);
    pub const DUR_3: Duration = Duration::from_millis(260);
    pub const DUR_4: Duration = Duration::from_millis(420);

    fn cubic_bezier_sample(a: f32, b: f32, t: f32) -> f32 {
        let u = 1.0 - t;
        3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
    }

    fn cubic_bezier_solve(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        if x <= 0.0 {
            return 0.0;
        }
        if x >= 1.0 {
            return 1.0;
        }
        let mut lo = 0.0_f32;
        let mut hi = 1.0_f32;
        for _ in 0..10 {
            let mid = 0.5 * (lo + hi);
            if cubic_bezier_sample(x1, x2, mid) < x {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let t = 0.5 * (lo + hi);
        cubic_bezier_sample(y1, y2, t)
    }

    pub fn spring_ease_out(delta: f32) -> f32 {
        cubic_bezier_solve(0.22, 1.0, 0.36, 1.0, delta)
    }

    pub fn ease_out(delta: f32) -> f32 {
        cubic_bezier_solve(0.2, 0.0, 0.0, 1.0, delta)
    }
}

pub mod type_scale {
    pub const HERO: f32 = 40.0;
    pub const LH_HERO: f32 = 44.0;
    pub const DISPLAY: f32 = 27.0;
    pub const LH_DISPLAY: f32 = 34.0;
    pub const H2: f32 = 19.0;
    pub const LH_H2: f32 = 26.0;
    pub const TITLE: f32 = 15.5;
    pub const LH_TITLE: f32 = 22.0;
    pub const BODY: f32 = 14.0;
    pub const LH_BODY: f32 = 22.0;
    pub const UI: f32 = 12.5;
    pub const LH_UI: f32 = 18.0;
    pub const XS2: f32 = 11.0;
    pub const LH_XS2: f32 = 15.0;
    pub const XS3: f32 = 10.0;
    pub const LH_XS3: f32 = 13.0;
    #[cfg(target_os = "macos")]
    pub const FONT_SANS: &str = ".AppleSystemUIFont";
    #[cfg(target_os = "windows")]
    pub const FONT_SANS: &str = "Segoe UI";
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    pub const FONT_SANS: &str = "sans-serif";
    pub const FONT_MONO: &str = super::MONO_FONT_FAMILY;

    pub mod legacy {
        pub const T9_5: f32 = 9.5;
        pub const T10_5: f32 = 10.5;
        pub const T11_5: f32 = 11.5;
        pub const T12: f32 = 12.0;
        pub const T13: f32 = 13.0;
        pub const T13_5: f32 = 13.5;
        pub const LH_16: f32 = 16.0;
        pub const LH_16_5: f32 = 16.5;
        pub const LH_17: f32 = 17.0;
        pub const LH_17_5: f32 = 17.5;
        pub const LH_18_5: f32 = 18.5;
        pub const LH_19: f32 = 19.0;
        pub const LH_19_5: f32 = 19.5;
        pub const LH_20: f32 = 20.0;
        pub const LH_21: f32 = 21.0;
        pub const LH_24: f32 = 24.0;
    }
}

pub const TYPE_SCALE: [(f32, f32); 8] = [
    (type_scale::XS3, type_scale::LH_XS3),
    (type_scale::XS2, type_scale::LH_XS2),
    (type_scale::UI, type_scale::LH_UI),
    (type_scale::BODY, type_scale::LH_BODY),
    (type_scale::TITLE, type_scale::LH_TITLE),
    (type_scale::H2, type_scale::LH_H2),
    (type_scale::DISPLAY, type_scale::LH_DISPLAY),
    (type_scale::HERO, type_scale::LH_HERO),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
}

impl ThemeMode {
    pub fn toggle(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusTone {
    Running,
    Needs,
    Done,
    Failed,
    Idle,
    Refusal,
    Sealed,
    Human,
    Merged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusBadgeSpec {
    pub glyph: &'static str,
    pub label: &'static str,
    pub tone: StatusTone,
}

#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub mode: ThemeMode,
    pub bg: u32,
    pub sunk: u32,
    pub s1: u32,
    pub s2: u32,
    pub s3: u32,
    pub rail: u32,
    pub soft: u32,
    pub surface_sunk: u32,
    pub surface_card: u32,
    pub surface_elevated: u32,
    pub surface_popover: u32,
    pub fg: u32,
    pub fg2: u32,
    pub fg3: u32,
    pub fg4: u32,
    pub text_primary: u32,
    pub text_secondary: u32,
    pub text_tertiary: u32,
    pub text_disabled: u32,
    pub accent: u32,
    pub wash: u32,
    pub on_wash: u32,
    pub hl: u32,
    pub hl2: u32,
    pub line: u32,
    pub line2: u32,
    pub border_subtle: u32,
    pub border_strong: u32,
    pub card_border: u32,
    pub pill_bg: u32,
    pub pill_border: u32,
    pub shadow_lift1: u32,
    pub shadow_lift2: u32,
    pub shadow_lift3: u32,
    pub scrim: u32,
    pub ember: u32,
    pub ember_ink: u32,
    pub brand_amber: u32,
    pub brand_tile_bg: u32,
    pub action_bg: u32,
    pub action_fg: u32,
    pub ring: u32,
    pub running: u32,
    pub needs: u32,
    pub done: u32,
    pub failed: u32,
    pub danger_bg: u32,
    pub danger_border: u32,
    pub halt_bg: u32,
    pub halt_fg: u32,
    pub halt_border: u32,
    pub idle: u32,
    pub refusal: u32,
    pub sealed: u32,
    pub human: u32,
    pub merged: u32,
    pub taint: u32,
    pub diff_add: u32,
    pub diff_del: u32,
    pub diff_add_bg: u32,
    pub diff_del_bg: u32,
    pub diff_hunk_bg: u32,
    pub ime_bg: u32,
    pub text_selection_bg: u32,
    pub on_danger_fg: u32,
    pub term_cursor: u32,
    pub ansi_16: [u32; 16],
    pub agents: [u32; 7],
}

pub const DARK_PALETTE: ThemePalette = ThemePalette {
    mode: ThemeMode::Dark,
    bg: 0x1c1b22,
    sunk: 0x16151b,
    s1: 0x22212a,
    s2: 0x353440,
    s3: 0x2f2e3a,
    rail: 0x22212a,
    soft: 0x353440,
    surface_sunk: 0x16151b,
    surface_card: 0x282731,
    surface_elevated: 0x353440,
    surface_popover: 0x2f2e3a,
    fg: 0xf4f2fa,
    fg2: 0xb7b4c5,
    fg3: 0xa6a3b7,
    fg4: 0x78748a,
    text_primary: 0xf4f2fa,
    text_secondary: 0xb7b4c5,
    text_tertiary: 0xa6a3b7,
    text_disabled: 0x78748a,
    accent: 0xc5adff,
    wash: 0x42365e,
    on_wash: 0xe5d9ff,
    hl: 0xc5adff1a,
    hl2: 0xc5adff2e,
    line: 0x3d3b49ff,
    line2: 0x514f61ff,
    border_subtle: 0x3d3b49ff,
    border_strong: 0x514f61ff,
    card_border: 0x3d3b49ff,
    pill_bg: 0x353440,
    pill_border: 0x3d3b49ff,
    shadow_lift1: 0x00000047,
    shadow_lift2: 0x00000075,
    shadow_lift3: 0x00000099,
    scrim: 0x10101e99,
    ember: 0xc5adff,
    ember_ink: 0x211838,
    brand_amber: BRAND_AMBER_HEX,
    brand_tile_bg: 0x6348b2,
    action_bg: 0xb69af8,
    action_fg: 0x211838,
    ring: 0xc5adff,
    running: 0x70cfe8,
    needs: 0xf6bf7a,
    done: 0x5cd9a3,
    failed: 0xff909d,
    danger_bg: 0x422b33ff,
    danger_border: 0x81474fff,
    halt_bg: 0x482b32ff,
    halt_fg: 0xffb4b7,
    halt_border: 0x824751ff,
    idle: 0x9c99ad,
    refusal: 0xb3b0c4,
    sealed: 0xb0adff,
    human: 0x5cd6cc,
    merged: 0xc5adff,
    taint: 0xed9ce0,
    diff_add: 0x5cd9a3,
    diff_del: 0xff909d,
    diff_add_bg: 0x1e352dff,
    diff_del_bg: 0x422b33ff,
    diff_hunk_bg: 0x42365e55,
    ime_bg: 0xc5adff38,
    text_selection_bg: 0xc5adff44,
    on_danger_fg: 0x211838,
    term_cursor: 0xc5adff,
    ansi_16: [
        0x282731, 0xff909d, 0x5cd9a3, 0xf6bf7a, 0x70cfe8, 0xb69af8, 0x70cfe8, 0xb7b4c5, 0x78748a,
        0xffb4bd, 0x7ee6b7, 0xfad29e, 0x92ddf0, 0xc5adff, 0x98e3f4, 0xf4f2fa,
    ],
    agents: [
        0xb69af8, 0x70cfe8, 0xdaa1d4, 0xc5adff, 0xff909d, 0x5cd9a3, 0xf6bf7a,
    ],
};

pub const LIGHT_PALETTE: ThemePalette = ThemePalette {
    mode: ThemeMode::Light,
    bg: 0xfcfbfd,
    sunk: 0xe9e8f1,
    s1: 0xf4f3f8,
    s2: 0xefeff5,
    s3: 0xffffff,
    rail: 0xf4f3f8,
    soft: 0xefeff5,
    surface_sunk: 0xe9e8f1,
    surface_card: 0xffffff,
    surface_elevated: 0xefeff5,
    surface_popover: 0xffffff,
    fg: 0x222031,
    fg2: 0x625f73,
    fg3: 0x625f73,
    fg4: 0x827e94,
    text_primary: 0x222031,
    text_secondary: 0x625f73,
    text_tertiary: 0x625f73,
    text_disabled: 0x827e94,
    accent: 0x6442ba,
    wash: 0xebe5fd,
    on_wash: 0x4c2e86,
    hl: 0x6442ba14,
    hl2: 0x6442ba24,
    line: 0xdfdfe8ff,
    line2: 0xc8c6d6ff,
    border_subtle: 0xdfdfe8ff,
    border_strong: 0xc8c6d6ff,
    card_border: 0xdfdfe8ff,
    pill_bg: 0xefeff5,
    pill_border: 0xdfdfe8ff,
    shadow_lift1: 0x19182b0a,
    shadow_lift2: 0x19182b18,
    shadow_lift3: 0x110f1c3d,
    scrim: 0x10101e50,
    ember: 0x6442ba,
    ember_ink: 0xffffff,
    brand_amber: BRAND_AMBER_HEX,
    brand_tile_bg: 0x6745bf,
    action_bg: 0x6745bf,
    action_fg: 0xffffff,
    ring: 0x6442ba,
    running: 0x1f6f8b,
    needs: 0x96540a,
    done: 0x147c57,
    failed: 0xad344e,
    danger_bg: 0xffefeaff,
    danger_border: 0xe7b6b2ff,
    halt_bg: 0xffeae9ff,
    halt_fg: 0xbe353a,
    halt_border: 0xebb8b6ff,
    idle: 0x625f73,
    refusal: 0x575269,
    sealed: 0x4f46ba,
    human: 0x0e6f7a,
    merged: 0x6745bf,
    taint: 0xad344e,
    diff_add: 0x147c57,
    diff_del: 0xad344e,
    diff_add_bg: 0xebf8f2ff,
    diff_del_bg: 0xffefeaff,
    diff_hunk_bg: 0xebe5fd88,
    ime_bg: 0x6442ba24,
    text_selection_bg: 0x6442ba33,
    on_danger_fg: 0xffffff,
    term_cursor: 0x6442ba,
    ansi_16: [
        0x222031, 0xad344e, 0x147c57, 0x96540a, 0x1f6f8b, 0x6745bf, 0x1f6f8b, 0x625f73, 0x827e94,
        0xbe353a, 0x19875e, 0xa86214, 0x2784a6, 0x8462dd, 0x2689ab, 0x4c2e86,
    ],
    agents: [
        0x6745bf, 0x1f6f8b, 0x8462dd, 0x6442ba, 0xad344e, 0x147c57, 0x96540a,
    ],
};

impl ThemePalette {
    pub fn for_mode(mode: ThemeMode) -> &'static Self {
        match mode {
            ThemeMode::Dark => &DARK_PALETTE,
            ThemeMode::Light => &LIGHT_PALETTE,
        }
    }

    pub fn tone_hex(&self, tone: StatusTone) -> u32 {
        match tone {
            StatusTone::Running => self.running,
            StatusTone::Needs => self.needs,
            StatusTone::Done => self.done,
            StatusTone::Failed => self.failed,
            StatusTone::Idle => self.idle,
            StatusTone::Refusal => self.refusal,
            StatusTone::Sealed => self.sealed,
            StatusTone::Human => self.human,
            StatusTone::Merged => self.merged,
        }
    }

    pub fn tint_bg(&self, hex: u32) -> Rgba {
        let alpha = match self.mode {
            ThemeMode::Dark => 0x1e,
            ThemeMode::Light => 0x1a,
        };
        let tint = rgba((hex << 8) | alpha);
        if self.mode == ThemeMode::Light && hex == self.done {
            rgb(self.surface_card).blend(tint)
        } else {
            tint
        }
    }

    pub fn tint_border(&self, hex: u32) -> Rgba {
        let alpha = match self.mode {
            ThemeMode::Dark => 0x4d,
            ThemeMode::Light => 0x42,
        };
        rgba((hex << 8) | alpha)
    }

    pub fn danger_bg(&self) -> Rgba {
        rgba(self.danger_bg)
    }

    pub fn danger_border(&self) -> Rgba {
        rgba(self.danger_border)
    }

    pub fn halt_pill_colors(&self) -> (Rgba, Rgba, Rgba) {
        (
            rgb(self.halt_fg),
            rgba(self.halt_bg),
            rgba(self.halt_border),
        )
    }

    pub fn active_border(&self) -> Rgba {
        match self.mode {
            ThemeMode::Dark => with_alpha(self.accent, 0xcc),
            ThemeMode::Light => with_alpha(self.accent, 0xb3),
        }
    }

    pub fn needs_rim_border(&self) -> Rgba {
        let alpha = match self.mode {
            ThemeMode::Dark => 0x66,
            ThemeMode::Light => 0x59,
        };
        rgba((self.needs << 8) | alpha)
    }

    pub fn authority_border(&self) -> Rgba {
        match self.mode {
            ThemeMode::Dark => with_alpha(self.accent, 0x66),
            ThemeMode::Light => with_alpha(self.accent, 0x4d),
        }
    }

    pub fn bot_prose_bg(&self) -> Rgba {
        match self.mode {
            ThemeMode::Dark => with_alpha(self.fg, 0x0a),
            ThemeMode::Light => with_alpha(self.fg, 0x08),
        }
    }

    pub fn bot_prose_border(&self) -> Rgba {
        rgba(self.border_subtle)
    }

    pub fn badge_colors(&self, tone: StatusTone) -> (Hsla, Rgba, Rgba) {
        let hex = self.tone_hex(tone);
        let text_hex = match (self.mode, tone) {
            (ThemeMode::Dark | ThemeMode::Light, StatusTone::Idle) => self.fg2,
            _ => hex,
        };
        (
            rgb(text_hex).into(),
            self.tint_bg(hex),
            self.tint_border(hex),
        )
    }

    pub fn chip_colors(&self) -> (Rgba, Rgba, Rgba) {
        (
            rgb(self.text_secondary),
            rgb(self.pill_bg),
            rgba(self.pill_border),
        )
    }

    pub fn chip_tone_colors(&self, tone: StatusTone) -> (Hsla, Rgba, Rgba) {
        let hex = self.tone_hex(tone);
        let (fg, _, _) = self.badge_colors(tone);
        let bg_alpha = match self.mode {
            ThemeMode::Dark => 0x21,
            ThemeMode::Light => 0x1a,
        };
        let border_alpha = match self.mode {
            ThemeMode::Dark => 0x42,
            ThemeMode::Light => 0x38,
        };
        (
            fg,
            rgba((hex << 8) | bg_alpha),
            rgba((hex << 8) | border_alpha),
        )
    }

    pub fn surface_highlight(&self) -> Rgba {
        rgba(self.hl)
    }

    pub fn surface_highlight_strong(&self) -> Rgba {
        rgba(self.hl2)
    }

    pub fn danger_solid_colors(&self) -> (Rgba, Rgba) {
        (rgb(self.on_danger_fg), rgb(self.failed))
    }

    pub fn selection_bg(&self) -> Rgba {
        rgba((self.ember << 8) | 0x4d)
    }

    pub fn inline_code_bg(&self) -> Rgba {
        transparent()
    }

    pub fn agent_color(&self, index: usize) -> Rgba {
        rgb(self.agents[index % self.agents.len()])
    }

    pub fn sidebar_active_bg(&self) -> Rgba {
        rgb(self.wash)
    }

    pub fn sidebar_active_fg(&self) -> Rgba {
        rgb(self.accent)
    }

    pub fn sidebar_hover_bg(&self) -> Rgba {
        rgb(self.soft)
    }

    pub fn lift_1(&self) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: rgba(self.shadow_lift1).into(),
            offset: point(px(0.0), px(3.0)),
            blur_radius: px(14.0),
            spread_radius: px(0.0),
        }]
    }

    pub fn lift_2(&self) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: rgba(self.shadow_lift2).into(),
            offset: point(px(0.0), px(8.0)),
            blur_radius: px(24.0),
            spread_radius: px(-4.0),
        }]
    }

    pub fn lift_3(&self) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: rgba(self.shadow_lift3).into(),
            offset: point(px(0.0), px(24.0)),
            blur_radius: px(64.0),
            spread_radius: px(-8.0),
        }]
    }
}

pub fn transparent() -> Rgba {
    rgba(0x00000000)
}

pub fn with_alpha(hex: u32, alpha: u8) -> Rgba {
    rgba((hex << 8) | u32::from(alpha))
}

pub fn top_highlight_hairline(_palette: &ThemePalette, _strong: bool) -> Div {
    div().absolute().size(px(0.0))
}

pub fn card_surface(palette: &ThemePalette) -> Div {
    card_surface_flat(palette)
        .relative()
        .flex_shrink_0()
        .shadow(palette.lift_1())
}

pub fn card_surface_flat(palette: &ThemePalette) -> Div {
    div()
        .flex_shrink_0()
        .bg(rgb(palette.surface_card))
        .border_1()
        .border_color(rgba(palette.card_border))
        .rounded(px(radius::XL))
}

pub fn amber_rimmed_card(palette: &ThemePalette) -> Div {
    div()
        .relative()
        .flex_shrink_0()
        .bg(rgb(palette.surface_card))
        .border_1()
        .border_color(palette.needs_rim_border())
        .rounded(px(radius::LG))
        .shadow(palette.lift_1())
}

pub fn well_surface(palette: &ThemePalette) -> Div {
    div()
        .bg(rgb(palette.surface_sunk))
        .border_1()
        .border_color(rgba(palette.border_subtle))
        .rounded(px(radius::LG))
}

pub fn elevated_surface(palette: &ThemePalette) -> Div {
    div()
        .relative()
        .flex_shrink_0()
        .bg(rgb(palette.surface_elevated))
        .border_1()
        .border_color(rgba(palette.border_strong))
        .rounded(px(radius::LG))
        .shadow(palette.lift_2())
}

pub fn popover_surface(palette: &ThemePalette) -> Div {
    div()
        .relative()
        .bg(rgb(palette.surface_popover))
        .border_1()
        .border_color(rgba(palette.border_strong))
        .rounded(px(radius::LG))
        .shadow(palette.lift_3())
}

pub fn neutral_chip(palette: &ThemePalette, label: impl Into<SharedString>) -> Div {
    let (fg, bg, border) = palette.chip_colors();
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(5.0))
        .px(px(10.0))
        .py(px(4.0))
        .rounded(px(radius::PILL))
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_color(fg)
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .child(label.into())
}

pub fn kbd_chip(palette: &ThemePalette, key: impl Into<SharedString>) -> Div {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .min_h(px(19.0))
        .px(px(6.0))
        .rounded(px(radius::XS))
        .bg(rgb(palette.surface_elevated))
        .border_1()
        .border_color(rgba(palette.border_strong))
        .text_color(rgb(palette.text_tertiary))
        .text_size(px(type_scale::XS3))
        .line_height(px(type_scale::LH_XS3))
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .child(key.into())
}

pub fn status_pill_element(
    palette: &ThemePalette,
    leading: impl IntoElement,
    label: impl Into<SharedString>,
    tone: StatusTone,
) -> Div {
    let (fg, bg, border) = palette.badge_colors(tone);
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(5.0))
        .pl(px(7.0))
        .pr(px(9.0))
        .py(px(3.0))
        .rounded(px(radius::PILL))
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_color(fg)
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .child(leading)
        .child(label.into())
}

pub fn status_pill(
    palette: &ThemePalette,
    glyph: &'static str,
    label: impl Into<SharedString>,
    tone: StatusTone,
) -> Div {
    status_pill_element(palette, glyph, label, tone)
}

pub fn status_badge(palette: &ThemePalette, spec: StatusBadgeSpec) -> Div {
    status_pill(palette, spec.glyph, spec.label, spec.tone)
}

/// Renders an unfilled dashed-border pill for non-verdict states such as `"실행 미확인"`.
pub fn dashed_unfilled_pill(
    palette: &ThemePalette,
    glyph: &'static str,
    label: impl Into<SharedString>,
) -> Div {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(5.0))
        .pl(px(7.0))
        .pr(px(9.0))
        .py(px(3.0))
        .rounded(px(radius::PILL))
        .bg(transparent())
        .border_1()
        .border_dashed()
        .border_color(rgba(palette.border_strong))
        .text_color(rgb(palette.fg2))
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .child(glyph)
        .child(label.into())
}

pub fn primary_action_style(palette: &ThemePalette, enabled: bool) -> (Rgba, Rgba) {
    if enabled {
        (rgb(palette.action_bg), rgb(palette.action_fg))
    } else {
        (rgb(palette.s2), rgb(palette.fg4))
    }
}

pub fn danger_pill_colors(palette: &ThemePalette) -> (Rgba, Rgba, Rgba) {
    (
        rgb(palette.failed),
        palette.danger_bg(),
        palette.danger_border(),
    )
}

pub fn panel_border(palette: &ThemePalette, focused: bool) -> Rgba {
    if focused {
        rgba(palette.border_strong)
    } else {
        rgba(palette.border_subtle)
    }
}

pub fn badge_for_card_state(card_state: &str) -> StatusBadgeSpec {
    match card_state.trim().to_ascii_uppercase().as_str() {
        "QUEUED" => StatusBadgeSpec {
            glyph: "❐",
            label: "대기 중",
            tone: StatusTone::Idle,
        },
        "WORKING" | "RUNNING" => StatusBadgeSpec {
            glyph: "◐",
            label: "실행 중",
            tone: StatusTone::Running,
        },
        "NEEDS_YOU" => StatusBadgeSpec {
            glyph: "◉",
            label: "사람 승인",
            tone: StatusTone::Needs,
        },
        "BLOCKED" | "FAILED" => StatusBadgeSpec {
            glyph: "⊘",
            label: "막힘",
            tone: StatusTone::Failed,
        },
        "PAUSED" => StatusBadgeSpec {
            glyph: "⏸",
            label: "일시정지",
            tone: StatusTone::Idle,
        },
        "READY_TO_MERGE" => StatusBadgeSpec {
            glyph: "✓",
            label: "머지 준비",
            tone: StatusTone::Done,
        },
        "PR_OPEN" => StatusBadgeSpec {
            glyph: "⎇",
            label: "PR 열림",
            tone: StatusTone::Human,
        },
        "MERGED" => StatusBadgeSpec {
            glyph: "↳",
            label: "머지됨",
            tone: StatusTone::Merged,
        },
        "ABORTING" => StatusBadgeSpec {
            glyph: "◌",
            label: "중단 처리 중",
            tone: StatusTone::Refusal,
        },
        "CANCELLED" | "ABORTED" => StatusBadgeSpec {
            glyph: "✕",
            label: "취소됨",
            tone: StatusTone::Idle,
        },
        _ => StatusBadgeSpec {
            glyph: "•",
            label: "쉬는 중",
            tone: StatusTone::Idle,
        },
    }
}

pub fn badge_for_session_status(status: &str) -> StatusBadgeSpec {
    match status.trim().to_ascii_lowercase().as_str() {
        "active" | "working" | "running" | "busy" => StatusBadgeSpec {
            glyph: "◐",
            label: "작업 중",
            tone: StatusTone::Running,
        },
        "waiting" | "needs_you" | "approval" => StatusBadgeSpec {
            glyph: "◉",
            label: "확인 필요",
            tone: StatusTone::Needs,
        },
        "done" | "completed" | "ready" => StatusBadgeSpec {
            glyph: "✓",
            label: "완료",
            tone: StatusTone::Done,
        },
        "failed" | "error" | "blocked" => StatusBadgeSpec {
            glyph: "⊘",
            label: "오류",
            tone: StatusTone::Failed,
        },
        "paused" => StatusBadgeSpec {
            glyph: "⏸",
            label: "멈춤",
            tone: StatusTone::Failed,
        },
        "stopped" | "closed" | "aborted" | "cancelled" | "interrupted" => StatusBadgeSpec {
            glyph: "✕",
            label: "종료됨",
            tone: StatusTone::Failed,
        },
        _ => StatusBadgeSpec {
            glyph: "•",
            label: "대기",
            tone: StatusTone::Idle,
        },
    }
}

pub fn badge_for_inbox_kind(kind: &str, managed_readonly: bool) -> StatusBadgeSpec {
    if managed_readonly {
        return StatusBadgeSpec {
            glyph: "❖",
            label: "검증 기록",
            tone: StatusTone::Sealed,
        };
    }
    match kind.trim().to_ascii_lowercase().as_str() {
        "approval" => StatusBadgeSpec {
            glyph: "◉",
            label: "확인 필요",
            tone: StatusTone::Needs,
        },
        "question" => StatusBadgeSpec {
            glyph: "?",
            label: "질문",
            tone: StatusTone::Needs,
        },
        "attach_stalled" => StatusBadgeSpec {
            glyph: "◉",
            label: "워커 연결 멈춤",
            tone: StatusTone::Needs,
        },
        "attach_failed" => StatusBadgeSpec {
            glyph: "⊘",
            label: "세션 연결 실패",
            tone: StatusTone::Failed,
        },
        "error" | "incident" => StatusBadgeSpec {
            glyph: "⊘",
            label: "장애",
            tone: StatusTone::Failed,
        },
        _ => StatusBadgeSpec {
            glyph: "•",
            label: "알림",
            tone: StatusTone::Human,
        },
    }
}

pub fn attach_blocked_tone(code: &str) -> StatusTone {
    match code {
        "stalled" => StatusTone::Needs,
        "backed_off" => StatusTone::Failed,
        _ => StatusTone::Refusal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_and_light_tokens_match_e810204d4_spec() {
        let dark = ThemePalette::for_mode(ThemeMode::Dark);
        assert_eq!(dark.bg, 0x1c1b22);
        assert_eq!(dark.sunk, 0x16151b);
        assert_eq!(dark.s1, 0x22212a);
        assert_eq!(dark.rail, 0x22212a);
        assert_eq!(dark.surface_card, 0x282731);
        assert_eq!(dark.s2, 0x353440);
        assert_eq!(dark.soft, 0x353440);
        assert_eq!(dark.s3, 0x2f2e3a);
        assert_eq!(dark.surface_popover, 0x2f2e3a);
        assert_eq!(dark.fg, 0xf4f2fa);
        assert_eq!(dark.fg2, 0xb7b4c5);
        assert_eq!(dark.fg3, 0xa6a3b7);
        assert_eq!(dark.line, 0x3d3b49ff);
        assert_eq!(dark.accent, 0xc5adff);
        assert_eq!(dark.wash, 0x42365e);
        assert_eq!(dark.action_bg, 0xb69af8);
        assert_eq!(dark.action_fg, 0x211838);
        assert_eq!(dark.ember, 0xc5adff);
        assert_eq!(dark.needs, 0xf6bf7a);
        assert_eq!(dark.running, 0x70cfe8);
        assert_eq!(dark.done, 0x5cd9a3);
        assert_eq!(dark.failed, 0xff909d);
        assert_eq!(dark.refusal, 0xb3b0c4);
        assert_eq!(dark.merged, 0xc5adff);
        assert_eq!(dark.taint, 0xed9ce0);
        assert_eq!(dark.brand_tile_bg, 0x6348b2);
        assert_eq!(dark.sidebar_active_bg(), rgb(0x42365e));
        assert_eq!(dark.sidebar_active_fg(), rgb(0xc5adff));
        assert_eq!(dark.sidebar_hover_bg(), rgb(0x353440));
        assert_eq!(dark.danger_bg(), rgba(0x422b33ff));
        assert_eq!(dark.danger_border(), rgba(0x81474fff));

        let light = ThemePalette::for_mode(ThemeMode::Light);
        assert_eq!(light.bg, 0xfcfbfd);
        assert_eq!(light.s1, 0xf4f3f8);
        assert_eq!(light.rail, 0xf4f3f8);
        assert_eq!(light.surface_card, 0xffffff);
        assert_eq!(light.s2, 0xefeff5);
        assert_eq!(light.soft, 0xefeff5);
        assert_eq!(light.fg, 0x222031);
        assert_eq!(light.fg2, 0x625f73);
        assert_eq!(light.line, 0xdfdfe8ff);
        assert_eq!(light.accent, 0x6442ba);
        assert_eq!(light.wash, 0xebe5fd);
        assert_eq!(light.action_bg, 0x6745bf);
        assert_eq!(light.action_fg, 0xffffff);
        assert_eq!(light.ember, 0x6442ba);
        assert_eq!(light.needs, 0x96540a);
        assert_eq!(light.running, 0x1f6f8b);
        assert_eq!(light.done, 0x147c57);
        assert_eq!(light.failed, 0xad344e);
        assert_eq!(light.halt_fg, 0xbe353a);
        assert_eq!(light.brand_tile_bg, 0x6745bf);
        assert_eq!(light.sidebar_active_bg(), rgb(0xebe5fd));
        assert_eq!(light.sidebar_active_fg(), rgb(0x6442ba));
        assert_eq!(light.sidebar_hover_bg(), rgb(0xefeff5));
        assert_eq!(light.danger_bg(), rgba(0xffefeaff));
        assert_eq!(light.danger_border(), rgba(0xe7b6b2ff));

        let canonical_labels = [
            ("QUEUED", "대기 중"),
            ("WORKING", "실행 중"),
            ("NEEDS_YOU", "사람 승인"),
            ("BLOCKED", "막힘"),
            ("PAUSED", "일시정지"),
            ("READY_TO_MERGE", "머지 준비"),
            ("PR_OPEN", "PR 열림"),
            ("MERGED", "머지됨"),
            ("ABORTING", "중단 처리 중"),
            ("CANCELLED", "취소됨"),
            ("IDLE", "쉬는 중"),
        ];
        for (state, expected) in canonical_labels {
            assert_eq!(badge_for_card_state(state).label, expected);
        }
    }

    #[test]
    fn v2_surface_border_and_brand_tokens_stay_consistent() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            assert_eq!(palette.surface_sunk, palette.sunk);
            assert_eq!(palette.rail, palette.s1);
            assert_eq!(palette.soft, palette.s2);
            assert_ne!(palette.surface_card, palette.s2);
            assert_eq!(palette.surface_elevated, palette.s2);
            assert_eq!(palette.surface_popover, palette.s3);
            assert_eq!(palette.border_subtle, palette.line);
            assert_eq!(palette.border_strong, palette.line2);
            assert_eq!(palette.text_primary, palette.fg);
            assert_eq!(palette.text_secondary, palette.fg2);
            assert_eq!(palette.text_tertiary, palette.fg3);
            assert_eq!(palette.text_disabled, palette.fg4);
            assert_eq!(palette.danger_bg(), rgba(palette.danger_bg));
            assert_eq!(palette.danger_border(), rgba(palette.danger_border));
            assert_eq!(palette.brand_amber, 0xf5a93c);
            assert_eq!(palette.lift_1().len(), 1);
            assert_eq!(palette.lift_2().len(), 1);
            assert_eq!(palette.lift_3().len(), 1);
            let (halt_fg, halt_bg, halt_border) = palette.halt_pill_colors();
            assert_ne!(halt_fg, halt_bg);
            assert_ne!(halt_bg, halt_border);
        }

        assert_eq!(space::S1U, 4.0);
        assert_eq!(space::S4U, 16.0);
        assert_eq!(spacing::CHAT_TAIL_BREATHING_PX, 28.0);
        assert_eq!(spacing::COMPOSER_TOP_GAP_PX, 16.0);
        assert_eq!(spacing::COMPOSER_BOTTOM_PAD_PX, 24.0);
        assert_eq!(radius::MD, 9.0);
        assert_eq!(radius::XL, 16.0);
        assert_eq!(type_scale::UI, 12.5);
        assert_eq!(type_scale::BODY, 14.0);
        assert_eq!(motion::spring_ease_out(0.0), 0.0);
        assert_eq!(motion::spring_ease_out(1.0), 1.0);
        assert!(motion::spring_ease_out(0.25) > 0.5);
        assert_eq!(motion::ease_out(0.0), 0.0);
        assert_eq!(motion::ease_out(1.0), 1.0);
    }

    #[test]
    fn all_surfaces_and_nine_badge_tones_meet_wcag_aa_in_dark_and_light() {
        fn channel_lin(v: f32) -> f32 {
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        }
        fn rel_luminance(c: Rgba) -> f32 {
            0.2126 * channel_lin(c.r) + 0.7152 * channel_lin(c.g) + 0.0722 * channel_lin(c.b)
        }
        fn composite(over: Rgba, under: Rgba) -> Rgba {
            let a = over.a;
            Rgba {
                r: over.r * a + under.r * (1.0 - a),
                g: over.g * a + under.g * (1.0 - a),
                b: over.b * a + under.b * (1.0 - a),
                a: 1.0,
            }
        }
        fn contrast_ratio(a: Rgba, b: Rgba) -> f32 {
            let la = rel_luminance(a);
            let lb = rel_luminance(b);
            let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
            (hi + 0.05) / (lo + 0.05)
        }

        let all_tones = [
            StatusTone::Running,
            StatusTone::Needs,
            StatusTone::Done,
            StatusTone::Failed,
            StatusTone::Idle,
            StatusTone::Refusal,
            StatusTone::Sealed,
            StatusTone::Human,
            StatusTone::Merged,
        ];

        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let p = ThemePalette::for_mode(mode);
            let surfaces = [
                ("bg", p.bg),
                ("sunk", p.sunk),
                ("s1", p.s1),
                ("surface_card", p.surface_card),
                ("s2", p.s2),
                ("s3", p.s3),
            ];
            for (text_name, text_hex) in [("fg", p.fg), ("fg2", p.fg2), ("fg3", p.fg3)] {
                for (surf_name, surf_hex) in surfaces {
                    let ratio = contrast_ratio(rgb(text_hex), rgb(surf_hex));
                    assert!(
                        ratio >= 4.5,
                        "mode={mode:?} {text_name} on {surf_name} contrast {ratio:.2} < 4.5"
                    );
                }
            }

            for tone in all_tones {
                let (fg_hsla, tint_bg, _) = p.badge_colors(tone);
                let fg_rgba: Rgba = fg_hsla.into();
                let card_tint = composite(tint_bg, rgb(p.surface_card));
                let card_tint_ratio = contrast_ratio(fg_rgba, card_tint);
                assert!(
                    card_tint_ratio >= 4.5,
                    "mode={mode:?} badge {tone:?} over surface_card tint contrast {card_tint_ratio:.2} < 4.5"
                );
                for (surf_name, surf_hex) in
                    [("bg", p.bg), ("surface_card", p.surface_card), ("s2", p.s2)]
                {
                    let plain_ratio = contrast_ratio(fg_rgba, rgb(surf_hex));
                    assert!(
                        plain_ratio >= 4.5,
                        "mode={mode:?} tone {tone:?} on {surf_name} contrast {plain_ratio:.2} < 4.5"
                    );
                    if mode == ThemeMode::Dark || surf_hex == p.bg || tone == StatusTone::Done {
                        let tinted = composite(tint_bg, rgb(surf_hex));
                        let tinted_ratio = contrast_ratio(fg_rgba, tinted);
                        assert!(
                            tinted_ratio >= 4.5,
                            "mode={mode:?} badge {tone:?} over {surf_name} tint contrast {tinted_ratio:.2} < 4.5"
                        );
                    }
                }
            }

            let taint_card = contrast_ratio(rgb(p.taint), rgb(p.surface_card));
            let taint_s2 = contrast_ratio(rgb(p.taint), rgb(p.s2));
            assert!(
                taint_card >= 4.5,
                "mode={mode:?} taint on card {taint_card:.2} < 4.5"
            );
            assert!(
                taint_s2 >= 4.5,
                "mode={mode:?} taint on s2 {taint_s2:.2} < 4.5"
            );

            let (act_bg, act_fg) = primary_action_style(p, true);
            assert!(contrast_ratio(act_fg, act_bg) >= 4.5);

            let (halt_fg, halt_bg, _) = p.halt_pill_colors();
            assert!(contrast_ratio(halt_fg, composite(halt_bg, rgb(p.bg))) >= 4.5);

            let (danger_fg, danger_bg, _) = danger_pill_colors(p);
            assert!(contrast_ratio(danger_fg, composite(danger_bg, rgb(p.bg))) >= 4.5);
        }
    }

    #[test]
    fn scale_arrays_ascend_and_match_named_steps() {
        assert_eq!(
            SPACE_SCALE,
            [
                2.0, 4.0, 6.0, 8.0, 10.0, 12.0, 14.0, 16.0, 20.0, 24.0, 32.0, 48.0, 72.0
            ]
        );
        assert_eq!(space::S0_5U, 2.0);
        assert_eq!(space::S1_5U, 6.0);
        assert_eq!(space::S2_5U, 10.0);
        assert_eq!(space::S3_5U, 14.0);
        assert_eq!(border::HAIRLINE, 1.0);
        assert_eq!(RADIUS_SCALE, [5.0, 7.0, 9.0, 12.0, 16.0, 22.0, 999.0]);
        assert_eq!(
            TYPE_SCALE,
            [
                (10.0, 13.0),
                (11.0, 15.0),
                (12.5, 18.0),
                (14.0, 22.0),
                (15.5, 22.0),
                (19.0, 26.0),
                (27.0, 34.0),
                (40.0, 44.0)
            ]
        );
        assert!(SPACE_SCALE.windows(2).all(|w| w[0] < w[1]));
        assert!(RADIUS_SCALE.windows(2).all(|w| w[0] < w[1]));
        assert!(TYPE_SCALE.windows(2).all(|w| w[0].0 < w[1].0));

        let space_legacy = [
            space::legacy::PX0_5,
            space::legacy::PX1,
            space::legacy::PX1_5,
            space::legacy::PX2_5,
            space::legacy::PX3,
            space::legacy::PX3_5,
            space::legacy::PX4_5,
            space::legacy::PX5,
            space::legacy::PX5_5,
            space::legacy::PX6_5,
            space::legacy::PX7,
            space::legacy::PX7_5,
            space::legacy::PX8_5,
            space::legacy::PX9,
            space::legacy::PX11,
            space::legacy::PX13,
            space::legacy::PX15,
            space::legacy::PX18,
            space::legacy::PX22,
            space::legacy::PX26,
            space::legacy::PX28,
            space::legacy::PX34,
            space::legacy::PX36,
        ];
        assert_eq!(
            space_legacy,
            [
                0.5, 1.0, 1.5, 2.5, 3.0, 3.5, 4.5, 5.0, 5.5, 6.5, 7.0, 7.5, 8.5, 9.0, 11.0, 13.0,
                15.0, 18.0, 22.0, 26.0, 28.0, 34.0, 36.0
            ]
        );
        assert!(space_legacy.iter().all(|v| !SPACE_SCALE.contains(v)));

        assert_eq!(border::THICK, 2.0);
        let radius_legacy = [radius::legacy::R4, radius::legacy::R6, radius::legacy::R8];
        assert_eq!(radius_legacy, [4.0, 6.0, 8.0]);
        assert!(radius_legacy.iter().all(|v| !RADIUS_SCALE.contains(v)));
        assert_eq!(genui::FORM_FIELD_MIN_HEIGHT_PX, 34.0);
        assert_eq!(genui::PROPOSAL_TITLE_MIN_WIDTH_PX, 160.0);
        assert_eq!(thread_layout::READING_MAX_WIDTH_PX, 780.0);
        assert_eq!(thread_layout::OTHER_BODY_LINE_HEIGHT_PX, 19.0);

        let type_legacy = [
            type_scale::legacy::T9_5,
            type_scale::legacy::T10_5,
            type_scale::legacy::T11_5,
            type_scale::legacy::T12,
            type_scale::legacy::T13,
            type_scale::legacy::T13_5,
        ];
        assert_eq!(type_legacy, [9.5, 10.5, 11.5, 12.0, 13.0, 13.5]);
        assert!(
            type_legacy
                .iter()
                .all(|v| TYPE_SCALE.iter().all(|(size, _)| size != v))
        );

        let lh_legacy = [
            type_scale::legacy::LH_16,
            type_scale::legacy::LH_16_5,
            type_scale::legacy::LH_17,
            type_scale::legacy::LH_17_5,
            type_scale::legacy::LH_18_5,
            type_scale::legacy::LH_19,
            type_scale::legacy::LH_19_5,
            type_scale::legacy::LH_20,
            type_scale::legacy::LH_21,
            type_scale::legacy::LH_24,
        ];
        assert_eq!(
            lh_legacy,
            [16.0, 16.5, 17.0, 17.5, 18.5, 19.0, 19.5, 20.0, 21.0, 24.0]
        );
        assert!(
            lh_legacy
                .iter()
                .all(|v| TYPE_SCALE.iter().all(|(_, lh)| lh != v))
        );
    }

    #[test]
    fn every_card_state_has_distinct_glyph_and_label() {
        let states = [
            "QUEUED",
            "WORKING",
            "NEEDS_YOU",
            "BLOCKED",
            "PAUSED",
            "READY_TO_MERGE",
            "PR_OPEN",
            "MERGED",
            "ABORTING",
            "CANCELLED",
            "IDLE",
        ];
        let mut glyphs = std::collections::HashSet::new();
        let mut labels = std::collections::HashSet::new();
        for s in states {
            let spec = badge_for_card_state(s);
            assert!(!spec.glyph.is_empty());
            assert!(!spec.label.is_empty());
            assert!(glyphs.insert(spec.glyph), "duplicate glyph for {s}");
            assert!(labels.insert(spec.label), "duplicate label for {s}");
        }
    }

    #[test]
    fn top_highlight_hairline_is_zero_sized_absolute_and_invisible() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            for strong in [false, true] {
                let mut hairline = top_highlight_hairline(palette, strong);
                let style = hairline.style();
                assert_eq!(style.position, Some(gpui::Position::Absolute));
                assert_eq!(
                    style.size.width,
                    Some(gpui::Length::Definite(px(0.0).into()))
                );
                assert_eq!(
                    style.size.height,
                    Some(gpui::Length::Definite(px(0.0).into()))
                );
                assert!(style.background.is_none());
            }
        }
    }

    #[test]
    fn rounded_surface_helpers_avoid_rectangular_overflow_mask_clipping() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            let surfaces = [
                ("card_surface", card_surface(palette)),
                ("amber_rimmed_card", amber_rimmed_card(palette)),
                ("elevated_surface", elevated_surface(palette)),
                ("popover_surface", popover_surface(palette)),
            ];
            for (name, mut surface) in surfaces {
                let style = surface.style();
                assert_ne!(
                    style.overflow.x,
                    Some(gpui::Overflow::Hidden),
                    "{name} must not set rectangular overflow_hidden mask over rounded/shadowed children"
                );
                assert_ne!(
                    style.overflow.y,
                    Some(gpui::Overflow::Hidden),
                    "{name} must not set rectangular overflow_hidden mask over rounded/shadowed children"
                );
                assert!(
                    style.corner_radii.top_left.is_some(),
                    "{name} must preserve rounded corner_radii"
                );
            }
        }
    }

    #[test]
    fn hover_and_active_style_refinements_preserve_corner_radii() {
        use gpui::Refineable;

        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        let mut base_div = div()
            .rounded(px(radius::MD))
            .bg(rgba(0x00000000))
            .border_1()
            .border_color(rgba(0x00000000));
        let mut hover_ref = gpui::StyleRefinement::default();
        hover_ref = hover_ref
            .bg(palette.sidebar_hover_bg())
            .shadow(palette.lift_2());
        let mut active_ref = gpui::StyleRefinement::default();
        active_ref = active_ref
            .bg(palette.sidebar_active_bg())
            .shadow(palette.lift_1());

        let mut resolved = gpui::Style::default();
        resolved.refine(base_div.style());
        resolved.refine(&hover_ref);
        resolved.refine(&active_ref);

        let expected = gpui::AbsoluteLength::Pixels(px(radius::MD));
        assert_eq!(resolved.corner_radii.top_left, expected);
        assert_eq!(resolved.corner_radii.top_right, expected);
        assert_eq!(resolved.corner_radii.bottom_left, expected);
        assert_eq!(resolved.corner_radii.bottom_right, expected);
    }

    #[test]
    fn formats_shortcuts_for_macos_and_windows_linux() {
        assert_eq!(primary_shortcut_hint_for_os(true, "K"), "⌘K");
        assert_eq!(primary_shortcut_hint_for_os(false, "K"), "Ctrl+K");
        assert_eq!(primary_shortcut_hint_for_os(true, "U"), "⌘U");
        assert_eq!(primary_shortcut_hint_for_os(false, "U"), "Ctrl+U");
        assert_eq!(primary_shortcut_hint_for_os(true, "\\"), "⌘\\");
        assert_eq!(primary_shortcut_hint_for_os(false, "\\"), "Ctrl+\\");

        assert_eq!(
            format_shortcut_for_os(true, ShortcutMods::PRIMARY_SHIFT, "T"),
            "⇧⌘T"
        );
        assert_eq!(
            format_shortcut_for_os(false, ShortcutMods::PRIMARY_SHIFT, "T"),
            "Ctrl+Shift+T"
        );

        assert_eq!(
            format_shortcut_for_os(true, ShortcutMods::HALT, "."),
            "⌃⌥⌘."
        );
        assert_eq!(
            format_shortcut_for_os(false, ShortcutMods::HALT, "."),
            "Ctrl+Alt+."
        );

        let alt_only = ShortcutMods {
            alt: true,
            ..ShortcutMods::default()
        };
        assert_eq!(format_shortcut_for_os(true, alt_only, "1"), "⌥1");
        assert_eq!(format_shortcut_for_os(false, alt_only, "1"), "Alt+1");

        let shift_only = ShortcutMods {
            shift: true,
            ..ShortcutMods::default()
        };
        assert_eq!(format_shortcut_for_os(true, shift_only, "Enter"), "⇧Enter");
        assert_eq!(
            format_shortcut_for_os(false, shift_only, "Enter"),
            "Shift+Enter"
        );

        assert_eq!(
            SHORTCUT_SEARCH_HINT,
            primary_shortcut_hint_for_os(IS_MACOS, "K")
        );
        assert_eq!(
            SHORTCUT_ATTACH_HINT,
            primary_shortcut_hint_for_os(IS_MACOS, "U")
        );
        assert_eq!(
            SHORTCUT_HALT_HINT,
            format_shortcut_for_os(IS_MACOS, ShortcutMods::HALT, ".")
        );
        assert_eq!(
            SHORTCUT_THEME_HINT,
            format_shortcut_for_os(IS_MACOS, ShortcutMods::PRIMARY_SHIFT, "T")
        );
    }

    #[test]
    fn matches_primary_shortcut_modifier_per_os() {
        let cmd_only = gpui::Modifiers {
            platform: true,
            ..Default::default()
        };
        let ctrl_only = gpui::Modifiers {
            control: true,
            ..Default::default()
        };
        let alt_only = gpui::Modifiers {
            alt: true,
            ..Default::default()
        };
        let none = gpui::Modifiers::default();

        assert!(is_primary_shortcut_modifier_for_os(true, &cmd_only));
        assert!(!is_primary_shortcut_modifier_for_os(true, &ctrl_only));
        assert!(!is_primary_shortcut_modifier_for_os(true, &alt_only));
        assert!(!is_primary_shortcut_modifier_for_os(true, &none));

        assert!(is_primary_shortcut_modifier_for_os(false, &ctrl_only));
        assert!(is_primary_shortcut_modifier_for_os(false, &cmd_only));
        assert!(!is_primary_shortcut_modifier_for_os(false, &alt_only));
        assert!(!is_primary_shortcut_modifier_for_os(false, &none));
    }

    #[test]
    fn ssot_palette_tokens_and_source_modules_have_no_hardcoded_hex_colors() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let p = ThemePalette::for_mode(mode);
            let (on_danger_fg, danger_bg) = p.danger_solid_colors();
            assert_ne!(on_danger_fg, danger_bg);
            assert_eq!(p.ansi_16.len(), 16);
            assert_ne!(p.text_selection_bg, 0);
        }
        assert_eq!(DARK_PALETTE.ember, 0xc5adff);
        assert_eq!(LIGHT_PALETTE.ember, 0x6442ba);
        assert_eq!(transparent().a, 0.0);

        let src_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for entry in std::fs::read_dir(&src_dir).expect("read src dir") {
            let path = entry.expect("dir entry").path();
            if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                continue;
            }
            let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if matches!(file_name, "theme.rs" | "server_host.rs") {
                continue;
            }
            let contents = std::fs::read_to_string(&path).expect("read source file");
            for (line_no, line) in contents.lines().enumerate() {
                assert!(
                    !line.contains("rgb(0x") && !line.contains("rgba(0x"),
                    "raw hex color literal outside theme.rs in {}:{}: {}",
                    file_name,
                    line_no + 1,
                    line.trim()
                );
            }
        }
    }

    #[test]
    fn inline_code_bg_is_transparent_and_not_ember_in_dark_and_light_themes() {
        fn channel_lin(v: f32) -> f32 {
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        }
        fn rel_luminance(c: Rgba) -> f32 {
            0.2126 * channel_lin(c.r) + 0.7152 * channel_lin(c.g) + 0.0722 * channel_lin(c.b)
        }
        fn contrast_ratio(a: Rgba, b: Rgba) -> f32 {
            let la = rel_luminance(a);
            let lb = rel_luminance(b);
            let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
            (hi + 0.05) / (lo + 0.05)
        }

        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let p = ThemePalette::for_mode(mode);
            let code_bg = p.inline_code_bg();
            let ember_tint = p.tint_bg(p.ember);
            assert_eq!(code_bg.a, 0.0);
            assert_ne!(code_bg, ember_tint);

            let fg_vs_bg = contrast_ratio(rgb(p.ember), rgb(p.bg));
            let fg_vs_bubble = contrast_ratio(rgb(p.ember), rgb(p.s2));
            let min_ratio = match mode {
                ThemeMode::Dark => 6.0,
                ThemeMode::Light => 4.5,
            };
            assert!(
                fg_vs_bg >= min_ratio,
                "mode={mode:?} ember vs bg contrast {fg_vs_bg:.2} < {min_ratio}"
            );
            assert!(
                fg_vs_bubble >= min_ratio,
                "mode={mode:?} ember vs bubble contrast {fg_vs_bubble:.2} < {min_ratio}"
            );
        }
    }
}
