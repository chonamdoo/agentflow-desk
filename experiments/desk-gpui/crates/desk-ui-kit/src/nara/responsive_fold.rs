use crate::theme::nara_layout;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum NaraDesktopTier {
    Narrow,
    Medium,
    Wide,
}

impl NaraDesktopTier {
    pub fn from_viewport(width: f32, height: f32) -> Self {
        if !height.is_finite() || height < nara_layout::NARA_COMPACT_MIN_HEIGHT_PX {
            return Self::Narrow;
        }
        if !width.is_finite() || width < nara_layout::NARA_MEDIUM_MIN_WIDTH_PX {
            Self::Narrow
        } else if width < nara_layout::NARA_WIDE_MIN_WIDTH_PX {
            Self::Medium
        } else {
            Self::Wide
        }
    }

    pub fn column_count(self) -> u8 {
        match self {
            Self::Wide => 3,
            Self::Medium => 2,
            Self::Narrow => 1,
        }
    }

    pub fn overlay_drawer_width(self, viewport_width: f32) -> f32 {
        let vw = if viewport_width.is_finite() {
            viewport_width.max(nara_layout::ZERO_PX)
        } else {
            nara_layout::ZERO_PX
        };
        match self {
            Self::Wide => nara_layout::NARA_OVERLAY_DRAWER_MAX_WIDTH_PX,
            Self::Medium => (vw * nara_layout::NARA_MEDIUM_OVERLAY_RATIO)
                .min(nara_layout::NARA_OVERLAY_DRAWER_MAX_WIDTH_PX),
            Self::Narrow => (vw - nara_layout::NARA_DRAWER_GUTTER_PX)
                .max(nara_layout::ZERO_PX)
                .min(nara_layout::NARA_OVERLAY_DRAWER_MAX_WIDTH_PX),
        }
    }

    pub fn sidebar_drawer_width(self, viewport_width: f32) -> f32 {
        let vw = if viewport_width.is_finite() {
            viewport_width.max(nara_layout::ZERO_PX)
        } else {
            nara_layout::ZERO_PX
        };
        (vw - nara_layout::NARA_DRAWER_GUTTER_PX)
            .max(nara_layout::ZERO_PX)
            .min(nara_layout::NARA_SIDEBAR_DRAWER_MAX_WIDTH_PX)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NaraFoldTransition<P> {
    None,
    AutoCollapsed {
        tier: NaraDesktopTier,
    },
    AutoRestored {
        tier: NaraDesktopTier,
        panel: P,
    },
    TierChanged {
        from: NaraDesktopTier,
        to: NaraDesktopTier,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NaraDesktopFoldState<P> {
    tier: NaraDesktopTier,
    saved_right_panel: Option<P>,
    left_drawer_open: bool,
    right_overlay_open: bool,
}

impl<P: Copy + PartialEq> Default for NaraDesktopFoldState<P> {
    fn default() -> Self {
        Self {
            tier: NaraDesktopTier::Wide,
            saved_right_panel: None,
            left_drawer_open: false,
            right_overlay_open: false,
        }
    }
}

impl<P: Copy + PartialEq> NaraDesktopFoldState<P> {
    pub fn new(width: f32, height: f32) -> Self {
        Self {
            tier: NaraDesktopTier::from_viewport(width, height),
            saved_right_panel: None,
            left_drawer_open: false,
            right_overlay_open: false,
        }
    }

    pub fn tier(&self) -> NaraDesktopTier {
        self.tier
    }

    pub fn saved_right_panel(&self) -> Option<P> {
        self.saved_right_panel
    }

    pub fn left_drawer_open(&self) -> bool {
        self.left_drawer_open
    }

    pub fn right_overlay_open(&self) -> bool {
        self.right_overlay_open
    }

    pub fn close_transient_drawers(&mut self) {
        self.left_drawer_open = false;
        self.right_overlay_open = false;
    }

    pub fn set_left_drawer_open(&mut self, open: bool) {
        self.left_drawer_open = open;
        if open {
            self.right_overlay_open = false;
        }
    }

    pub fn toggle_left_drawer(&mut self) -> bool {
        let next = !self.left_drawer_open;
        self.set_left_drawer_open(next);
        next
    }

    pub fn set_right_overlay_open(&mut self, open: bool) {
        self.right_overlay_open = open;
        if open {
            self.left_drawer_open = false;
        }
    }

    pub fn toggle_right_overlay(&mut self) -> bool {
        let next = !self.right_overlay_open;
        self.set_right_overlay_open(next);
        next
    }

    pub fn reset_saved_right_panel(&mut self) {
        self.saved_right_panel = None;
    }

    pub fn retain_saved_right_panel(&mut self, panel: P) {
        if self.saved_right_panel.is_none() {
            self.saved_right_panel = Some(panel);
        }
    }

    pub fn on_manual_right_panel_toggle(&mut self) {
        self.saved_right_panel = None;
    }

    pub fn on_thread_switch(&mut self) {
        self.saved_right_panel = None;
        self.close_transient_drawers();
    }

    pub fn observe_viewport(
        &mut self,
        width: f32,
        height: f32,
        active_right_panel: Option<P>,
    ) -> NaraFoldTransition<P> {
        let next = NaraDesktopTier::from_viewport(width, height);
        let prev = self.tier;
        if next == prev {
            return NaraFoldTransition::None;
        }
        self.tier = next;
        self.close_transient_drawers();

        if next < prev {
            if prev == NaraDesktopTier::Wide
                && active_right_panel.is_some()
                && self.saved_right_panel.is_none()
            {
                self.saved_right_panel = active_right_panel;
                return NaraFoldTransition::AutoCollapsed { tier: next };
            }
            return NaraFoldTransition::TierChanged {
                from: prev,
                to: next,
            };
        }

        if next == NaraDesktopTier::Wide
            && let Some(panel) = self.saved_right_panel.take()
        {
            if active_right_panel.is_none() {
                return NaraFoldTransition::AutoRestored { tier: next, panel };
            }
        }

        NaraFoldTransition::TierChanged {
            from: prev,
            to: next,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Panel {
        Diff,
        Overview,
    }

    #[test]
    fn fold_tiers_follow_1180_860_and_480_breakpoints() {
        assert_eq!(
            NaraDesktopTier::from_viewport(1440.0, 900.0),
            NaraDesktopTier::Wide
        );
        assert_eq!(
            NaraDesktopTier::from_viewport(1180.0, 900.0),
            NaraDesktopTier::Wide
        );
        assert_eq!(
            NaraDesktopTier::from_viewport(1179.0, 900.0),
            NaraDesktopTier::Medium
        );
        assert_eq!(
            NaraDesktopTier::from_viewport(860.0, 720.0),
            NaraDesktopTier::Medium
        );
        assert_eq!(
            NaraDesktopTier::from_viewport(859.0, 720.0),
            NaraDesktopTier::Narrow
        );
        assert_eq!(
            NaraDesktopTier::from_viewport(1440.0, 479.0),
            NaraDesktopTier::Narrow
        );
        assert_eq!(
            NaraDesktopTier::from_viewport(960.0, 375.0),
            NaraDesktopTier::Narrow
        );
    }

    #[test]
    fn fold_sequence_1440_960_680_1440_restores_right_panel_and_closes_drawers() {
        let mut state = NaraDesktopFoldState::new(1440.0, 900.0);
        assert_eq!(
            state.observe_viewport(960.0, 720.0, Some(Panel::Diff)),
            NaraFoldTransition::AutoCollapsed {
                tier: NaraDesktopTier::Medium
            }
        );
        assert_eq!(state.saved_right_panel(), Some(Panel::Diff));

        state.set_right_overlay_open(true);
        assert!(state.right_overlay_open());

        assert_eq!(
            state.observe_viewport(680.0, 720.0, None),
            NaraFoldTransition::TierChanged {
                from: NaraDesktopTier::Medium,
                to: NaraDesktopTier::Narrow
            }
        );
        assert!(!state.right_overlay_open());
        assert_eq!(state.saved_right_panel(), Some(Panel::Diff));

        state.set_left_drawer_open(true);
        assert!(state.left_drawer_open());

        assert_eq!(
            state.observe_viewport(1440.0, 900.0, None),
            NaraFoldTransition::AutoRestored {
                tier: NaraDesktopTier::Wide,
                panel: Panel::Diff
            }
        );
        assert!(!state.left_drawer_open());
        assert_eq!(state.saved_right_panel(), None);
    }

    #[test]
    fn short_height_roundtrip_960_960x375_1440x375_1440x900_restores_panel() {
        let mut state = NaraDesktopFoldState::new(1440.0, 900.0);
        assert_eq!(
            state.observe_viewport(960.0, 900.0, Some(Panel::Overview)),
            NaraFoldTransition::AutoCollapsed {
                tier: NaraDesktopTier::Medium
            }
        );
        assert_eq!(
            state.observe_viewport(960.0, 375.0, None),
            NaraFoldTransition::TierChanged {
                from: NaraDesktopTier::Medium,
                to: NaraDesktopTier::Narrow
            }
        );
        assert_eq!(state.saved_right_panel(), Some(Panel::Overview));
        assert_eq!(
            state.observe_viewport(1440.0, 375.0, None),
            NaraFoldTransition::None
        );
        assert_eq!(state.saved_right_panel(), Some(Panel::Overview));
        assert_eq!(
            state.observe_viewport(1440.0, 900.0, None),
            NaraFoldTransition::AutoRestored {
                tier: NaraDesktopTier::Wide,
                panel: Panel::Overview
            }
        );
    }

    #[test]
    fn thread_switch_and_manual_toggle_clear_saved_right_panel() {
        let mut state = NaraDesktopFoldState::new(1440.0, 900.0);
        let _ = state.observe_viewport(960.0, 720.0, Some(Panel::Diff));
        state.set_right_overlay_open(true);
        state.on_thread_switch();
        assert_eq!(state.saved_right_panel(), None);
        assert!(!state.right_overlay_open());
        assert_eq!(
            state.observe_viewport(1440.0, 900.0, None),
            NaraFoldTransition::TierChanged {
                from: NaraDesktopTier::Medium,
                to: NaraDesktopTier::Wide
            }
        );

        let _ = state.observe_viewport(960.0, 720.0, Some(Panel::Overview));
        state.on_manual_right_panel_toggle();
        assert_eq!(state.saved_right_panel(), None);
        assert_eq!(
            state.observe_viewport(1440.0, 900.0, None),
            NaraFoldTransition::TierChanged {
                from: NaraDesktopTier::Medium,
                to: NaraDesktopTier::Wide
            }
        );
    }

    #[test]
    fn retain_saved_right_panel_preserves_deferred_panel_without_overwriting() {
        let mut state = NaraDesktopFoldState::new(1440.0, 900.0);
        let _ = state.observe_viewport(960.0, 720.0, Some(Panel::Diff));
        assert_eq!(
            state.observe_viewport(1440.0, 900.0, None),
            NaraFoldTransition::AutoRestored {
                tier: NaraDesktopTier::Wide,
                panel: Panel::Diff
            }
        );
        state.retain_saved_right_panel(Panel::Diff);
        state.retain_saved_right_panel(Panel::Overview);
        assert_eq!(state.saved_right_panel(), Some(Panel::Diff));
        state.on_thread_switch();
        assert_eq!(state.saved_right_panel(), None);
    }
}
