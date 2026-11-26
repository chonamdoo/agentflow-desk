#![allow(dead_code)]

use std::borrow::Cow;

use anyhow::Result;
use gpui::{AssetSource, Hsla, SharedString, Styled, Svg, px, svg};

pub struct DeskAssets;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconName {
    BrandMark,
    Home,
    Folder,
    Settings,
    ArrowUp,
    Sessions,
    Bots,
    Inbox,
    Terminal,
    Diff,
    Plus,
    Search,
    Sun,
    Moon,
    ExternalLink,
    Shield,
    Check,
    Close,
    Pause,
    Play,
    Refresh,
    ChevronRight,
    ChevronDown,
    PanelRight,
    Alert,
    Sparkles,
}

impl IconName {
    pub const ALL: [IconName; 26] = [
        IconName::BrandMark,
        IconName::Home,
        IconName::Folder,
        IconName::Settings,
        IconName::ArrowUp,
        IconName::Sessions,
        IconName::Bots,
        IconName::Inbox,
        IconName::Terminal,
        IconName::Diff,
        IconName::Plus,
        IconName::Search,
        IconName::Sun,
        IconName::Moon,
        IconName::ExternalLink,
        IconName::Shield,
        IconName::Check,
        IconName::Close,
        IconName::Pause,
        IconName::Play,
        IconName::Refresh,
        IconName::ChevronRight,
        IconName::ChevronDown,
        IconName::PanelRight,
        IconName::Alert,
        IconName::Sparkles,
    ];

    pub fn path(self) -> &'static str {
        match self {
            IconName::BrandMark => "icons/brand-mark.svg",
            IconName::Home => "icons/home.svg",
            IconName::Folder => "icons/folder.svg",
            IconName::Settings => "icons/settings.svg",
            IconName::ArrowUp => "icons/arrow-up.svg",
            IconName::Sessions => "icons/sessions.svg",
            IconName::Bots => "icons/bots.svg",
            IconName::Inbox => "icons/inbox.svg",
            IconName::Terminal => "icons/terminal.svg",
            IconName::Diff => "icons/diff.svg",
            IconName::Plus => "icons/plus.svg",
            IconName::Search => "icons/search.svg",
            IconName::Sun => "icons/sun.svg",
            IconName::Moon => "icons/moon.svg",
            IconName::ExternalLink => "icons/external-link.svg",
            IconName::Shield => "icons/shield.svg",
            IconName::Check => "icons/check.svg",
            IconName::Close => "icons/close.svg",
            IconName::Pause => "icons/pause.svg",
            IconName::Play => "icons/play.svg",
            IconName::Refresh => "icons/refresh.svg",
            IconName::ChevronRight => "icons/chevron-right.svg",
            IconName::ChevronDown => "icons/chevron-down.svg",
            IconName::PanelRight => "icons/panel-right.svg",
            IconName::Alert => "icons/alert.svg",
            IconName::Sparkles => "icons/sparkles.svg",
        }
    }

    pub fn bytes(self) -> &'static [u8] {
        match self {
            IconName::BrandMark => include_bytes!("../../../assets/icons/brand-mark.svg"),
            IconName::Home => include_bytes!("../../../assets/icons/home.svg"),
            IconName::Folder => include_bytes!("../../../assets/icons/folder.svg"),
            IconName::Settings => include_bytes!("../../../assets/icons/settings.svg"),
            IconName::ArrowUp => include_bytes!("../../../assets/icons/arrow-up.svg"),
            IconName::Sessions => include_bytes!("../../../assets/icons/sessions.svg"),
            IconName::Bots => include_bytes!("../../../assets/icons/bots.svg"),
            IconName::Inbox => include_bytes!("../../../assets/icons/inbox.svg"),
            IconName::Terminal => include_bytes!("../../../assets/icons/terminal.svg"),
            IconName::Diff => include_bytes!("../../../assets/icons/diff.svg"),
            IconName::Plus => include_bytes!("../../../assets/icons/plus.svg"),
            IconName::Search => include_bytes!("../../../assets/icons/search.svg"),
            IconName::Sun => include_bytes!("../../../assets/icons/sun.svg"),
            IconName::Moon => include_bytes!("../../../assets/icons/moon.svg"),
            IconName::ExternalLink => include_bytes!("../../../assets/icons/external-link.svg"),
            IconName::Shield => include_bytes!("../../../assets/icons/shield.svg"),
            IconName::Check => include_bytes!("../../../assets/icons/check.svg"),
            IconName::Close => include_bytes!("../../../assets/icons/close.svg"),
            IconName::Pause => include_bytes!("../../../assets/icons/pause.svg"),
            IconName::Play => include_bytes!("../../../assets/icons/play.svg"),
            IconName::Refresh => include_bytes!("../../../assets/icons/refresh.svg"),
            IconName::ChevronRight => include_bytes!("../../../assets/icons/chevron-right.svg"),
            IconName::ChevronDown => include_bytes!("../../../assets/icons/chevron-down.svg"),
            IconName::PanelRight => include_bytes!("../../../assets/icons/panel-right.svg"),
            IconName::Alert => include_bytes!("../../../assets/icons/alert.svg"),
            IconName::Sparkles => include_bytes!("../../../assets/icons/sparkles.svg"),
        }
    }
}

impl AssetSource for DeskAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let found = IconName::ALL
            .iter()
            .copied()
            .find(|icon| icon.path() == path)
            .map(|icon| Cow::Borrowed(icon.bytes()));
        Ok(found)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let prefix = path.trim_end_matches('/');
        let items = IconName::ALL
            .iter()
            .map(|icon| icon.path())
            .filter(|asset_path| {
                prefix.is_empty()
                    || asset_path
                        .strip_prefix(prefix)
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
            .map(SharedString::from)
            .collect();
        Ok(items)
    }
}

pub fn icon_svg(name: IconName, size_px: f32, color: Hsla) -> Svg {
    svg()
        .path(name.path())
        .size(px(size_px))
        .text_color(color)
        .flex_shrink_0()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn every_icon_resolves_to_valid_svg_bytes() {
        let assets = DeskAssets;
        let mut seen_paths = HashSet::new();

        for icon in IconName::ALL {
            let path = icon.path();
            assert!(seen_paths.insert(path), "duplicate icon asset path: {path}");

            let loaded = assets
                .load(path)
                .expect("asset load should succeed")
                .unwrap_or_else(|| panic!("missing embedded icon for {icon:?} at {path}"));
            assert!(!loaded.is_empty(), "empty svg bytes for {icon:?}");

            let text = std::str::from_utf8(loaded.as_ref())
                .unwrap_or_else(|err| panic!("non-utf8 svg for {icon:?}: {err}"));
            let trimmed = text.trim();
            assert!(
                trimmed.starts_with("<svg"),
                "svg for {icon:?} must start with <svg"
            );
            assert!(
                trimmed.ends_with("</svg>"),
                "svg for {icon:?} must end with </svg>"
            );
            assert!(
                trimmed.contains("viewBox="),
                "svg for {icon:?} must declare viewBox"
            );
            assert!(
                trimmed.contains("currentColor"),
                "svg for {icon:?} must use currentColor"
            );
        }
    }

    #[test]
    fn list_returns_all_icons_and_unknown_path_returns_none() {
        let assets = DeskAssets;
        let listed = assets.list("icons").expect("list should succeed");
        assert_eq!(listed.len(), IconName::ALL.len());
        for icon in IconName::ALL {
            assert!(listed.iter().any(|item| item.as_ref() == icon.path()));
        }
        assert!(
            assets
                .load("icons/does-not-exist.svg")
                .expect("load unknown should succeed")
                .is_none()
        );
    }
}
