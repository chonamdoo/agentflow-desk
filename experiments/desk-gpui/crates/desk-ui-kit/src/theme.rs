use gpui::{
    BoxShadow, Div, FontWeight, Hsla, IntoElement, ParentElement, Rgba, SharedString, Styled, div,
    point, px, rgb, rgba,
};

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellMetrics {
    pub sidebar: SidebarMetrics,
    pub settings: SettingsMetrics,
    pub header_height: f32,
    pub home_logo: f32,
    mac_header_height: f32,
    compact_header_height: f32,
    compact_home_logo: f32,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidebarMetrics {
    pub logo: f32,
    pub min_width: f32,
    pub max_width: f32,
    pub viewport_share: f32,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsMetrics {
    pub navigation_height: f32,
    pub navigation_weight: f32,
    pub selected_weight: f32,
    pub section_weight: f32,
    pub label_size: f32,
    pub label_weight: f32,
    pub text_leading: f32,
    pub caption_leading: f32,
    pub hint_size: f32,
    pub hint_leading: f32,
    pub hint_gap: f32,
    pub row_inset: f32,
    pub section_gap: f32,
}

impl SettingsMetrics {
    pub fn navigation_hit(&self) -> f32 {
        self.navigation_height.max(component_size::CONTROL_LG)
    }

    pub fn navigation_edge(&self) -> f32 {
        border::HAIRLINE / 2.0
    }

    pub fn navigation_fill(&self) -> f32 {
        self.navigation_height - border::HAIRLINE
    }

    pub fn section_height(&self) -> f32 {
        type_scale::BODY * self.text_leading
    }

    pub fn section_inset(&self) -> f32 {
        self.section_gap - space::S1U
    }

    pub fn label_height(&self) -> f32 {
        self.label_size * self.text_leading
    }

    pub fn hint_height(&self) -> f32 {
        self.hint_size * self.hint_leading
    }
}

impl ShellMetrics {
    pub fn top_bar_height(&self, viewport: f32) -> f32 {
        if viewport < project_home_layout::STARTER_GRID_MIN {
            self.compact_header_height
        } else {
            self.mac_header_height
        }
    }

    pub fn home_logo_size(&self, width: f32) -> f32 {
        if width < project_home_layout::STARTER_GRID_MIN {
            self.compact_home_logo
        } else {
            self.home_logo
        }
    }
}

pub static SHELL_METRICS: std::sync::LazyLock<ShellMetrics> = std::sync::LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../../../design/tokens/web-shell.json"))
        .expect("invalid shared shell dimensions")
});

struct ShellColors {
    mint: u32,
    switch_off: u32,
    sidebar: u32,
    canvas: u32,
}

static SHELL_COLORS: std::sync::LazyLock<(ShellColors, ShellColors)> =
    std::sync::LazyLock::new(|| {
        let tokens: serde_json::Value =
            serde_json::from_str(include_str!("../../../../../design/tokens/preview.json"))
                .expect("invalid shared shell palette");
        let read = |mode: &str| {
            let color = |key: &str| {
                let value = tokens[mode][key]
                    .as_str()
                    .and_then(|s| s.strip_prefix('#'))
                    .filter(|s| s.len() == 6)
                    .expect("missing shell RGB");
                u32::from_str_radix(value, 16).expect("invalid shell RGB")
            };
            ShellColors {
                mint: color("mint"),
                switch_off: color("switchOff"),
                sidebar: color("sidebar"),
                canvas: color("canvas"),
            }
        };
        (read("dark"), read("light"))
    });

pub const SIDEBAR_WIDTH_PX: f32 = 260.0;
pub const BRAND_AMBER_HEX: u32 = generated_tokens::BRAND_AMBER_HEX;
pub const BRAND_TILE_BG_HEX: u32 = generated_tokens::palette::DARK.brand_tile_bg;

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

#[path = "generated_spacing.rs"]
pub mod generated_spacing;
#[path = "generated_tokens.rs"]
pub mod generated_tokens;

pub mod space {
    pub const fn both_sides(inset: f32) -> f32 {
        inset + inset
    }

    pub use super::generated_spacing::{
        S0_5U, S1_5U, S1U, S2_5U, S2U, S3_5U, S3U, S4U, S5U, S6U, S7U, S8U, S9U,
    };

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
        pub const PX19: f32 = 19.0;
        pub const PX23: f32 = 23.0;
        pub const PX30: f32 = 30.0;
        pub const PX33: f32 = 33.0;
        pub const PX38: f32 = 38.0;
        pub const PX40: f32 = 40.0;
        pub const PX44: f32 = 44.0;
        pub const PX46: f32 = 46.0;
        pub const PX52: f32 = 52.0;
        pub const PX56: f32 = 56.0;
        pub const PX60: f32 = 60.0;
        pub const PX64: f32 = 64.0;
    }
}

pub const SPACE_SCALE: [f32; generated_spacing::SPACE_SCALE.len()] = generated_spacing::SPACE_SCALE;

pub mod border {
    pub use super::generated_tokens::border::*;
    pub mod legacy {
        pub const W1_5: f32 = super::FOCUS;
    }
}

pub mod opacity {
    pub use super::generated_tokens::opacity::*;
    pub const HIDDEN: f32 = 0.0;
    pub const FULL: f32 = 1.0;
    pub const HOVER: f32 = 0.88;
    pub const ACTIVE: f32 = 0.76;

    pub mod legacy {
        pub const O0_35: f32 = 0.35;
        pub const O0_6: f32 = 0.6;
        pub const O0_65: f32 = 0.65;
    }
}

pub mod dim {
    pub const TRAFFIC_LIGHT_X: f32 = 14.0;
    pub const TRAFFIC_LIGHT_Y: f32 = 20.0;
    pub mod legacy {
        pub const D80: f32 = 80.0;
        pub const D84: f32 = 84.0;
        pub const D88: f32 = 88.0;
        pub const D90: f32 = 90.0;
        pub const D96: f32 = 96.0;
        pub const D100: f32 = 100.0;
        pub const D106: f32 = 106.0;
        pub const D108: f32 = 108.0;
        pub const D110: f32 = 110.0;
        pub const D120: f32 = 120.0;
        pub const D124: f32 = 124.0;
        pub const D130: f32 = 130.0;
        pub const D140: f32 = 140.0;
        pub const D150: f32 = 150.0;
        pub const D152: f32 = 152.0;
        pub const D156: f32 = 156.0;
        pub const D160: f32 = 160.0;
        pub const D168: f32 = 168.0;
        pub const D180: f32 = 180.0;
        pub const D184: f32 = 184.0;
        pub const D190: f32 = 190.0;
        pub const D196: f32 = 196.0;
        pub const D200: f32 = 200.0;
        pub const D210: f32 = 210.0;
        pub const D220: f32 = 220.0;
        pub const D230: f32 = 230.0;
        pub const D240: f32 = 240.0;
        pub const D248: f32 = 248.0;
        pub const D250: f32 = 250.0;
        pub const D256: f32 = 256.0;
        pub const D260: f32 = 260.0;
        pub const D280: f32 = 280.0;
        pub const D288: f32 = 288.0;
        pub const D292: f32 = 292.0;
        pub const D320: f32 = 320.0;
        pub const D330: f32 = 330.0;
        pub const D360: f32 = 360.0;
        pub const D370: f32 = 370.0;
        pub const D400: f32 = 400.0;
        pub const D420: f32 = 420.0;
        pub const D540: f32 = 540.0;
        pub const D560: f32 = 560.0;
        pub const D580: f32 = 580.0;
        pub const D600: f32 = 600.0;
        pub const D620: f32 = 620.0;
        pub const D640: f32 = 640.0;
        pub const D660: f32 = 660.0;
        pub const D680: f32 = 680.0;
        pub const D720: f32 = 720.0;
        pub const D760: f32 = 760.0;
        pub const D800: f32 = 800.0;
        pub const D860: f32 = 860.0;
        pub const D900: f32 = 900.0;
        pub const D960: f32 = 960.0;
        pub const D1040: f32 = 1040.0;
        pub const D1120: f32 = 1120.0;
        pub const D1440: f32 = 1440.0;
    }
}

pub mod nara_layout {
    use super::{border, component_size, dim, space, type_scale};

    pub const ZERO_PX: f32 = 0.0;
    pub const ONE_PX: f32 = border::HAIRLINE;
    pub const FOCUS_RING_WIDTH_PX: f32 = border::FOCUS;
    pub const SIDEBAR_WIDE_PX: f32 = dim::legacy::D248;
    pub const SIDEBAR_NARROW_PX: f32 = 216.0;
    pub const SIDEBAR_TOP_INSET_PX: f32 = space::S1_5U;
    pub const SIDEBAR_HEADER_HEIGHT_PX: f32 = space::legacy::PX40;
    pub const HEADER_HEIGHT_PX: f32 = space::legacy::PX52;
    pub const HEADER_CENTER_Y_PX: f32 = space::legacy::PX26;
    pub const TRAFFIC_LIGHT_DIAMETER_PX: f32 = space::S3U;
    pub const TRAFFIC_LIGHT_X_PX: f32 = dim::TRAFFIC_LIGHT_X;
    pub const TRAFFIC_LIGHT_Y_PX: f32 = dim::TRAFFIC_LIGHT_Y;
    pub const BRAND_ICON_PX: f32 = component_size::AVATAR_SM;
    pub const DOCK_WIDTH_PX: f32 = dim::legacy::D400;
    pub const RSTACK_GAP_PX: f32 = space::S3U;
    pub const PIP_COLLAPSED_HEIGHT_PX: f32 = space::S8U;
    pub const PIP_DEFAULT_HEIGHT_PX: f32 = dim::legacy::D220;
    pub const PIP_MIN_STACK_HEIGHT_PX: f32 = 480.0;
    pub const LANDSCAPE_COMPACT_MAX_HEIGHT_PX: f32 = 480.0;
    pub const BREAKPOINT_PHONE_MAX_PX: f32 = 700.0;
    pub const BREAKPOINT_NARROW_MAX_PX: f32 = 1023.0;
    pub const BREAKPOINT_OVERLAY_MAX_PX: f32 = 1180.0;
    pub const OVERFLOW_FADE_THRESHOLD_PX: f32 = border::HAIRLINE;
    pub const TOP_FADE_HEIGHT_PX: f32 = space::S6U;
    pub const BOTTOM_FADE_HEIGHT_PX: f32 = space::legacy::PX56;
    pub const SIDEBAR_TOP_FADE_HEIGHT_PX: f32 = space::S4U;
    pub const SIDEBAR_BOTTOM_FADE_HEIGHT_PX: f32 = space::legacy::PX28;
    pub const CENTER_TOP_FADE_HEIGHT_PX: f32 = space::S5U;
    pub const CENTER_BOTTOM_FADE_HEIGHT_PX: f32 = space::legacy::PX28;
    pub const HOST_ALERT_WIDTH_PX: f32 = dim::legacy::D240;
    pub const OVERVIEW_CARD_WIDTH_PX: f32 = HOST_ALERT_WIDTH_PX + space::S4U;
    pub const OVERVIEW_RAIL_WIDTH_PX: f32 = OVERVIEW_CARD_WIDTH_PX + space::S3U;
    pub const HOST_BAR_HEIGHT_PX: f32 = space::legacy::PX44;
    pub const HOST_BAR_MAX_WIDTH_PX: f32 = dim::legacy::D680;
    pub const HOST_TITLE_LINES: usize = 2;

    pub fn compact_notice_max_height(expanded: bool) -> f32 {
        let title = type_scale::LH_UI * HOST_TITLE_LINES as f32;
        let metrics = type_scale::LH_XS2 * 2.0;
        let header = space::S3U + title + space::S0_5U + metrics;
        if expanded {
            header + type_scale::LH_XS2 + component_size::CONTROL_SM + space::S2U
        } else {
            header
        }
    }

    pub const HOST_SERVER_HEADER_HEIGHT_PX: f32 = space::legacy::PX36;
    pub const HOST_SERVER_ROW_HEIGHT_PX: f32 = space::legacy::PX44;
    pub const HOST_COPY_BUTTON_PX: f32 = space::S7U;
    pub const FILTER_CAPSULE_HEIGHT_PX: f32 = component_size::CONTROL_SM;
    pub const PREVIEW_VISIBLE_ROWS: usize = 3;
    pub const MAX_HEAD_ACTIONS: usize = 3;
    pub const MAX_ALERT_BUTTONS: usize = 2;
    pub const IME_COMPOSING_KEY_CODE: u32 = 229;
    pub const FLOW_DOT_SIZE_PX: f32 = space::S2_5U;
    pub const FLOW_LINE_HEIGHT_PX: f32 = border::THICK;
    pub const PROGRESS_BAR_HEIGHT_PX: f32 = space::S1_5U;
    pub const STATUS_DOT_PX: f32 = space::S2U;
    pub const AVATAR_THUMB_PX: f32 = component_size::AVATAR_MD;
    pub const MEDIA_THUMB_PX: f32 = space::S8U;
    pub const SIDEBAR_FOOTER_FOLD_HEIGHT_PX: f32 = 720.0;
    pub const SIDEBAR_FOOTER_COMPACT_LEAD: f32 = 0.53;
    pub const MODEL_PICKER_WIDE_WIDTH_PX: f32 = 640.0;
    pub const MODEL_PICKER_HEIGHT_PX: f32 = 456.0;
    pub const MODEL_PICKER_RAIL_WIDTH_PX: f32 = 44.0;
    pub const MODEL_PICKER_EFFORT_WIDTH_PX: f32 = 168.0;
    pub const MODEL_PICKER_LIST_MAX_HEIGHT_PX: f32 = 280.0;
    pub const MODEL_PICKER_BODY_MIN_HEIGHT_PX: f32 = 220.0;
    pub const USAGE_OVERLAY_WIDTH_PX: f32 = dim::legacy::D760;
    pub const NARA_USAGE_OVERLAY_NARROW_WRAP_PX: f32 = dim::legacy::D760;
    pub const USAGE_OVERLAY_HEIGHT_PX: f32 = dim::legacy::D680;
    pub const USAGE_OVERLAY_MARGIN_PX: f32 = space::S4U;
    pub const SETTINGS_OVERLAY_WIDTH_PX: f32 = 1032.0;
    pub const SETTINGS_OVERLAY_HEIGHT_PX: f32 = 748.0;
    pub const SETTINGS_OVERLAY_NAV_WIDTH_PX: f32 = 213.0;
    pub const SETTINGS_OVERLAY_MARGIN_PX: f32 = space::S4U;
    pub const SETTINGS_OVERLAY_HEADER_HEIGHT_PX: f32 = space::legacy::PX56;
    pub const SETTINGS_OVERLAY_SINGLE_COL_WIDTH_PX: f32 = dim::legacy::D720;
    pub const SETTINGS_OVERLAY_SINGLE_COL_HEIGHT_PX: f32 = dim::legacy::D540;
    pub const USAGE_FILTER_MAX_WIDTH_PX: f32 = dim::legacy::D160;
    pub const USAGE_FILTER_MENU_WIDTH_PX: f32 = dim::legacy::D240;
    pub const USAGE_CARD_MIN_WIDTH_PX: f32 = dim::legacy::D280;
    pub const USAGE_LIMIT_BAR_HEIGHT_PX: f32 = space::S1_5U;
    pub const USAGE_LIMIT_TICK_WIDTH_PX: f32 = border::THICK;
    pub const USAGE_LIMIT_TICK_HALF_OFFSET_PX: f32 = -border::HAIRLINE;
    pub const USAGE_LIMIT_TICK_HEIGHT_PX: f32 = space::S3_5U;
    pub const USAGE_DAILY_CHART_HEIGHT_PX: f32 = 72.0;
    pub const USAGE_DAILY_BAR_MAX_WIDTH_PX: f32 = space::legacy::PX40;
    pub const QUESTION_DOCK_SIDE_INSET_PX: f32 = space::S5U;
    pub const QUESTION_DOCK_OVERLAP_PX: f32 = space::S5U;
    pub const QUESTION_DOCK_MAX_HEIGHT_PX: f32 = 430.0;
    pub const QUESTION_DOCK_MAX_HEIGHT_RATIO: f32 = 0.5;
    pub const QUESTION_DOCK_SHORT_MAX_HEIGHT_PX: f32 = 208.0;
    pub const QUESTION_DOCK_SHORT_CHROME_RESERVE_PX: f32 = 108.0;
    pub const QUESTION_DOCK_HEADER_RESERVE_PX: f32 = 148.0;
    pub const QUESTION_DOCK_BODY_MIN_HEIGHT_PX: f32 = 64.0;
    pub const QUESTION_DOCK_COLLAPSED_HEIGHT_PX: f32 = space::legacy::PX44;
    pub const QUESTION_DOCK_KEYBADGE_SIZE_PX: f32 = space::S6U;
    pub const QUESTION_DOCK_INDICATOR_SIZE_PX: f32 = space::S5U;
    pub const QUESTION_DOCK_MAX_SHORTCUT_INDEX: usize = 9;
    pub const QUESTION_DOCK_BODY_BOTTOM_PAD_PX: f32 = space::S7U;
    pub const QUESTION_DOCK_ROW_MIN_HEIGHT_PX: f32 = space::legacy::PX36;
    pub const QUESTION_DOCK_COMPOSER_MIN_HEIGHT_PX: f32 = space::legacy::PX44;
    pub const QUESTION_DOCK_INPUT_MAX_HEIGHT_PX: f32 = 120.0;
    pub const NARA_WIDE_MIN_WIDTH_PX: f32 = 1180.0;
    pub const NARA_MEDIUM_MIN_WIDTH_PX: f32 = 860.0;
    pub const NARA_COMPACT_MIN_HEIGHT_PX: f32 = 480.0;
    pub const MAIN_WINDOW_MIN_WIDTH_PX: f32 = dim::legacy::D400;
    pub const MAIN_WINDOW_MIN_HEIGHT_PX: f32 = 380.0;
    pub const NARA_OVERLAY_DRAWER_MAX_WIDTH_PX: f32 = dim::legacy::D400;
    pub const NARA_DRAWER_GUTTER_PX: f32 = space::legacy::PX56;
    pub const NARA_MEDIUM_OVERLAY_RATIO: f32 = 0.6;
    pub const NARA_SIDEBAR_DRAWER_MAX_WIDTH_PX: f32 = 304.0;
    pub const THREAD_DOCK_WIDTH_MIN_PX: f32 = 282.0;
    pub const THREAD_DOCK_WIDTH_MAX_PX: f32 = 326.0;
    pub const THREAD_DOCK_WIDTH_RATIO: f32 = 0.21;
    pub const CONNECTION_LINE_HEIGHT_PX: f32 = 40.0;
    pub const SWITCH_WIDTH_PX: f32 = 38.0;
    pub const SWITCH_HEIGHT_PX: f32 = 22.0;
    pub const SWITCH_KNOB_PX: f32 = 18.0;
    pub const HEADER_THREAD_BUTTON_HEIGHT_PX: f32 = 34.0;

    pub fn thread_dock_width_px(viewport_width: f32) -> f32 {
        (viewport_width * THREAD_DOCK_WIDTH_RATIO)
            .clamp(THREAD_DOCK_WIDTH_MIN_PX, THREAD_DOCK_WIDTH_MAX_PX)
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ShellBreakpoint {
        Phone,
        Narrow,
        OverlayDock,
        Wide,
    }

    pub fn resolve_shell_breakpoint(width: f32, height: f32) -> ShellBreakpoint {
        if height < LANDSCAPE_COMPACT_MAX_HEIGHT_PX || width <= BREAKPOINT_PHONE_MAX_PX {
            ShellBreakpoint::Phone
        } else if width <= BREAKPOINT_NARROW_MAX_PX {
            ShellBreakpoint::Narrow
        } else if width <= BREAKPOINT_OVERLAY_MAX_PX {
            ShellBreakpoint::OverlayDock
        } else {
            ShellBreakpoint::Wide
        }
    }

    pub fn sidebar_width_for_viewport(width: f32, height: f32) -> f32 {
        match resolve_shell_breakpoint(width, height) {
            ShellBreakpoint::Phone => ZERO_PX,
            ShellBreakpoint::Narrow => SIDEBAR_NARROW_PX,
            ShellBreakpoint::OverlayDock | ShellBreakpoint::Wide => SIDEBAR_WIDE_PX,
        }
    }

    pub fn sidebar_header_total_height() -> f32 {
        SIDEBAR_TOP_INSET_PX + SIDEBAR_HEADER_HEIGHT_PX
    }

    pub fn sidebar_header_center_y() -> f32 {
        SIDEBAR_TOP_INSET_PX + SIDEBAR_HEADER_HEIGHT_PX * 0.5
    }

    pub fn header_center_y() -> f32 {
        HEADER_HEIGHT_PX * 0.5
    }

    pub fn traffic_light_center_y() -> f32 {
        TRAFFIC_LIGHT_Y_PX + TRAFFIC_LIGHT_DIAMETER_PX * 0.5
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct ScrollFadeEdges {
        pub top: bool,
        pub bottom: bool,
    }

    pub fn scroll_fade_edges(
        offset_y: f32,
        content_height: f32,
        viewport_height: f32,
    ) -> ScrollFadeEdges {
        if !offset_y.is_finite()
            || !content_height.is_finite()
            || !viewport_height.is_finite()
            || viewport_height <= ZERO_PX
        {
            return ScrollFadeEdges {
                top: false,
                bottom: false,
            };
        }
        let max_scroll = (content_height - viewport_height).max(ZERO_PX);
        let clamped_offset = offset_y.clamp(ZERO_PX, max_scroll);
        ScrollFadeEdges {
            top: clamped_offset > OVERFLOW_FADE_THRESHOLD_PX,
            bottom: (max_scroll - clamped_offset) > OVERFLOW_FADE_THRESHOLD_PX,
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct RstackLayout {
        pub overview_max_height: f32,
        pub pip_height: f32,
        pub pip_collapsed: bool,
        pub gap: f32,
    }

    pub fn resolve_rstack_layout(
        stack_height: f32,
        pip_present: bool,
        pip_expanded_height: f32,
        user_collapsed: bool,
    ) -> RstackLayout {
        let total = stack_height.max(ZERO_PX);
        if !pip_present {
            return RstackLayout {
                overview_max_height: total,
                pip_height: ZERO_PX,
                pip_collapsed: false,
                gap: ZERO_PX,
            };
        }
        let pip_collapsed = user_collapsed || total <= PIP_MIN_STACK_HEIGHT_PX;
        let desired_pip = if pip_collapsed {
            PIP_COLLAPSED_HEIGHT_PX
        } else {
            pip_expanded_height
                .max(PIP_COLLAPSED_HEIGHT_PX)
                .min((total - RSTACK_GAP_PX).max(PIP_COLLAPSED_HEIGHT_PX))
        };
        let pip_height = desired_pip.min(total);
        let remaining = (total - pip_height).max(ZERO_PX);
        let gap = if remaining > ZERO_PX {
            remaining.min(RSTACK_GAP_PX)
        } else {
            ZERO_PX
        };
        let overview_max_height = (remaining - gap).max(ZERO_PX);
        RstackLayout {
            overview_max_height,
            pip_height,
            pip_collapsed,
            gap,
        }
    }

    pub fn should_guard_ime_shortcut(is_composing: bool, key_code: Option<u32>) -> bool {
        is_composing || key_code == Some(IME_COMPOSING_KEY_CODE)
    }

    pub fn mac_traffic_light_inset(is_macos: bool) -> f32 {
        if is_macos {
            super::TRAFFIC_LIGHT_INSET_PX
        } else {
            ZERO_PX
        }
    }
}

pub mod component_size {
    pub use super::generated_tokens::component_size::*;
    pub const GROUP_AVATAR_SM: f32 = 18.0;
    pub const INLINE_ACTION_HEIGHT: f32 = super::space::S7U;
    pub const COMPOSER_ACTION_SIZE: f32 = super::space::S7U;
    pub const COMPACT_FIELD_HEIGHT: f32 = super::space::S7U;
    pub const REFRESH_BUTTON_SIZE: f32 = super::space::S6U;
    pub const LEADING_ICON_TILE_SIZE: f32 = super::space::S7U;
}

pub mod voice_toolbar {
    use super::{ThemeMode, border, component_size, space};
    pub const CONTROL: f32 = component_size::CONTROL_LG;
    pub const TASK: f32 = 68.0;
    pub const TASK_COMPACT: f32 = 60.0;
    pub const ICON: f32 = component_size::ICON_LG + border::HAIRLINE;
    pub const STOP: f32 = space::S2_5U + border::HAIRLINE;
    pub const WAVE_HEIGHT: f32 = component_size::CONTROL_MD;
    pub const SAMPLE_WIDTH: f32 = space::legacy::PX2_5;
    pub const SAMPLE_GAP: f32 = space::legacy::PX3;
    pub const SAMPLE_HEIGHT: f32 = space::legacy::PX3;
    pub const SAMPLE_RANGE: f32 = component_size::ICON_LG - border::HAIRLINE;
    pub const SAMPLE_OPACITY: f32 = 0.82;
    pub const FADE: f32 = 0.06;
    pub const NARROW: f32 = 500.0;
    pub const TEXT_MIN: f32 = 65.0;
    pub const LINE_HEIGHT: f32 = 25.0;

    pub struct Colors {
        pub foreground: u32,
        pub secondary: u32,
        pub panel: u32,
        pub chip: u32,
    }

    pub fn colors(mode: ThemeMode) -> Colors {
        match mode {
            ThemeMode::Light => Colors {
                foreground: super::generated_tokens::palette::LIGHT.fg,
                secondary: super::generated_tokens::palette::LIGHT.fg3,
                panel: super::generated_tokens::palette::LIGHT.s1,
                chip: super::generated_tokens::palette::LIGHT.s2,
            },
            ThemeMode::Dark => Colors {
                foreground: super::generated_tokens::palette::DARK.fg,
                secondary: super::generated_tokens::palette::DARK.fg3,
                panel: super::generated_tokens::palette::DARK.s1,
                chip: super::generated_tokens::palette::DARK.s2,
            },
        }
    }
}

pub mod composer_layout {
    use super::{component_size, space};
    pub const MIN_HEIGHT: f32 = component_size::COMPOSER_MIN_HEIGHT;
    pub const SEND: f32 = component_size::COMPOSER_BUTTON;
    pub const COMPACT_SEND: f32 = component_size::COMPOSER_COMPACT_BUTTON;
    pub const TEXT_MIN: f32 = COMPACT_SEND;
    pub const ACTION_GAP: f32 = space::S1U;
    pub const INSET: f32 = space::S4U;
    pub const TEXT_INSET: f32 = space::S1U;
    pub const FIELD_INSET: f32 = INSET + TEXT_INSET;
    pub const PAD_TOP: f32 = space::S4U;
    pub const PAD_TOP_COMPACT: f32 = space::S3U;
    pub const PAD_BOTTOM: f32 = space::S3U;
    pub const PAD_BOTTOM_COMPACT: f32 = space::S2U;
    pub const SECTION_GAP: f32 = space::S3U;
    pub const TOOLBAR_GAP: f32 = space::S2U;
    pub const CHIP_HEIGHT: f32 = component_size::COMPOSER_COMPACT_BUTTON;
    pub const CHIP_MAX_WIDTH: f32 = super::dim::legacy::D260;
    pub const FULL: f32 = 557.0;
    pub const INLINE_TOOLS: f32 = FULL + COMPACT_SEND * 4.0;
    pub const PERCENT: f32 = 337.0;
    pub const MODEL: f32 = 284.0;
    pub const PANEL: f32 = component_size::COMPOSER_PANEL;
}

pub mod spacing {
    pub const SUBAGENT_LIST_FRACTION: f32 = 0.6;
    pub const THREAD_ACTIONS_FRACTION: f32 = 0.45;
    pub const CHAT_TAIL_BREATHING_PX: f32 = super::space::legacy::PX28;
    pub const COMPOSER_TOP_GAP_PX: f32 = super::space::S4U;
    pub const COMPOSER_BOTTOM_PAD_PX: f32 = super::space::S5U;
}

pub mod sidebar_scroll {
    pub const LIST_MIN_HEIGHT_PX: f32 = super::space::S8U * 2.0;
    pub const SCROLLBAR_WIDTH_PX: f32 = super::space::S1U;
    pub const SCROLLBAR_INSET_PX: f32 = super::space::S0_5U;
    pub const SCROLLBAR_THUMB_MIN_PX: f32 = super::space::S6U;
    pub const OFFSCREEN_BUILD_PX: f32 = 400.0;
    pub const SAVED_POSITION_TOLERANCE_PX: f32 = 1.0;
}

pub mod genui {
    pub const FORM_FIELD_MIN_HEIGHT_PX: f32 = super::component_size::CONTROL_MD;
    pub const PROPOSAL_TITLE_MIN_WIDTH_PX: f32 = 160.0;
}

pub mod channels_ops {
    pub const MAX_WIDTH_PX: f32 = 860.0;
    pub const CONFIRM_CODE_INPUT_W_PX: f32 = 170.0;
}

pub mod workspace_content {
    use super::{dim, space, thread_layout};

    pub const WIDE_HEADER_MIN: f32 = dim::legacy::D600;
    pub const REPORT_MAX: f32 = 1060.0;

    #[derive(Clone, Copy)]
    pub struct Frame {
        pub width: f32,
        pub top: f32,
        pub inset: f32,
    }

    pub const REPORT_HEADER_GAP: f32 = space::S4U + space::S0_5U;

    pub fn settings(shared_header: bool) -> Frame {
        if shared_header {
            Frame {
                width: thread_layout::READING_MAX_WIDTH_PX,
                top: space::S7U + space::S0_5U,
                inset: space::S6U,
            }
        } else {
            Frame {
                width: thread_layout::READING_MAX_WIDTH_PX,
                top: space::S6U,
                inset: space::S6U,
            }
        }
    }

    pub const REPORT: Frame = Frame {
        width: REPORT_MAX,
        top: space::S5U,
        inset: space::S4U,
    };
}

pub mod settings_layout {
    pub const SWITCH_KNOB: f32 = super::component_size::ICON_LG;
    pub const SWITCH_INSET: f32 = super::space::S0_5U;
    pub const SWITCH_HEIGHT: f32 = SWITCH_KNOB + super::space::both_sides(SWITCH_INSET);
    pub const SWITCH_WIDTH: f32 = super::space::legacy::PX40;
    pub const ROLE_BUTTON_WIDTH: f32 = super::dim::legacy::D124;
    pub const MENU_WIDTH: f32 = super::dim::legacy::D240;
    pub const MENU_HEIGHT: f32 = super::dim::legacy::D280;
    pub const CARD_MAX_WIDTH_PX: f32 = super::dim::legacy::D760;
}

pub mod stored_page_layout {
    pub const CALLOUT_HEADER_GAP: f32 = super::space::S1_5U - super::border::HAIRLINE;
    pub const GRID_MIN: f32 = 760.0;
    pub const TITLE_MIN_WIDTH: f32 = 200.0;
    pub const CHART_MAX_HEIGHT: f32 = 64.0;
    pub const PREVIEW_FRAME_MIN: f32 = super::dim::legacy::D120;
    pub const COLUMN_MIN_WIDTH: f32 = 60.0;
}

pub mod project_home_layout {
    pub const CONTENT_MAX: f32 = super::thread_layout::READING_MAX_WIDTH_PX;
    pub const STARTER_HEIGHT: f32 = 112.0;
    pub const STARTER_GRID_MIN: f32 = 700.0;
    pub const HERO_TILE: f32 = 52.0;
    pub const HEADLINE: f32 = 32.0;
    pub const DESKTOP_RAIL_MIN: f32 = 970.0;
    pub fn rail_width(viewport: f32) -> f32 {
        let sidebar = &super::SHELL_METRICS.sidebar;
        (viewport * sidebar.viewport_share).clamp(sidebar.min_width, sidebar.max_width)
    }
}

pub mod thread_layout {
    pub const READING_MAX_WIDTH_PX: f32 = super::component_size::COMPOSER_MAX_WIDTH;
    pub const OTHER_BODY_LINE_HEIGHT_PX: f32 = 19.0;
    pub const SLASH_POPUP_WIDTH_PX: f32 = 380.0;
    pub const SLASH_FALLBACK_ANCHOR_X_PX: f32 = 280.0;
    pub const SLASH_FALLBACK_ANCHOR_Y_PX: f32 = 420.0;
}

pub mod turn_rail {
    use super::{
        border, component_size, generated_tokens::duration, opacity, radius, space, thread_layout,
        type_scale,
    };
    use std::time::Duration;

    pub const READING_COLUMN_WIDTH: f32 = thread_layout::READING_MAX_WIDTH_PX;
    pub const OUTER_MARGIN: f32 = space::S2U;
    pub const BRIDGE_WIDTH: f32 = space::S2U;
    pub const INNER_GAP: f32 = space::S2U;
    pub const HIT_WIDTH: f32 = space::S5U + space::S5U;
    pub const CARD_MIN_WIDTH: f32 = space::S9U + space::S9U + space::S7U + space::S7U;
    pub const CARD_MAX_WIDTH: f32 = space::S9U + space::S9U + space::S9U + space::S9U;
    pub const CARD_OFFSET_FROM_RAIL: f32 = space::S8U;
    pub const RAIL_ONLY_GUTTER_MIN: f32 = OUTER_MARGIN + HIT_WIDTH + INNER_GAP;
    pub const SIDE_BY_SIDE_GUTTER_MIN: f32 =
        OUTER_MARGIN + HIT_WIDTH + BRIDGE_WIDTH + CARD_MIN_WIDTH + INNER_GAP;
    pub const SIDE_BY_SIDE_RESERVE: f32 = OUTER_MARGIN + HIT_WIDTH + BRIDGE_WIDTH + INNER_GAP;
    pub const RAIL_ONLY_VIEWPORT_MIN: f32 = READING_COLUMN_WIDTH + RAIL_ONLY_GUTTER_MIN * 2.0;
    pub const SIDE_BY_SIDE_VIEWPORT_MIN: f32 = READING_COLUMN_WIDTH + SIDE_BY_SIDE_GUTTER_MIN * 2.0;
    pub const MAX_CARD_GUTTER_MIN: f32 =
        OUTER_MARGIN + HIT_WIDTH + BRIDGE_WIDTH + CARD_MAX_WIDTH + INNER_GAP;
    pub const MAX_CARD_VIEWPORT_MIN: f32 = READING_COLUMN_WIDTH + MAX_CARD_GUTTER_MIN * 2.0;

    pub const SAFE_VERTICAL_MARGIN: f32 = space::S3U;
    pub const HAS_MORE_HEIGHT: f32 = space::S6U;
    pub const BACK_BUTTON_HEIGHT: f32 = component_size::CONTROL_SM;
    pub const MIN_SLOT_STEP: f32 = space::S1U;
    pub const SHORT_SLOT_MAX_STEP: f32 = space::S3U;
    pub const SHORT_CLUSTER_MAX_COUNT: usize = 15;
    pub const MAX_SLOTS: usize = 120;
    pub const MIN_HIT_HEIGHT: f32 = component_size::CONTROL_SM;
    pub const MIN_VIEWPORT_HEIGHT: f32 =
        SAFE_VERTICAL_MARGIN + SAFE_VERTICAL_MARGIN + TWO_LINE_CARD_HEIGHT;
    pub const THREE_LINE_VIEWPORT_MIN: f32 =
        SAFE_VERTICAL_MARGIN + SAFE_VERTICAL_MARGIN + THREE_LINE_CARD_HEIGHT;

    pub const TICK_BASE_LENGTH: f32 = space::S2U;
    pub const TICK_ACTIVE_MIN_LENGTH: f32 = space::S4U;
    pub const TICK_WAVE: [f32; 6] = [
        space::S6U,
        space::S5U,
        space::S4U,
        space::S3_5U,
        space::S2_5U,
        space::S2U,
    ];
    pub const TICK_IDLE_THICKNESS: f32 = border::HAIRLINE;
    pub const TICK_ACTIVE_THICKNESS: f32 = border::THICK;
    pub const TICK_IDLE_OPACITY: f32 = opacity::SCRIM;
    pub const TICK_FULL_OPACITY: f32 = 1.0;
    pub const TICK_OFFSET_X: f32 = space::S2U;
    pub const BOOKMARK_MARKER_CENTER_X: f32 = space::S1U;
    pub const BOOKMARK_MARKER_WIDTH: f32 = space::S1U;
    pub const BOOKMARK_MARKER_HEIGHT: f32 = space::S0_5U;
    pub const STREAMING_DOT_CENTER_X: f32 = HIT_WIDTH - space::S1U;
    pub const STREAMING_DOT_SIZE: f32 = space::S0_5U;
    pub const MORE_DOT_SIZE: f32 = space::S0_5U;
    pub const MORE_DOT_GAP: f32 = space::S1U;

    pub const CARD_PADDING: f32 = space::S3U;
    pub const CARD_RADIUS: f32 = radius::LG;
    pub const CARD_BORDER: f32 = border::HAIRLINE;
    pub const CARD_FOCUS_BORDER: f32 = border::FOCUS;
    pub const CARD_HEADER_HEIGHT: f32 = component_size::CONTROL_SM;
    pub const CARD_HEADER_GAP: f32 = space::S1_5U;
    pub const CARD_BODY_GAP: f32 = space::S1U;
    pub const CARD_TITLE_SIZE: f32 = type_scale::BODY;
    pub const CARD_TITLE_LINE_HEIGHT: f32 = type_scale::LH_BODY;
    pub const CARD_BODY_SIZE: f32 = type_scale::UI;
    pub const CARD_BODY_LINE_HEIGHT: f32 = type_scale::LH_UI;
    pub const TWO_LINE_CARD_HEIGHT: f32 = CARD_BORDER * 2.0
        + CARD_PADDING * 2.0
        + CARD_HEADER_HEIGHT
        + CARD_BODY_GAP
        + CARD_BODY_LINE_HEIGHT * 2.0;
    pub const THREE_LINE_CARD_HEIGHT: f32 = CARD_BORDER * 2.0
        + CARD_PADDING * 2.0
        + CARD_HEADER_HEIGHT
        + CARD_BODY_GAP
        + CARD_BODY_LINE_HEIGHT * 3.0;
    pub const BOOKMARK_BUTTON_SIZE: f32 = component_size::CONTROL_SM;
    pub const BOOKMARK_ICON_SIZE: f32 = component_size::ICON_MD;
    pub const BOOKMARK_BUTTON_RADIUS: f32 = radius::SM;
    pub const LEAVE_GRACE: Duration = duration::DUR_EXIT;
    pub const PREVIEW_PRIORITY: usize = 0;
    pub const MAX_TITLE_CHARS: usize = 120;
    pub const MAX_PREVIEW_CHARS: usize = 320;
    pub const JUMP_HIGHLIGHT_MS: u64 = 2400;
    pub const ACTIVE_BASELINE_RATIO: f32 = 1.0 / 3.0;
    pub const FLOAT_OVERLAY_LEFT_OFFSET: f32 = CARD_OFFSET_FROM_RAIL;
}

pub mod modal_layout {
    pub const AVATAR_GRID_WIDTH_PX: f32 = 544.0;
    pub const AVATAR_UPLOAD_WIDTH_PX: f32 = 105.5;
    pub const AVATAR_CAPTION_LINE_PX: f32 = super::type_scale::XS2 * 1.6;
    pub const LIMIT_SWITCH_MAX_WIDTH_PX: f32 = 480.0;
}

pub mod workspace_empty {
    pub const CARD_MAX_WIDTH_PX: f32 = 380.0;
    pub const BRAND_TILE_SIZE_PX: f32 = 56.0;
    pub const BUTTON_ICON_PX: f32 = 13.5;
    pub const SHORTCUTS_MAX_WIDTH_PX: f32 = 270.0;
}

pub mod bot_slash_popup {
    pub const POPUP_WIDTH_PX: f32 = 360.0;
    pub const FALLBACK_BOTTOM_PX: f32 = 64.0;
}

pub mod diff_layout {
    pub const BRANCH_MIN_WIDTH_PX: f32 = super::space::S7U;
    pub const COMPACT_ROW_HEIGHT_PX: f32 = super::space::S6U;
    pub const TOOLBAR_ROW_HEIGHT_PX: f32 = 26.0;
}

pub mod factory_incidents_layout {
    pub const ITEM_SUMMARY_WIDTH_REM: f32 = 18.0;
    pub const FIELD_MULTILINE_MIN_HEIGHT_PX: f32 = 240.0;
    pub const FIELD_SINGLELINE_HEIGHT_PX: f32 = 36.0;
}

pub mod recovery_layout {
    pub const FIELD_MAX_HEIGHT_PX: f32 = super::component_size::CONTROL_LG;
    pub const LIST_MAX_HEIGHT_PX: f32 = 180.0;
}

pub mod target_switcher {
    pub const MENU_WIDTH_PX: f32 = 320.0;
    pub const HEADER_ICON_PX: f32 = 12.5;
    pub const CHEVRON_ICON_PX: f32 = 10.5;
    pub const CHECK_ICON_PX: f32 = 12.0;
}

pub mod radius {
    pub use super::generated_tokens::radius::*;

    pub mod legacy {
        pub const R4: f32 = 4.0;
        pub const R6: f32 = 6.0;
        pub const R8: f32 = 8.0;
        pub const R2: f32 = 2.0;
        pub const R6_5: f32 = 6.5;
        pub const R10: f32 = 10.0;
        pub const R11: f32 = 11.0;
        pub const R14: f32 = 14.0;
    }
}

pub const RADIUS_SCALE: [f32; generated_tokens::radius::RADIUS_SCALE.len()] =
    generated_tokens::radius::RADIUS_SCALE;

pub mod motion {
    pub use super::generated_tokens::duration::*;
    pub use super::generated_tokens::motion::PRESS_SCALE;

    const _: () = assert!(PRESS_SCALE > 0.0 && PRESS_SCALE <= 1.0);

    pub mod legacy {
        pub const RATIO0_24: f32 = 0.24;
        pub const RATIO0_28: f32 = 0.28;
        pub const RATIO0_72: f32 = 0.72;
        pub const RATIO0_76: f32 = 0.76;
    }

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
    pub const MONO_ADVANCE: f32 = 7.5;
    pub use super::generated_tokens::type_scale::*;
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
        pub const T14_5: f32 = 14.5;
        pub const T15: f32 = 15.0;
        pub const T16_5: f32 = 16.5;
        pub const T18: f32 = 18.0;
        pub const T20: f32 = 20.0;
        pub const T22: f32 = 22.0;
        pub const T26: f32 = 26.0;
        pub const STEP_1_5: f32 = 1.5;
    }
}

pub mod code_view {
    pub const ROW_HEIGHT: f32 = 20.0;
    pub const GUTTER_WIDTH: f32 = 44.0;
}

const BADGE_TINT_DARK: u32 = 0x16;

pub const TYPE_SCALE: [(f32, f32); generated_tokens::type_scale::TYPE_SCALE.len()] =
    generated_tokens::type_scale::TYPE_SCALE;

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
    pub lift: u32,
    pub ambs: u32,
    pub s2: u32,
    pub s3: u32,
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
    pub hl: u32,
    pub hl2: u32,
    pub line: u32,
    pub line2: u32,
    pub hov: u32,
    pub sel: u32,
    pub tint: u32,
    pub edge: u32,
    pub mkl: u32,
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
    pub idle: u32,
    pub refusal: u32,
    pub sealed: u32,
    pub human: u32,
    pub merged: u32,
    pub taint: u32,
    pub amb: u32,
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

const fn rgba_hex(rgb: u32, alpha: u8) -> u32 {
    (rgb << 8) | alpha as u32
}

pub const DARK_PALETTE: ThemePalette = ThemePalette {
    mode: ThemeMode::Dark,
    bg: generated_tokens::palette::DARK.bg,
    sunk: generated_tokens::palette::DARK.sunk,
    s1: generated_tokens::palette::DARK.s1,
    lift: generated_tokens::palette::DARK.lift,
    ambs: generated_tokens::palette::DARK.ambs,
    s2: generated_tokens::palette::DARK.s2,
    s3: generated_tokens::palette::DARK.s3,
    surface_sunk: generated_tokens::palette::DARK.sunk,
    surface_card: generated_tokens::palette::DARK.s1,
    surface_elevated: generated_tokens::palette::DARK.s2,
    surface_popover: generated_tokens::palette::DARK.s3,
    fg: generated_tokens::palette::DARK.fg,
    fg2: generated_tokens::palette::DARK.fg2,
    fg3: generated_tokens::palette::DARK.fg3,
    fg4: generated_tokens::palette::DARK.fg4,
    text_primary: generated_tokens::palette::DARK.fg,
    text_secondary: generated_tokens::palette::DARK.fg2,
    text_tertiary: generated_tokens::palette::DARK.fg3,
    text_disabled: generated_tokens::palette::DARK.fg4,
    hl: generated_tokens::palette::DARK.hl,
    hl2: generated_tokens::palette::DARK.hl2,
    line: generated_tokens::palette::DARK.line,
    line2: generated_tokens::palette::DARK.line2,
    hov: generated_tokens::palette::DARK.hov,
    sel: generated_tokens::palette::DARK.sel,
    tint: generated_tokens::palette::DARK.tint,
    edge: generated_tokens::palette::DARK.edge,
    mkl: generated_tokens::palette::DARK.mkl,
    border_subtle: generated_tokens::palette::DARK.line,
    border_strong: generated_tokens::palette::DARK.line2,
    card_border: generated_tokens::palette::DARK.line,
    pill_bg: generated_tokens::palette::DARK.s2,
    pill_border: generated_tokens::palette::DARK.line,
    shadow_lift1: 0x00000047,
    shadow_lift2: 0x00000075,
    shadow_lift3: 0x00000099,
    scrim: generated_tokens::palette::DARK.scrim,
    ember: generated_tokens::palette::DARK.ember,
    ember_ink: generated_tokens::palette::DARK.ember_ink,
    brand_amber: generated_tokens::palette::DARK.brand_amber,
    brand_tile_bg: generated_tokens::palette::DARK.brand_tile_bg,
    action_bg: generated_tokens::palette::DARK.action_bg,
    action_fg: generated_tokens::palette::DARK.action_fg,
    ring: generated_tokens::palette::DARK.ring,
    running: generated_tokens::palette::DARK.running,
    needs: generated_tokens::palette::DARK.needs,
    done: generated_tokens::palette::DARK.done,
    failed: generated_tokens::palette::DARK.failed,
    idle: generated_tokens::palette::DARK.idle,
    refusal: generated_tokens::palette::DARK.refusal,
    sealed: generated_tokens::palette::DARK.sealed,
    human: generated_tokens::palette::DARK.human,
    merged: generated_tokens::palette::DARK.merged,
    taint: generated_tokens::palette::DARK.taint,
    amb: generated_tokens::palette::DARK.amb,
    diff_add: generated_tokens::palette::DARK.diff_add,
    diff_del: generated_tokens::palette::DARK.diff_del,
    diff_add_bg: 0x203028ff,
    diff_del_bg: 0x342424ff,
    diff_hunk_bg: generated_tokens::palette::DARK.hl,
    ime_bg: rgba_hex(generated_tokens::palette::DARK.ring, 0x38),
    text_selection_bg: rgba_hex(generated_tokens::palette::DARK.ring, 0x44),
    on_danger_fg: generated_tokens::palette::DARK.action_fg,
    term_cursor: generated_tokens::palette::DARK.ember,
    ansi_16: generated_tokens::palette::DARK.ansi,
    agents: generated_tokens::palette::DARK.agents,
};

pub const LIGHT_PALETTE: ThemePalette = ThemePalette {
    mode: ThemeMode::Light,
    bg: generated_tokens::palette::LIGHT.bg,
    sunk: generated_tokens::palette::LIGHT.sunk,
    s1: generated_tokens::palette::LIGHT.s1,
    lift: generated_tokens::palette::LIGHT.lift,
    ambs: generated_tokens::palette::LIGHT.ambs,
    s2: generated_tokens::palette::LIGHT.s2,
    s3: generated_tokens::palette::LIGHT.s3,
    surface_sunk: generated_tokens::palette::LIGHT.sunk,
    surface_card: generated_tokens::palette::LIGHT.lift,
    surface_elevated: generated_tokens::palette::LIGHT.s2,
    surface_popover: generated_tokens::palette::LIGHT.s3,
    fg: generated_tokens::palette::LIGHT.fg,
    fg2: generated_tokens::palette::LIGHT.fg2,
    fg3: generated_tokens::palette::LIGHT.fg3,
    fg4: generated_tokens::palette::LIGHT.fg4,
    text_primary: generated_tokens::palette::LIGHT.fg,
    text_secondary: generated_tokens::palette::LIGHT.fg2,
    text_tertiary: generated_tokens::palette::LIGHT.fg3,
    text_disabled: generated_tokens::palette::LIGHT.fg4,
    hl: generated_tokens::palette::LIGHT.hl,
    hl2: generated_tokens::palette::LIGHT.hl2,
    line: generated_tokens::palette::LIGHT.line,
    line2: generated_tokens::palette::LIGHT.line2,
    hov: generated_tokens::palette::LIGHT.hov,
    sel: generated_tokens::palette::LIGHT.sel,
    tint: generated_tokens::palette::LIGHT.tint,
    edge: generated_tokens::palette::LIGHT.edge,
    mkl: generated_tokens::palette::LIGHT.mkl,
    border_subtle: generated_tokens::palette::LIGHT.line,
    border_strong: generated_tokens::palette::LIGHT.line2,
    card_border: generated_tokens::palette::LIGHT.line,
    pill_bg: generated_tokens::palette::LIGHT.s2,
    pill_border: generated_tokens::palette::LIGHT.line,
    shadow_lift1: rgba_hex(generated_tokens::palette::LIGHT.fg, 0x0a),
    shadow_lift2: rgba_hex(generated_tokens::palette::LIGHT.fg, 0x18),
    shadow_lift3: rgba_hex(generated_tokens::palette::LIGHT.fg, 0x3d),
    scrim: generated_tokens::palette::LIGHT.scrim,
    ember: generated_tokens::palette::LIGHT.ember,
    ember_ink: generated_tokens::palette::LIGHT.ember_ink,
    brand_amber: generated_tokens::palette::LIGHT.brand_amber,
    brand_tile_bg: generated_tokens::palette::LIGHT.brand_tile_bg,
    action_bg: generated_tokens::palette::LIGHT.action_bg,
    action_fg: generated_tokens::palette::LIGHT.action_fg,
    ring: generated_tokens::palette::LIGHT.ring,
    running: generated_tokens::palette::LIGHT.running,
    needs: generated_tokens::palette::LIGHT.needs,
    done: generated_tokens::palette::LIGHT.done,
    failed: generated_tokens::palette::LIGHT.failed,
    idle: generated_tokens::palette::LIGHT.idle,
    refusal: generated_tokens::palette::LIGHT.refusal,
    sealed: generated_tokens::palette::LIGHT.sealed,
    human: generated_tokens::palette::LIGHT.human,
    merged: generated_tokens::palette::LIGHT.merged,
    taint: generated_tokens::palette::LIGHT.taint,
    amb: generated_tokens::palette::LIGHT.amb,
    diff_add: generated_tokens::palette::LIGHT.diff_add,
    diff_del: generated_tokens::palette::LIGHT.diff_del,
    diff_add_bg: 0xecf3efff,
    diff_del_bg: 0xf8edecff,
    diff_hunk_bg: generated_tokens::palette::LIGHT.hl,
    ime_bg: rgba_hex(generated_tokens::palette::LIGHT.ring, 0x24),
    text_selection_bg: rgba_hex(generated_tokens::palette::LIGHT.ring, 0x33),
    on_danger_fg: generated_tokens::palette::LIGHT.action_fg,
    term_cursor: generated_tokens::palette::LIGHT.ember,
    ansi_16: generated_tokens::palette::LIGHT.ansi,
    agents: generated_tokens::palette::LIGHT.agents,
};

pub const TERMINAL_MIN_CONTRAST: f32 = 4.5;
const CONTRAST_LIGHT_TARGET: u32 = 0xffffff;
const CONTRAST_DARK_TARGET: u32 = 0x000000;
const CONTRAST_SEARCH_STEPS: u32 = 10;

fn srgb_channel_linear(channel: u32) -> f32 {
    let v = (channel & 0xff) as f32 / 255.0;
    if v <= 0.03928 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

pub fn relative_luminance(hex: u32) -> f32 {
    0.2126 * srgb_channel_linear(hex >> 16)
        + 0.7152 * srgb_channel_linear(hex >> 8)
        + 0.0722 * srgb_channel_linear(hex)
}

pub fn wcag_contrast_ratio(a: u32, b: u32) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

fn mix_hex(from: u32, to: u32, t: f32) -> u32 {
    let channel = |shift: u32| {
        let a = ((from >> shift) & 0xff) as f32;
        let b = ((to >> shift) & 0xff) as f32;
        ((a + (b - a) * t).round().clamp(0.0, 255.0) as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

pub fn ensure_min_contrast(fg: u32, bg: u32, min_ratio: f32) -> u32 {
    let fg = fg & 0x00ff_ffff;
    let bg = bg & 0x00ff_ffff;
    if wcag_contrast_ratio(fg, bg) >= min_ratio {
        return fg;
    }
    let targets = if relative_luminance(fg) >= relative_luminance(bg) {
        [CONTRAST_LIGHT_TARGET, CONTRAST_DARK_TARGET]
    } else {
        [CONTRAST_DARK_TARGET, CONTRAST_LIGHT_TARGET]
    };
    for target in targets {
        for step in 1..=CONTRAST_SEARCH_STEPS {
            let candidate = mix_hex(fg, target, step as f32 / CONTRAST_SEARCH_STEPS as f32);
            if wcag_contrast_ratio(candidate, bg) >= min_ratio {
                return candidate;
            }
        }
    }
    if wcag_contrast_ratio(CONTRAST_LIGHT_TARGET, bg)
        >= wcag_contrast_ratio(CONTRAST_DARK_TARGET, bg)
    {
        CONTRAST_LIGHT_TARGET
    } else {
        CONTRAST_DARK_TARGET
    }
}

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

    pub fn ansi_color(&self, index: u8) -> Option<u32> {
        self.ansi_16.get(usize::from(index)).copied()
    }

    pub fn terminal_run_colors(&self, fg: Option<u8>, bg: Option<u8>) -> (u32, Option<u32>) {
        let bg_hex = bg.and_then(|index| self.ansi_color(index));
        let surface = bg_hex.unwrap_or(self.sunk);
        let fg_hex = fg
            .and_then(|index| self.ansi_color(index))
            .unwrap_or(self.fg2);
        (
            ensure_min_contrast(fg_hex, surface, TERMINAL_MIN_CONTRAST),
            bg_hex,
        )
    }

    pub fn tint_bg(&self, hex: u32) -> Rgba {
        let dark_alpha = (opacity::TINT_BG * 255.0).round().clamp(0.0, 255.0) as u32;
        let alpha = match self.mode {
            ThemeMode::Dark => dark_alpha,
            ThemeMode::Light => 0x1e,
        };
        rgba((hex << 8) | alpha)
    }

    pub fn tint_border(&self, hex: u32) -> Rgba {
        let dark_alpha = (opacity::TINT_BORDER * 255.0).round().clamp(0.0, 255.0) as u32;
        let alpha = match self.mode {
            ThemeMode::Dark => dark_alpha,
            ThemeMode::Light => 0x42,
        };
        rgba((hex << 8) | alpha)
    }

    pub fn danger_bg(&self) -> Rgba {
        let alpha = match self.mode {
            ThemeMode::Dark => 0x24,
            ThemeMode::Light => 0x1c,
        };
        rgba((self.failed << 8) | alpha)
    }

    pub fn danger_border(&self) -> Rgba {
        let alpha = match self.mode {
            ThemeMode::Dark => 0x61,
            ThemeMode::Light => 0x4a,
        };
        rgba((self.failed << 8) | alpha)
    }

    pub fn field_border(&self, focused: bool) -> Rgba {
        if focused {
            rgb(self.ring)
        } else {
            rgba(self.line2)
        }
    }

    pub fn active_border(&self) -> Rgba {
        match self.mode {
            ThemeMode::Dark => rgba(0xf4f4f54d),
            ThemeMode::Light => rgba(0x15151740),
        }
    }

    pub fn needs_rim_border(&self) -> Rgba {
        let alpha = match self.mode {
            ThemeMode::Dark => 0x59,
            ThemeMode::Light => 0x4d,
        };
        rgba((self.needs << 8) | alpha)
    }

    pub fn authority_border(&self) -> Rgba {
        match self.mode {
            ThemeMode::Dark => rgba(0xf4f4f533),
            ThemeMode::Light => rgba(0x1515172e),
        }
    }

    pub fn bot_prose_bg(&self) -> Rgba {
        match self.mode {
            ThemeMode::Dark => rgba(0xf4f4f50a),
            ThemeMode::Light => rgba(0x15151708),
        }
    }

    pub fn bot_prose_border(&self) -> Rgba {
        match self.mode {
            ThemeMode::Dark => rgba(0xf4f4f52e),
            ThemeMode::Light => rgba(0x15151726),
        }
    }

    pub fn badge_colors(&self, tone: StatusTone) -> (Hsla, Rgba, Rgba) {
        let hex = self.tone_hex(tone);
        let text_hex = match (self.mode, tone) {
            (ThemeMode::Dark, StatusTone::Idle | StatusTone::Done | StatusTone::Merged) => self.fg2,
            (ThemeMode::Light, StatusTone::Needs | StatusTone::Human | StatusTone::Idle) => {
                self.fg2
            }
            _ => hex,
        };
        (
            rgb(text_hex).into(),
            match self.mode {
                ThemeMode::Dark => rgba((hex << 8) | BADGE_TINT_DARK),
                ThemeMode::Light => self.tint_bg(hex),
            },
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
            ThemeMode::Dark => BADGE_TINT_DARK,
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
        rgba(self.text_selection_bg)
    }

    pub fn inline_code_bg(&self) -> Rgba {
        transparent()
    }

    pub fn agent_color(&self, index: usize) -> Rgba {
        rgb(self.agents[index % self.agents.len()])
    }

    pub fn selected_ink(&self) -> Rgba {
        rgb(self.brand_amber)
    }

    pub fn selected_surface(&self) -> Rgba {
        rgb(self.brand_tile_bg)
    }

    fn shell(&self) -> &'static ShellColors {
        match self.mode {
            ThemeMode::Dark => &SHELL_COLORS.0,
            ThemeMode::Light => &SHELL_COLORS.1,
        }
    }

    pub fn switch_track(&self, enabled: bool) -> Rgba {
        rgb(if enabled {
            self.action_bg
        } else {
            self.shell().switch_off
        })
    }

    pub fn sidebar_bg(&self) -> Rgba {
        rgb(self.shell().sidebar)
    }

    pub fn sidebar_bg_hex(&self) -> u32 {
        self.shell().sidebar
    }

    pub fn workspace_header_bg(&self, settings: bool) -> Rgba {
        rgb(if settings {
            self.bg
        } else {
            self.shell().canvas
        })
    }

    pub fn sidebar_active_bg(&self) -> Rgba {
        match self.mode {
            ThemeMode::Dark => rgb(self.s2),
            ThemeMode::Light => rgb(self.bg),
        }
    }

    pub fn sidebar_hover_bg(&self) -> Rgba {
        match self.mode {
            ThemeMode::Dark => rgb(self.s1),
            ThemeMode::Light => rgb(self.s2),
        }
    }

    pub fn nara_lift(&self) -> u32 {
        self.lift
    }

    pub fn nara_mine(&self) -> u32 {
        self.shell().mint
    }

    pub fn on_accent(&self) -> u32 {
        generated_tokens::palette::LIGHT.bg
    }

    pub fn nara_switch_track(&self, enabled: bool) -> Rgba {
        if enabled {
            rgb(self.nara_mine())
        } else {
            match self.mode {
                ThemeMode::Dark => rgb(self.s3),
                ThemeMode::Light => rgba(self.line2),
            }
        }
    }

    pub fn settings_outline(&self, color: Hsla) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color,
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(border::HAIRLINE),
        }]
    }

    pub fn lift_1(&self) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: rgba(self.shadow_lift1).into(),
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(2.0),
            spread_radius: px(0.0),
        }]
    }

    pub fn lift_2(&self) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: rgba(self.shadow_lift2).into(),
            offset: point(px(0.0), px(6.0)),
            blur_radius: px(18.0),
            spread_radius: px(-6.0),
        }]
    }

    pub fn lift_3(&self) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: rgba(self.shadow_lift3).into(),
            offset: point(px(0.0), px(22.0)),
            blur_radius: px(54.0),
            spread_radius: px(-16.0),
        }]
    }
}

pub fn transparent() -> Rgba {
    rgba(0x00000000)
}

pub fn with_alpha(hex: u32, alpha: u8) -> Rgba {
    rgba(rgba_hex(hex, alpha))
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
        .bg(rgb(palette.nara_lift()))
        .rounded(px(radius::LG))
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

pub fn popover_surface_flat(palette: &ThemePalette) -> Div {
    div()
        .relative()
        .bg(rgb(palette.surface_popover))
        .border_1()
        .border_color(rgba(palette.border_strong))
        .rounded(px(radius::LG))
}

pub fn neutral_chip(palette: &ThemePalette, label: impl Into<SharedString>) -> Div {
    let (fg, bg, border) = palette.chip_colors();
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(space::legacy::PX5))
        .px(px(space::S2_5U))
        .py(px(space::S1U))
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
        .px(px(space::S1_5U))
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

fn status_pill_frame() -> Div {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(space::legacy::PX5))
        .pl(px(space::legacy::PX7))
        .pr(px(space::legacy::PX9))
        .py(px(space::legacy::PX3))
        .rounded(px(radius::PILL))
}

pub fn status_pill_element(
    palette: &ThemePalette,
    leading: impl IntoElement,
    label: impl Into<SharedString>,
    tone: StatusTone,
) -> Div {
    let (fg, bg, border) = palette.badge_colors(tone);
    status_pill_frame()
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
    status_pill_frame()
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

    fn contrast_ratio(a: Rgba, b: Rgba) -> f32 {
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
        let la = rel_luminance(a);
        let lb = rel_luminance(b);
        let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn status_badges_and_chips_are_legible_on_every_surface() {
        for p in [DARK_PALETTE, LIGHT_PALETTE] {
            for tone in [
                StatusTone::Running,
                StatusTone::Needs,
                StatusTone::Done,
                StatusTone::Failed,
                StatusTone::Idle,
                StatusTone::Refusal,
                StatusTone::Sealed,
                StatusTone::Human,
                StatusTone::Merged,
            ] {
                for (fg, tint, _) in [p.badge_colors(tone), p.chip_tone_colors(tone)] {
                    for surface in [p.bg, p.sunk, p.s1, p.s2, p.s3] {
                        let ratio = contrast_ratio(fg.into(), rgb(surface).blend(tint));
                        assert!(
                            ratio >= 4.5,
                            "{:?} {tone:?} over {surface:06x}: {ratio:.2}",
                            p.mode
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn search_focus_uses_ring_without_recoloring_idle_borders_or_badges() {
        for p in [DARK_PALETTE, LIGHT_PALETTE] {
            assert_eq!(p.field_border(true), rgb(p.ring));
            assert_eq!(p.field_border(false), rgba(p.line2));
            assert_eq!(p.field_border(true), rgb(p.fg3));
            assert_eq!(p.tone_hex(StatusTone::Merged), p.merged);
            let (text, surface, _) = p.chip_colors();
            assert!(contrast_ratio(text, surface) >= 4.5);
            for background in [p.s1, p.s2] {
                assert!(contrast_ratio(p.field_border(true), rgb(background)) >= 3.0);
            }
        }
    }

    #[test]
    fn update_guide_text_and_icons_are_legible_in_both_modes() {
        for p in [DARK_PALETTE, LIGHT_PALETTE] {
            assert!(contrast_ratio(rgb(p.ring), rgb(p.surface_popover)) >= 4.5);
            for bg in [p.brand_tile_bg, p.surface_elevated, p.surface_popover] {
                assert!(contrast_ratio(rgb(p.ring), rgb(bg)) >= 3.0);
            }
            assert_ne!(p.surface_elevated, p.surface_popover);
        }
    }

    #[test]
    fn workspace_content_navigation_uses_shared_surface_and_readable_ink() {
        for palette in [DARK_PALETTE, LIGHT_PALETTE] {
            assert_eq!(palette.workspace_header_bg(true), rgb(palette.bg));
            assert_ne!(palette.sidebar_bg(), rgb(palette.sunk));
            for surface in [
                palette.sidebar_bg(),
                palette.workspace_header_bg(false),
                palette.workspace_header_bg(true),
            ] {
                assert!(contrast_ratio(rgb(palette.text_primary), surface) >= 4.5);
                assert!(contrast_ratio(rgb(palette.text_secondary), surface) >= 4.5);
                assert!(contrast_ratio(rgb(palette.ring), surface) >= 3.0);
            }
        }
        assert_eq!(
            LIGHT_PALETTE.workspace_header_bg(false),
            rgb(LIGHT_PALETTE.bg)
        );
        assert_eq!(
            DARK_PALETTE.workspace_header_bg(false),
            rgb(DARK_PALETTE.bg)
        );
    }

    #[test]
    fn subscription_rail_selection_and_headings_keep_contrast_in_both_modes() {
        for palette in [DARK_PALETTE, LIGHT_PALETTE] {
            for background in [palette.selected_surface(), rgb(palette.bg)] {
                assert!(contrast_ratio(palette.selected_ink(), background) >= 4.5);
            }
        }
    }

    #[test]
    fn amber_banner_tokens_keep_readable_contrast() {
        for p in [DARK_PALETTE, LIGHT_PALETTE] {
            assert!(contrast_ratio(rgb(p.amb), rgb(p.ambs)) >= 4.5);
        }
    }

    #[test]
    fn brand_mark_actions_and_focus_are_legible_in_both_modes() {
        for p in [DARK_PALETTE, LIGHT_PALETTE] {
            assert!(contrast_ratio(rgb(p.brand_amber), rgb(p.brand_tile_bg)) >= 4.5);
            assert!(contrast_ratio(rgb(p.action_fg), rgb(p.action_bg)) >= 4.5);
            for bg in [p.bg, p.sunk, p.s1, p.s2, p.s3] {
                assert!(contrast_ratio(rgb(p.ring), rgb(bg)) >= 3.0);
                assert!(contrast_ratio(rgb(p.fg3), rgb(bg)) >= 4.5);
            }
        }
    }

    #[test]
    fn inline_code_bg_is_transparent_and_not_ember_in_dark_and_light_themes() {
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
