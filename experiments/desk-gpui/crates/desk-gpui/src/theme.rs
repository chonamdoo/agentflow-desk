#![allow(dead_code)]

use gpui::{
    BoxShadow, Div, FontWeight, Hsla, IntoElement, ParentElement, Rgba, SharedString, Styled, div,
    point, px, rgb, rgba,
};

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ShellMetrics {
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
pub(crate) struct SidebarMetrics {
    pub logo: f32,
    pub min_width: f32,
    pub max_width: f32,
    pub viewport_share: f32,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SettingsMetrics {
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

pub(crate) static SHELL_METRICS: std::sync::LazyLock<ShellMetrics> =
    std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!("../../../../../design/tokens/web-shell.json"))
            .expect("invalid shared shell dimensions")
    });

struct ShellColors {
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
                switch_off: color("switchOff"),
                sidebar: color("sidebar"),
                canvas: color("canvas"),
            }
        };
        (read("dark"), read("light"))
    });

pub(crate) const SIDEBAR_WIDTH_PX: f32 = 260.0;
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
mod generated_spacing;
#[path = "generated_tokens.rs"]
mod generated_tokens;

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

pub mod component_size {
    pub use super::generated_tokens::component_size::*;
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
    pub const FIELD_INSET: f32 = space::S4U;
    pub const CHIP_LIMIT: f32 = 0.47;
    pub const REMOVE_WIDTH: f32 = component_size::COMPOSER_COMPACT_BUTTON;

    pub struct Colors {
        pub foreground: u32,
        pub secondary: u32,
        pub panel: u32,
        pub chip: u32,
        pub line: u32,
    }

    pub fn colors(mode: ThemeMode) -> Colors {
        match mode {
            ThemeMode::Light => Colors {
                foreground: 0x17243e,
                secondary: 0x586880,
                panel: 0xffffff,
                line: 0xccd6e6,
                chip: 0xedf1f7,
            },
            ThemeMode::Dark => Colors {
                foreground: 0xf2f5fb,
                secondary: 0xadbad1,
                panel: 0x242b37,
                line: 0x455167,
                chip: 0x343b4a,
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
    pub const ACTION_GAP: f32 = space::S1_5U;
    pub const INSET: f32 = space::S3_5U;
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
    pub const COMPOSER_BOTTOM_PAD_PX: f32 = super::space::S6U;
}

pub mod sidebar_scroll {
    pub const LIST_MIN_HEIGHT_PX: f32 = super::space::S8U * 2.0;
    pub const SCROLLBAR_WIDTH_PX: f32 = super::space::S1U;
    pub const SCROLLBAR_INSET_PX: f32 = super::space::S0_5U;
    pub const SCROLLBAR_THUMB_MIN_PX: f32 = super::space::S6U;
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
    use super::{dim, settings_layout, space, thread_layout};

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
                width: settings_layout::CARD_MAX_WIDTH_PX,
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
    pub const SWITCH_KNOB: f32 = super::component_size::ICON_MD;
    pub const SWITCH_INSET: f32 = super::space::legacy::PX3;
    pub const SWITCH_HEIGHT: f32 = SWITCH_KNOB + super::space::both_sides(SWITCH_INSET);
    pub const SWITCH_WIDTH: f32 = SWITCH_HEIGHT + SWITCH_KNOB;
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

pub mod work_panel_layout {
    pub const SIDE_PANEL_MIN_WINDOW: f32 = 1180.0;
    pub const FOLDED_LIST_SHARE: f32 = 0.4;
    pub const AROUND_REQUESTS_HEIGHT: f32 = 570.0;
    pub const REQUESTS_MIN_HEIGHT: f32 = 160.0;
    pub const DRAFT_MIN_WIDTH: f32 = 240.0;
    pub const DRAFT_PICTURE_HEIGHT: f32 = 120.0;
    pub const SEND_LABEL_WIDTH: f32 = 72.0;
    pub const ARCHIVE_CARD_WIDTH: f32 = 520.0;
    pub const ARCHIVE_LIST_HEIGHT: f32 = 320.0;
}

pub mod thread_layout {
    pub const READING_MAX_WIDTH_PX: f32 = super::component_size::COMPOSER_MAX_WIDTH;
    pub const OTHER_BODY_LINE_HEIGHT_PX: f32 = 19.0;
    pub const SLASH_POPUP_WIDTH_PX: f32 = 380.0;
    pub const SLASH_FALLBACK_ANCHOR_X_PX: f32 = 280.0;
    pub const SLASH_FALLBACK_ANCHOR_Y_PX: f32 = 420.0;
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
    pub const MENU_TOP_OFFSET_PX: f32 = 46.0;
    pub const MENU_LEFT_OFFSET_PX: f32 = 14.0;
    pub const PILL_MAX_WIDTH_PX: f32 = 188.0;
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
    border_subtle: generated_tokens::palette::DARK.line,
    border_strong: generated_tokens::palette::DARK.line2,
    card_border: generated_tokens::palette::DARK.line,
    pill_bg: generated_tokens::palette::DARK.s2,
    pill_border: generated_tokens::palette::DARK.line,
    shadow_lift1: 0x00000047,
    shadow_lift2: 0x00000075,
    shadow_lift3: 0x00000099,
    scrim: rgba_hex(generated_tokens::palette::DARK.sunk, 0x99),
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
    diff_add: generated_tokens::palette::DARK.diff_add,
    diff_del: generated_tokens::palette::DARK.diff_del,
    diff_add_bg: 0x1e352dff,
    diff_del_bg: 0x422b33ff,
    diff_hunk_bg: generated_tokens::palette::DARK.hl,
    ime_bg: rgba_hex(generated_tokens::palette::DARK.ring, 0x38),
    text_selection_bg: rgba_hex(generated_tokens::palette::DARK.ring, 0x44),
    on_danger_fg: 0x12151a,
    term_cursor: generated_tokens::palette::DARK.ember,
    ansi_16: generated_tokens::palette::DARK.ansi,
    agents: generated_tokens::palette::DARK.agents,
};

pub const LIGHT_PALETTE: ThemePalette = ThemePalette {
    mode: ThemeMode::Light,
    bg: generated_tokens::palette::LIGHT.bg,
    sunk: generated_tokens::palette::LIGHT.sunk,
    s1: generated_tokens::palette::LIGHT.s1,
    s2: generated_tokens::palette::LIGHT.s2,
    s3: generated_tokens::palette::LIGHT.s3,
    surface_sunk: generated_tokens::palette::LIGHT.sunk,
    surface_card: generated_tokens::palette::LIGHT.s1,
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
    border_subtle: generated_tokens::palette::LIGHT.line,
    border_strong: generated_tokens::palette::LIGHT.line2,
    card_border: generated_tokens::palette::LIGHT.line,
    pill_bg: generated_tokens::palette::LIGHT.s2,
    pill_border: generated_tokens::palette::LIGHT.line,
    shadow_lift1: rgba_hex(generated_tokens::palette::LIGHT.fg, 0x0a),
    shadow_lift2: rgba_hex(generated_tokens::palette::LIGHT.fg, 0x18),
    shadow_lift3: rgba_hex(generated_tokens::palette::LIGHT.fg, 0x3d),
    scrim: rgba_hex(generated_tokens::palette::DARK.sunk, 0x50),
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
    diff_add: generated_tokens::palette::LIGHT.diff_add,
    diff_del: generated_tokens::palette::LIGHT.diff_del,
    diff_add_bg: 0xebf8f2ff,
    diff_del_bg: 0xffefeaff,
    diff_hunk_bg: generated_tokens::palette::LIGHT.hl,
    ime_bg: rgba_hex(generated_tokens::palette::LIGHT.ring, 0x24),
    text_selection_bg: rgba_hex(generated_tokens::palette::LIGHT.ring, 0x33),
    on_danger_fg: 0xffffff,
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
            ThemeMode::Dark => rgba(0xf1f2f54d),
            ThemeMode::Light => rgba(0x12151b40),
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
            ThemeMode::Dark => rgba(0xf1f2f533),
            ThemeMode::Light => rgba(0x12151b2e),
        }
    }

    pub fn bot_prose_bg(&self) -> Rgba {
        match self.mode {
            ThemeMode::Dark => rgba(0xf1f2f50a),
            ThemeMode::Light => rgba(0x12151b08),
        }
    }

    pub fn bot_prose_border(&self) -> Rgba {
        match self.mode {
            ThemeMode::Dark => rgba(0xf1f2f52e),
            ThemeMode::Light => rgba(0x12151b26),
        }
    }

    pub fn badge_colors(&self, tone: StatusTone) -> (Hsla, Rgba, Rgba) {
        let hex = self.tone_hex(tone);
        let text_hex = match (self.mode, tone) {
            (ThemeMode::Dark, StatusTone::Idle) => self.fg2,
            (ThemeMode::Light, StatusTone::Needs | StatusTone::Idle) => self.fg2,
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
            ThemeMode::Light => rgb(self.s1),
        }
    }

    pub fn sidebar_hover_bg(&self) -> Rgba {
        match self.mode {
            ThemeMode::Dark => rgb(self.s1),
            ThemeMode::Light => rgb(self.s2),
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
        .bg(rgb(palette.s1))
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
    fn dark_and_light_tokens_match_v2_verification_report() {
        let dark = ThemePalette::for_mode(ThemeMode::Dark);
        assert_eq!(dark.bg, generated_tokens::palette::DARK.bg);
        assert_eq!(dark.sunk, generated_tokens::palette::DARK.sunk);
        assert_eq!(dark.s1, generated_tokens::palette::DARK.s1);
        assert_eq!(dark.s2, generated_tokens::palette::DARK.s2);
        assert_eq!(dark.s3, generated_tokens::palette::DARK.s3);
        assert_eq!(dark.fg, generated_tokens::palette::DARK.fg);
        assert_eq!(dark.action_bg, generated_tokens::palette::DARK.action_bg);
        assert_eq!(dark.action_fg, generated_tokens::palette::DARK.action_fg);
        assert_eq!(dark.ember, generated_tokens::palette::DARK.ember);
        assert_eq!(dark.needs, generated_tokens::palette::DARK.needs);
        assert_eq!(dark.running, generated_tokens::palette::DARK.running);
        assert_eq!(dark.done, generated_tokens::palette::DARK.done);
        assert_eq!(dark.failed, generated_tokens::palette::DARK.failed);
        assert_eq!(dark.idle, generated_tokens::palette::DARK.idle);

        let light = ThemePalette::for_mode(ThemeMode::Light);
        assert_eq!(light.bg, generated_tokens::palette::LIGHT.bg);
        assert_eq!(light.fg, generated_tokens::palette::LIGHT.fg);
        assert_eq!(light.action_bg, generated_tokens::palette::LIGHT.action_bg);
        assert_eq!(light.action_fg, generated_tokens::palette::LIGHT.action_fg);
        assert_eq!(light.ember, generated_tokens::palette::LIGHT.ember);
        assert_eq!(light.needs, generated_tokens::palette::LIGHT.needs);
        assert_eq!(light.line, generated_tokens::palette::LIGHT.line);
        assert_eq!(light.line2, generated_tokens::palette::LIGHT.line2);
        for palette in [dark, light] {
            for line in [palette.line, palette.line2] {
                assert_eq!(rgba(line).a, 1.0);
            }
        }
        assert_eq!(light.diff_add, generated_tokens::palette::LIGHT.diff_add);
        assert_eq!(light.agents[1], generated_tokens::palette::LIGHT.agents[1]);
        assert_eq!(light.agents[6], generated_tokens::palette::LIGHT.agents[6]);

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
            assert_eq!(palette.surface_card, palette.s1);
            assert_eq!(palette.surface_elevated, palette.s2);
            assert_eq!(palette.surface_popover, palette.s3);
            assert_eq!(palette.border_subtle, palette.line);
            assert_eq!(palette.border_strong, palette.line2);
            assert_eq!(palette.text_primary, palette.fg);
            assert_eq!(palette.text_secondary, palette.fg2);
            assert_eq!(palette.text_tertiary, palette.fg3);
            assert_eq!(palette.text_disabled, palette.fg4);
            let tokens = match mode {
                ThemeMode::Dark => generated_tokens::palette::DARK,
                ThemeMode::Light => generated_tokens::palette::LIGHT,
            };
            assert_eq!(palette.brand_amber, tokens.brand_amber);
            assert_eq!(palette.brand_tile_bg, tokens.brand_tile_bg);
            assert_eq!(palette.hl, tokens.hl);
            assert_eq!(palette.hl2, tokens.hl2);
            assert_eq!(palette.diff_hunk_bg, tokens.hl);
            assert_eq!(palette.ring, tokens.ring);
            assert_eq!(palette.ime_bg >> 8, tokens.ring);
            assert_eq!(palette.text_selection_bg >> 8, tokens.ring);
            assert_eq!(palette.selection_bg(), rgba(palette.text_selection_bg));
            assert_eq!(palette.agents, tokens.agents);
            assert_eq!(palette.lift_1().len(), 1);
            assert_eq!(palette.lift_2().len(), 1);
            assert_eq!(palette.lift_3().len(), 1);
        }

        assert_eq!(DARK_PALETTE.brand_amber, generated_tokens::BRAND_AMBER_HEX);
        assert_ne!(DARK_PALETTE.brand_amber, LIGHT_PALETTE.brand_amber);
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
        assert_eq!(border::FOCUS, 1.5);
        assert_eq!(border::legacy::W1_5, border::FOCUS);
        assert_eq!(RADIUS_SCALE, [5.0, 7.0, 9.0, 12.0, 16.0, 22.0, 999.0]);
        assert_eq!(
            TYPE_SCALE,
            [
                (10.0, 13.0),
                (11.0, 15.0),
                (12.5, 18.0),
                (14.0, 22.0),
                (15.5, 22.0),
                (type_scale::MESSAGE, type_scale::LH_MESSAGE),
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
            type_scale::legacy::T14_5,
            type_scale::legacy::T15,
            type_scale::legacy::T16_5,
            type_scale::legacy::T18,
            type_scale::legacy::T20,
            type_scale::legacy::T22,
            type_scale::legacy::T26,
        ];
        assert_eq!(
            type_legacy,
            [
                9.5, 10.5, 11.5, 12.0, 13.0, 13.5, 14.5, 15.0, 16.5, 18.0, 20.0, 22.0, 26.0
            ]
        );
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
        assert_eq!(DARK_PALETTE.ember, generated_tokens::palette::DARK.ember);
        assert_eq!(LIGHT_PALETTE.ember, generated_tokens::palette::LIGHT.ember);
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
    fn chip_and_pill_spacing_tracks_the_theme_in_both_modes() {
        for p in [DARK_PALETTE, LIGHT_PALETTE] {
            let mut chip = neutral_chip(&p, "기본");
            let chip = chip.style();
            assert_eq!(chip.padding.left, Some(px(space::S2_5U).into()));
            assert_eq!(chip.padding.right, chip.padding.left);
            assert_eq!(chip.padding.top, Some(px(space::S1U).into()));
            assert_eq!(chip.padding.bottom, chip.padding.top);
            let mut key = kbd_chip(&p, "Esc");
            assert_eq!(key.style().padding.left, Some(px(space::S1_5U).into()));
            let mut solid = status_pill(&p, "●", "실행 중", StatusTone::Running);
            let mut dashed = dashed_unfilled_pill(&p, "○", "실행 미확인");
            let solid = solid.style();
            let dashed = dashed.style();
            assert_eq!(solid.padding, dashed.padding);
            assert_eq!(solid.gap, dashed.gap);
            assert_eq!(solid.padding.top, solid.padding.bottom);
        }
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
    fn composer_and_search_focus_use_ring_without_recoloring_idle_borders_or_badges() {
        for p in [DARK_PALETTE, LIGHT_PALETTE] {
            assert_eq!(p.field_border(true), rgb(p.ring));
            assert_eq!(p.field_border(false), rgba(p.line2));
            assert_ne!(p.field_border(true), rgb(p.merged));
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
    fn workspace_content_settings_separate_navigation_target_and_row_metrics() {
        let metrics = &SHELL_METRICS.settings;
        assert!(metrics.navigation_hit() >= component_size::CONTROL_LG);
        assert_eq!(
            metrics.navigation_fill() + border::HAIRLINE,
            metrics.navigation_height
        );
        assert!(metrics.navigation_height < metrics.navigation_hit());
        assert_eq!(
            metrics.navigation_fill() + space::both_sides(metrics.navigation_edge()),
            metrics.navigation_height
        );
        let room = metrics.navigation_fill() - component_size::ICON_LG;
        assert!(room >= space::both_sides(space::S1U + border::HAIRLINE));
        assert_eq!(
            metrics.section_height(),
            type_scale::BODY * metrics.text_leading
        );
        assert!(metrics.label_height() > metrics.hint_height());
        let line = metrics.label_height() + metrics.hint_gap + metrics.hint_height();
        assert!(line >= component_size::CONTROL_LG);
        assert!(metrics.selected_weight > metrics.navigation_weight);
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
            rgb(LIGHT_PALETTE.surface_card)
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
