use gpui::{Div, FontWeight, Hsla, ParentElement, Rgba, SharedString, Styled, div, rgb, rgba};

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
    pub fg: u32,
    pub fg2: u32,
    pub fg3: u32,
    pub fg4: u32,
    pub hl: u32,
    pub line: u32,
    pub line2: u32,
    pub scrim: u32,
    pub ember: u32,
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
    pub diff_add: u32,
    pub diff_del: u32,
    pub diff_add_bg: u32,
    pub diff_del_bg: u32,
    pub diff_hunk_bg: u32,
    pub ime_bg: u32,
    pub term_cursor: u32,
    pub agents: [u32; 7],
}

pub const DARK_PALETTE: ThemePalette = ThemePalette {
    mode: ThemeMode::Dark,
    bg: 0x07090f,
    sunk: 0x040509,
    s1: 0x0e1117,
    s2: 0x151920,
    s3: 0x1e2129,
    fg: 0xf1f2f5,
    fg2: 0xbabec5,
    fg3: 0x8d919a,
    fg4: 0x656971,
    hl: 0xffffff12,
    line: 0xffffff0f,
    line2: 0xffffff1c,
    scrim: 0x000000aa,
    ember: 0xffaa3d,
    action_bg: 0xf1f2f5,
    action_fg: 0x07090f,
    ring: 0xd8deec,
    running: 0x3cb2f9,
    needs: 0xfbad36,
    done: 0x43cc87,
    failed: 0xfd595f,
    idle: 0x70747d,
    refusal: 0x89a3bf,
    sealed: 0x8e96ff,
    human: 0x00c0de,
    merged: 0xbd96f6,
    diff_add: 0x55cb7d,
    diff_del: 0xfe6765,
    diff_add_bg: 0x55cb7d1f,
    diff_del_bg: 0xfe67651f,
    diff_hunk_bg: 0x3cb2f91a,
    ime_bg: 0x3cb2f92e,
    term_cursor: 0x3cb2f9,
    agents: [
        0x9ab7f5, 0x68c7dd, 0xdaa1d4, 0xc0aaec, 0xee9f9e, 0x91c892, 0xd3b36e,
    ],
};

pub const LIGHT_PALETTE: ThemePalette = ThemePalette {
    mode: ThemeMode::Light,
    bg: 0xfafbfc,
    sunk: 0xf0f1f4,
    s1: 0xffffff,
    s2: 0xf6f7f9,
    s3: 0xffffff,
    fg: 0x12151b,
    fg2: 0x3d4149,
    fg3: 0x636870,
    fg4: 0x848890,
    hl: 0xffffffe6,
    line: 0x16162117,
    line2: 0x12181e2b,
    scrim: 0x12151b66,
    ember: 0xda7000,
    action_bg: 0x12151b,
    action_fg: 0xfafbfc,
    ring: 0x262e3d,
    running: 0x006dbd,
    needs: 0xb26200,
    done: 0x007f43,
    failed: 0xd01d21,
    idle: 0x70757d,
    refusal: 0x4d667f,
    sealed: 0x4d47cd,
    human: 0x00779a,
    merged: 0x7444b4,
    diff_add: 0x007736,
    diff_del: 0xc22630,
    diff_add_bg: 0x00773618,
    diff_del_bg: 0xc2263016,
    diff_hunk_bg: 0x006dbd14,
    ime_bg: 0x006dbd24,
    term_cursor: 0x006dbd,
    agents: [
        0x4f6eb7, 0x00829d, 0x985593, 0x7d5fad, 0xac5154, 0x3e8343, 0x916a00,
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
            ThemeMode::Dark => 0x26,
            ThemeMode::Light => 0x1e,
        };
        rgba((hex << 8) | alpha)
    }

    pub fn tint_border(&self, hex: u32) -> Rgba {
        let alpha = match self.mode {
            ThemeMode::Dark => 0x4d,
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

    pub fn active_border(&self) -> Rgba {
        match self.mode {
            ThemeMode::Dark => rgba(0xf1f2f54d),
            ThemeMode::Light => rgba(0x12151b40),
        }
    }

    pub fn badge_colors(&self, tone: StatusTone) -> (Hsla, Rgba, Rgba) {
        let hex = self.tone_hex(tone);
        let text_hex = match (self.mode, tone) {
            (ThemeMode::Dark, StatusTone::Idle) => self.fg2,
            (ThemeMode::Light, StatusTone::Needs | StatusTone::Idle | StatusTone::Done) => self.fg2,
            _ => hex,
        };
        (rgb(text_hex).into(), self.tint_bg(hex), self.tint_border(hex))
    }
}

pub fn status_pill(
    palette: &ThemePalette,
    glyph: &'static str,
    label: impl Into<SharedString>,
    tone: StatusTone,
) -> Div {
    let (fg, bg, border) = palette.badge_colors(tone);
    div()
        .flex()
        .items_center()
        .gap_1()
        .px_2()
        .py_0p5()
        .rounded_full()
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_color(fg)
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .child(glyph)
        .child(label.into())
}

pub fn status_badge(palette: &ThemePalette, spec: StatusBadgeSpec) -> Div {
    status_pill(palette, spec.glyph, spec.label, spec.tone)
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
        rgb(palette.ring)
    } else {
        rgba(palette.line)
    }
}

pub fn badge_for_card_state(card_state: &str) -> StatusBadgeSpec {
    match card_state.trim().to_ascii_uppercase().as_str() {
        "QUEUED" => StatusBadgeSpec {
            glyph: "❐",
            label: "대기열",
            tone: StatusTone::Idle,
        },
        "WORKING" | "RUNNING" => StatusBadgeSpec {
            glyph: "◐",
            label: "작동 중",
            tone: StatusTone::Running,
        },
        "NEEDS_YOU" => StatusBadgeSpec {
            glyph: "◉",
            label: "당신 차례",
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
            label: "병합 준비",
            tone: StatusTone::Done,
        },
        "PR_OPEN" => StatusBadgeSpec {
            glyph: "⎇",
            label: "PR 열림",
            tone: StatusTone::Human,
        },
        "MERGED" => StatusBadgeSpec {
            glyph: "↳",
            label: "병합됨",
            tone: StatusTone::Merged,
        },
        "ABORTING" => StatusBadgeSpec {
            glyph: "◌",
            label: "취소 접수·정리 중",
            tone: StatusTone::Refusal,
        },
        "CANCELLED" | "ABORTED" => StatusBadgeSpec {
            glyph: "✕",
            label: "취소됨",
            tone: StatusTone::Idle,
        },
        _ => StatusBadgeSpec {
            glyph: "•",
            label: "유휴",
            tone: StatusTone::Idle,
        },
    }
}

pub fn badge_for_session_status(status: &str) -> StatusBadgeSpec {
    match status.trim().to_ascii_lowercase().as_str() {
        "active" | "working" | "running" | "busy" => StatusBadgeSpec {
            glyph: "◐",
            label: "작동 중",
            tone: StatusTone::Running,
        },
        "waiting" | "needs_you" | "approval" => StatusBadgeSpec {
            glyph: "◉",
            label: "당신 차례",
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
            label: "일시정지",
            tone: StatusTone::Idle,
        },
        "stopped" | "closed" | "aborted" | "cancelled" => StatusBadgeSpec {
            glyph: "✕",
            label: "중단됨",
            tone: StatusTone::Refusal,
        },
        _ => StatusBadgeSpec {
            glyph: "•",
            label: "대기",
            tone: StatusTone::Idle,
        },
    }
}

pub fn badge_for_inbox_kind(kind: &str, af_managed: bool) -> StatusBadgeSpec {
    if af_managed {
        return StatusBadgeSpec {
            glyph: "❖",
            label: "af 원장",
            tone: StatusTone::Sealed,
        };
    }
    match kind.trim().to_ascii_lowercase().as_str() {
        "approval" => StatusBadgeSpec {
            glyph: "◉",
            label: "당신 차례",
            tone: StatusTone::Needs,
        },
        "question" => StatusBadgeSpec {
            glyph: "?",
            label: "질문",
            tone: StatusTone::Needs,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_and_light_tokens_match_v2_verification_report() {
        let dark = ThemePalette::for_mode(ThemeMode::Dark);
        assert_eq!(dark.bg, 0x07090f);
        assert_eq!(dark.fg, 0xf1f2f5);
        assert_eq!(dark.action_bg, 0xf1f2f5);
        assert_eq!(dark.action_fg, 0x07090f);
        assert_eq!(dark.ember, 0xffaa3d);
        assert_eq!(dark.needs, 0xfbad36);
        assert_eq!(dark.running, 0x3cb2f9);
        assert_eq!(dark.done, 0x43cc87);
        assert_eq!(dark.failed, 0xfd595f);

        let light = ThemePalette::for_mode(ThemeMode::Light);
        assert_eq!(light.bg, 0xfafbfc);
        assert_eq!(light.fg, 0x12151b);
        assert_eq!(light.action_bg, 0x12151b);
        assert_eq!(light.action_fg, 0xfafbfc);
        assert_eq!(light.ember, 0xda7000);
        assert_eq!(light.needs, 0xb26200);
        assert_eq!(light.diff_add, 0x007736);
        assert_eq!(light.agents[1], 0x00829d);
        assert_eq!(light.agents[6], 0x916a00);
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
}
