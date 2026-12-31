use crate::theme::space;
use std::borrow::Cow;
use std::sync::{Arc, LazyLock};

use anyhow::Result;
use gpui::{
    AssetSource, Div, Hsla, ParentElement, Rgba, SharedString, Styled, Svg, div, px, rgb, svg,
};

pub struct DeskAssets;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconName {
    Home,
    Folder,
    File,
    Settings,
    ArrowUp,
    Mic,
    Sessions,
    Bots,
    BotCharacter,
    BotCharacterSm,
    BotHex,
    BotDrop,
    BotTri,
    BotCloud,
    BotShield,
    BotEgg,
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
    PanelLeft,
    PanelRight,
    BarChart,
    WifiOff,
    Laptop,
    Clipboard,
    SquarePen,
    Alert,
    Sparkles,
    Pencil,
    Link,
    Trash,
    Calendar,
    History,
    Dots,
    Download,
    Lock,
    Eye,
    EyeOff,
    Bell,
    Stop,
    Globe,
    Pin,
    Bookmark,
    BookmarkFilled,
    ArrowLeft,
    Keyboard,
    Maximize,
    Minimize,
    Camera,
}

impl IconName {
    pub const ALL: [IconName; 62] = [
        IconName::Home,
        IconName::Folder,
        IconName::File,
        IconName::Settings,
        IconName::ArrowUp,
        IconName::Mic,
        IconName::Sessions,
        IconName::Bots,
        IconName::BotCharacter,
        IconName::BotCharacterSm,
        IconName::BotHex,
        IconName::BotDrop,
        IconName::BotTri,
        IconName::BotCloud,
        IconName::BotShield,
        IconName::BotEgg,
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
        IconName::PanelLeft,
        IconName::PanelRight,
        IconName::BarChart,
        IconName::WifiOff,
        IconName::Laptop,
        IconName::Clipboard,
        IconName::SquarePen,
        IconName::Alert,
        IconName::Sparkles,
        IconName::Pencil,
        IconName::Link,
        IconName::Trash,
        IconName::Calendar,
        IconName::History,
        IconName::Dots,
        IconName::Download,
        IconName::Lock,
        IconName::Eye,
        IconName::EyeOff,
        IconName::Bell,
        IconName::Stop,
        IconName::Globe,
        IconName::Pin,
        IconName::Bookmark,
        IconName::BookmarkFilled,
        IconName::ArrowLeft,
        IconName::Keyboard,
        IconName::Maximize,
        IconName::Minimize,
        IconName::Camera,
    ];

    pub const BOT_SHAPES: [IconName; 7] = [
        IconName::BotCharacter,
        IconName::BotHex,
        IconName::BotDrop,
        IconName::BotTri,
        IconName::BotCloud,
        IconName::BotShield,
        IconName::BotEgg,
    ];

    pub fn path(self) -> &'static str {
        match self {
            IconName::Home => "icons/home.svg",
            IconName::Folder => "icons/folder.svg",
            IconName::File => "icons/file.svg",
            IconName::Settings => "icons/settings.svg",
            IconName::ArrowUp => "icons/arrow-up.svg",
            IconName::Mic => "icons/mic.svg",
            IconName::Sessions => "icons/sessions.svg",
            IconName::Bots => "icons/bots.svg",
            IconName::BotCharacter => "icons/bot-character.svg",
            IconName::BotCharacterSm => "icons/bot-character-sm.svg",
            IconName::BotHex => "icons/bot-hex.svg",
            IconName::BotDrop => "icons/bot-drop.svg",
            IconName::BotTri => "icons/bot-tri.svg",
            IconName::BotCloud => "icons/bot-cloud.svg",
            IconName::BotShield => "icons/bot-shield.svg",
            IconName::BotEgg => "icons/bot-egg.svg",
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
            IconName::PanelLeft => "icons/panel-left.svg",
            IconName::PanelRight => "icons/panel-right.svg",
            IconName::BarChart => "icons/bar-chart.svg",
            IconName::WifiOff => "icons/wifi-off.svg",
            IconName::Laptop => "icons/laptop.svg",
            IconName::Clipboard => "icons/clipboard.svg",
            IconName::SquarePen => "icons/square-pen.svg",
            IconName::Alert => "icons/alert.svg",
            IconName::Sparkles => "icons/sparkles.svg",
            IconName::Pencil => "icons/pencil.svg",
            IconName::Link => "icons/link.svg",
            IconName::Trash => "icons/trash.svg",
            IconName::Calendar => "icons/calendar.svg",
            IconName::History => "icons/history.svg",
            IconName::Dots => "icons/dots.svg",
            IconName::Download => "icons/download.svg",
            IconName::Lock => "icons/lock.svg",
            IconName::Eye => "icons/eye.svg",
            IconName::EyeOff => "icons/eye-off.svg",
            IconName::Bell => "icons/bell.svg",
            IconName::Stop => "icons/stop.svg",
            IconName::Globe => "icons/globe.svg",
            IconName::Pin => "icons/pin.svg",
            IconName::Bookmark => "icons/bookmark.svg",
            IconName::BookmarkFilled => "icons/bookmark-filled.svg",
            IconName::ArrowLeft => "icons/arrow-left.svg",
            IconName::Keyboard => "icons/keyboard.svg",
            IconName::Maximize => "icons/maximize.svg",
            IconName::Minimize => "icons/minimize.svg",
            IconName::Camera => "icons/camera.svg",
        }
    }

    pub fn bytes(self) -> &'static [u8] {
        match self {
            IconName::Home => include_bytes!("../../../assets/icons/home.svg"),
            IconName::Folder => include_bytes!("../../../assets/icons/folder.svg"),
            IconName::File => include_bytes!("../../../assets/icons/file.svg"),
            IconName::Settings => include_bytes!("../../../assets/icons/settings.svg"),
            IconName::ArrowUp => include_bytes!("../../../assets/icons/arrow-up.svg"),
            IconName::Mic => include_bytes!("../../../assets/icons/mic.svg"),
            IconName::Sessions => include_bytes!("../../../assets/icons/sessions.svg"),
            IconName::Bots => include_bytes!("../../../assets/icons/bots.svg"),
            IconName::BotCharacter => include_bytes!("../../../assets/icons/bot-character.svg"),
            IconName::BotCharacterSm => {
                include_bytes!("../../../assets/icons/bot-character-sm.svg")
            }
            IconName::BotHex => include_bytes!("../../../assets/icons/bot-hex.svg"),
            IconName::BotDrop => include_bytes!("../../../assets/icons/bot-drop.svg"),
            IconName::BotTri => include_bytes!("../../../assets/icons/bot-tri.svg"),
            IconName::BotCloud => include_bytes!("../../../assets/icons/bot-cloud.svg"),
            IconName::BotShield => include_bytes!("../../../assets/icons/bot-shield.svg"),
            IconName::BotEgg => include_bytes!("../../../assets/icons/bot-egg.svg"),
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
            IconName::PanelLeft => include_bytes!("../../../assets/icons/panel-left.svg"),
            IconName::PanelRight => include_bytes!("../../../assets/icons/panel-right.svg"),
            IconName::BarChart => include_bytes!("../../../assets/icons/bar-chart.svg"),
            IconName::WifiOff => include_bytes!("../../../assets/icons/wifi-off.svg"),
            IconName::Laptop => include_bytes!("../../../assets/icons/laptop.svg"),
            IconName::Clipboard => include_bytes!("../../../assets/icons/clipboard.svg"),
            IconName::SquarePen => include_bytes!("../../../assets/icons/square-pen.svg"),
            IconName::Alert => include_bytes!("../../../assets/icons/alert.svg"),
            IconName::Sparkles => include_bytes!("../../../assets/icons/sparkles.svg"),
            IconName::Pencil => include_bytes!("../../../assets/icons/pencil.svg"),
            IconName::Link => include_bytes!("../../../assets/icons/link.svg"),
            IconName::Trash => include_bytes!("../../../assets/icons/trash.svg"),
            IconName::Calendar => include_bytes!("../../../assets/icons/calendar.svg"),
            IconName::History => include_bytes!("../../../assets/icons/history.svg"),
            IconName::Dots => include_bytes!("../../../assets/icons/dots.svg"),
            IconName::Download => include_bytes!("../../../assets/icons/download.svg"),
            IconName::Lock => include_bytes!("../../../assets/icons/lock.svg"),
            IconName::Eye => include_bytes!("../../../assets/icons/eye.svg"),
            IconName::EyeOff => include_bytes!("../../../assets/icons/eye-off.svg"),
            IconName::Bell => include_bytes!("../../../assets/icons/bell.svg"),
            IconName::Stop => include_bytes!("../../../assets/icons/stop.svg"),
            IconName::Globe => include_bytes!("../../../assets/icons/globe.svg"),
            IconName::Pin => include_bytes!("../../../assets/icons/pin.svg"),
            IconName::Bookmark => include_bytes!("../../../assets/icons/bookmark.svg"),
            IconName::BookmarkFilled => include_bytes!("../../../assets/icons/bookmark-filled.svg"),
            IconName::ArrowLeft => include_bytes!("../../../assets/icons/arrow-left.svg"),
            IconName::Keyboard => include_bytes!("../../../assets/icons/keyboard.svg"),
            IconName::Maximize => include_bytes!("../../../assets/icons/maximize.svg"),
            IconName::Minimize => include_bytes!("../../../assets/icons/minimize.svg"),
            IconName::Camera => include_bytes!("../../../assets/icons/camera.svg"),
        }
    }
}

pub fn brand_logo(size_px: f32) -> gpui::Img {
    static LOGO: LazyLock<Arc<gpui::Image>> = LazyLock::new(|| {
        Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Png,
            include_bytes!("../../../../../design/ui/agentflow/icons/web/icon-192x192.png")
                .to_vec(),
        ))
    });
    gpui::img(Arc::clone(&LOGO))
        .size(px(size_px))
        .flex_shrink_0()
}

const BRAND_RING_SM_PATH: &str = "brand/nara-ring-sm.svg";
const BRAND_RING_LG_PATH: &str = "brand/nara-ring-lg.svg";
const BRAND_RING_SM_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128"><defs><clipPath id="c"><path d="M64 2 C92 2 104 2 114 9 C125 17 126 29 126 64 C126 99 125 111 114 119 C104 126 92 126 64 126 C36 126 24 126 14 119 C3 111 2 99 2 64 C2 29 3 17 14 9 C24 2 36 2 64 2 Z"/></clipPath></defs><path clip-path="url(#c)" d="M64 2 C92 2 104 2 114 9 C125 17 126 29 126 64 C126 99 125 111 114 119 C104 126 92 126 64 126 C36 126 24 126 14 119 C3 111 2 99 2 64 C2 29 3 17 14 9 C24 2 36 2 64 2 Z" fill="none" stroke="currentColor" stroke-width="10.67"/></svg>"#;
const BRAND_RING_LG_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128"><defs><clipPath id="c"><path d="M64 2 C92 2 104 2 114 9 C125 17 126 29 126 64 C126 99 125 111 114 119 C104 126 92 126 64 126 C36 126 24 126 14 119 C3 111 2 99 2 64 C2 29 3 17 14 9 C24 2 36 2 64 2 Z"/></clipPath></defs><path clip-path="url(#c)" d="M64 2 C92 2 104 2 114 9 C125 17 126 29 126 64 C126 99 125 111 114 119 C104 126 92 126 64 126 C36 126 24 126 14 119 C3 111 2 99 2 64 C2 29 3 17 14 9 C24 2 36 2 64 2 Z" fill="none" stroke="currentColor" stroke-width="4.57"/></svg>"#;

pub fn brand_logo_with_ring(size_px: f32, palette: &crate::theme::ThemePalette) -> Div {
    let mut wrap = div()
        .relative()
        .size(px(size_px))
        .flex_shrink_0()
        .child(brand_logo(size_px));
    if (palette.mkl & 0xff) != 0 {
        let ring_path = if size_px <= 32.0 {
            BRAND_RING_SM_PATH
        } else {
            BRAND_RING_LG_PATH
        };
        wrap = wrap.child(
            svg()
                .path(ring_path)
                .absolute()
                .top_0()
                .left_0()
                .size(px(size_px))
                .text_color(gpui::rgba(palette.mkl)),
        );
    }
    wrap
}

pub fn bot_shape_icon(shape_index: usize, size_px: f32) -> IconName {
    if size_px <= 22.0 {
        IconName::BotCharacterSm
    } else {
        IconName::BOT_SHAPES[shape_index % IconName::BOT_SHAPES.len()]
    }
}

pub fn bot_character_avatar(
    shape_index: usize,
    hue: Rgba,
    status_pip_hex: Option<u32>,
    size_px: f32,
    ground_hex: u32,
) -> Div {
    let icon = bot_shape_icon(shape_index, size_px);
    let mut wrap = div()
        .relative()
        .size(px(size_px))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(icon_svg(icon, size_px, Hsla::from(hue)));

    if let Some(pip_hex) = status_pip_hex {
        let pip_size = (size_px * 0.34).clamp(6.5, 12.0);
        let notch_size = pip_size + (size_px * 0.12).clamp(2.5, 4.0);
        let offset = (notch_size - pip_size) * 0.5;
        wrap = wrap.child(
            div()
                .absolute()
                .right(px(-space::legacy::PX1))
                .bottom(px(-space::legacy::PX1))
                .size(px(notch_size))
                .rounded_full()
                .bg(rgb(ground_hex))
                .flex()
                .items_center()
                .justify_center()
                .child(div().size(px(pip_size)).rounded_full().bg(rgb(pip_hex)))
                .p(px(offset)),
        );
    }

    wrap
}

impl AssetSource for DeskAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == BRAND_RING_SM_PATH {
            return Ok(Some(Cow::Borrowed(BRAND_RING_SM_SVG)));
        }
        if path == BRAND_RING_LG_PATH {
            return Ok(Some(Cow::Borrowed(BRAND_RING_LG_SVG)));
        }
        if let Some((_, bytes)) = crate::bot_avatars::PRESET_ASSETS
            .iter()
            .flatten()
            .find(|(name, _)| *name == path)
        {
            return Ok(Some(Cow::Borrowed(*bytes)));
        }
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
            .chain(
                crate::bot_avatars::PRESET_ASSETS
                    .iter()
                    .flatten()
                    .map(|(path, _)| *path),
            )
            .chain([BRAND_RING_SM_PATH, BRAND_RING_LG_PATH])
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
    fn embedded_assets_list_missing_path_and_bot_shape_boundaries() {
        let assets = DeskAssets;
        assert_eq!(assets.list("profiles").unwrap().len(), 32);
        assert_eq!(assets.list("brand").unwrap().len(), 2);
        for path in [BRAND_RING_SM_PATH, BRAND_RING_LG_PATH] {
            let svg = assets.load(path).unwrap().unwrap();
            let text = std::str::from_utf8(svg.as_ref()).expect("utf8 ring svg");
            assert!(text.contains("clipPath"));
            assert!(text.contains("currentColor"));
        }
        let mut unique = HashSet::new();
        for i in 0..16 {
            assert!(!crate::bot_avatars::PRESET_NAMES[i].is_empty());
            for suffix in ["", "-dark"] {
                let path = format!("profiles/preset-{i}{suffix}.svg");
                let svg = assets.load(&path).unwrap().unwrap();
                assert!(svg.starts_with(b"<svg"));
                assert!(unique.insert(svg));
            }
        }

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

        assert_eq!(bot_shape_icon(0, 16.0), IconName::BotCharacterSm);
        assert_eq!(bot_shape_icon(3, 20.0), IconName::BotCharacterSm);
        assert_eq!(bot_shape_icon(6, 22.0), IconName::BotCharacterSm);

        let large: Vec<IconName> = (0..7).map(|i| bot_shape_icon(i, 32.0)).collect();
        let unique_shapes: HashSet<IconName> = large.iter().copied().collect();
        assert_eq!(unique_shapes.len(), 7);
        assert_eq!(large[0], IconName::BotCharacter);
        assert_eq!(bot_shape_icon(7, 32.0), IconName::BotCharacter);

        for icon in IconName::BOT_SHAPES
            .iter()
            .copied()
            .chain(std::iter::once(IconName::BotCharacterSm))
        {
            let text = std::str::from_utf8(icon.bytes()).expect("utf8 bot svg");
            assert!(
                text.contains("fill-rule=\"evenodd\""),
                "bot icon {icon:?} must knock out eyes with evenodd"
            );
        }
    }
}
