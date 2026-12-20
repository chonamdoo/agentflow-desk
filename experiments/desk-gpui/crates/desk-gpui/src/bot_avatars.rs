use crate::theme::space;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use gpui::{Div, ImageFormat, ParentElement, Styled, div, prelude::*, px, rgb, rgba};

use crate::theme::ThemeMode;
use crate::theme::ThemePalette;

const MAX_CUSTOM_AVATAR_BYTES: usize = 5 * 1024 * 1024;
const IMG_SEED_PREFIX: &str = "img:";
const PRESET_SEED_PREFIX: &str = "preset:";

pub(crate) const PRESET_COUNT: usize = 16;
pub(crate) static PRESET_NAMES: std::sync::LazyLock<[String; PRESET_COUNT]> =
    std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!(
            "../../../../../design/ui/agentflow/assets/profiles/names.json"
        ))
        .expect("profile names")
    });

type AvatarAsset = (&'static str, &'static [u8]);

macro_rules! profile {
    ($index:literal, $suffix:literal) => {
        (
            concat!("profiles/preset-", stringify!($index), $suffix, ".svg"),
            include_bytes!(concat!(
                "../../../../../design/ui/agentflow/assets/profiles/preset-",
                stringify!($index),
                $suffix,
                ".svg"
            )),
        )
    };
    ($index:literal) => {
        [profile!($index, ""), profile!($index, "-dark")]
    };
}

pub(crate) static PRESET_ASSETS: [[AvatarAsset; 2]; PRESET_COUNT] = [
    profile!(0),
    profile!(1),
    profile!(2),
    profile!(3),
    profile!(4),
    profile!(5),
    profile!(6),
    profile!(7),
    profile!(8),
    profile!(9),
    profile!(10),
    profile!(11),
    profile!(12),
    profile!(13),
    profile!(14),
    profile!(15),
];

#[derive(Clone)]
pub enum ResolvedBotAvatar {
    Preset(usize),
    Custom(Arc<gpui::Image>),
}

fn avatar_image_cache() -> &'static Mutex<HashMap<String, Option<Arc<gpui::Image>>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<Arc<gpui::Image>>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn bot_avatars_dir() -> PathBuf {
    let base = std::env::var_os("AGENTFLOW_DESK_HOME")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".agentflow-desk")
        });
    base.join("desktop").join("bot-avatars")
}

fn image_format_for_ext(ext: &str) -> Option<(ImageFormat, &'static str)> {
    match ext.to_ascii_lowercase().as_str() {
        "png" => Some((ImageFormat::Png, "png")),
        "jpg" | "jpeg" => Some((ImageFormat::Jpeg, "jpg")),
        "webp" => Some((ImageFormat::Webp, "webp")),
        "gif" => Some((ImageFormat::Gif, "gif")),
        _ => None,
    }
}

fn is_safe_avatar_filename(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 56
        && !name.starts_with('.')
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
            .and_then(image_format_for_ext)
            .is_some()
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn fallback_preset_index(fallback_key: &str, palette_len: usize) -> usize {
    if palette_len == 0 {
        return 0;
    }
    (fnv1a_64(fallback_key.as_bytes()) as usize) % palette_len
}

pub fn import_custom_avatar_file(src: &Path) -> Result<(String, Arc<gpui::Image>), String> {
    import_custom_avatar_file_into(src, &bot_avatars_dir())
}

fn import_custom_avatar_file_into(
    src: &Path,
    target_dir: &Path,
) -> Result<(String, Arc<gpui::Image>), String> {
    let ext_raw = src.extension().and_then(|e| e.to_str()).unwrap_or_default();
    let Some((fmt, canonical_ext)) = image_format_for_ext(ext_raw) else {
        return Err("PNG, JPG, WebP, GIF 이미지만 선택할 수 있습니다.".to_string());
    };
    let bytes =
        std::fs::read(src).map_err(|err| format!("이미지 파일을 읽지 못했습니다: {err}"))?;
    if bytes.is_empty() {
        return Err("비어 있는 이미지 파일은 사용할 수 없습니다.".to_string());
    }
    if bytes.len() > MAX_CUSTOM_AVATAR_BYTES {
        return Err("5MB 이하의 이미지 파일만 업로드할 수 있습니다.".to_string());
    }

    let hash_hex = format!("{:016x}", fnv1a_64(&bytes));
    let short_hex = crate::ui_components::truncate_utf8_chars(&hash_hex, 12);
    let filename = format!("{short_hex}.{canonical_ext}");
    let seed = format!("{IMG_SEED_PREFIX}{filename}");

    std::fs::create_dir_all(target_dir)
        .map_err(|err| format!("캐릭터 이미지 폴더를 만들지 못했습니다: {err}"))?;
    let dest = target_dir.join(&filename);
    std::fs::write(&dest, &bytes)
        .map_err(|err| format!("캐릭터 이미지를 저장하지 못했습니다: {err}"))?;

    let image = Arc::new(gpui::Image::from_bytes(fmt, bytes));
    if let Ok(mut guard) = avatar_image_cache().lock() {
        guard.insert(seed.clone(), Some(image.clone()));
    }
    Ok((seed, image))
}

fn load_cached_custom_image(seed: &str, dir: &Path) -> Option<Arc<gpui::Image>> {
    let filename = seed.strip_prefix(IMG_SEED_PREFIX)?;
    if !is_safe_avatar_filename(filename) {
        return None;
    }
    if let Ok(guard) = avatar_image_cache().lock()
        && let Some(cached) = guard.get(seed)
    {
        return cached.clone();
    }

    let path = dir.join(filename);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    let loaded = image_format_for_ext(ext).and_then(|(fmt, _)| {
        let bytes = std::fs::read(&path).ok()?;
        if bytes.is_empty() || bytes.len() > MAX_CUSTOM_AVATAR_BYTES {
            return None;
        }
        Some(Arc::new(gpui::Image::from_bytes(fmt, bytes)))
    });
    if let Ok(mut guard) = avatar_image_cache().lock() {
        guard.insert(seed.to_string(), loaded.clone());
    }
    loaded
}

pub fn resolve_bot_avatar(
    avatar_seed: Option<&str>,
    fallback_key: &str,
    palette_len: usize,
) -> ResolvedBotAvatar {
    resolve_bot_avatar_in_dir(avatar_seed, fallback_key, palette_len, &bot_avatars_dir())
}

fn resolve_bot_avatar_in_dir(
    avatar_seed: Option<&str>,
    fallback_key: &str,
    palette_len: usize,
    dir: &Path,
) -> ResolvedBotAvatar {
    let len = palette_len.max(1);
    if let Some(seed) = avatar_seed.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(img) = load_cached_custom_image(seed, dir) {
            return ResolvedBotAvatar::Custom(img);
        }
        if let Some(raw_idx) = seed.strip_prefix(PRESET_SEED_PREFIX)
            && let Ok(idx) = raw_idx.trim().parse::<usize>()
        {
            return ResolvedBotAvatar::Preset(if idx < PRESET_COUNT { idx } else { idx % len });
        }
    }
    ResolvedBotAvatar::Preset(fallback_preset_index(fallback_key, len))
}

pub fn render_resolved_bot_avatar(
    avatar: &ResolvedBotAvatar,
    palette: &ThemePalette,
    status_pip_hex: Option<u32>,
    size_px: f32,
    ground_hex: u32,
) -> Div {
    match avatar {
        ResolvedBotAvatar::Preset(idx) => {
            let theme = usize::from(palette.mode == ThemeMode::Dark);
            let (path, _) = PRESET_ASSETS[*idx % PRESET_COUNT][theme];
            let image = gpui::img(gpui::ImageSource::Resource(gpui::Resource::Embedded(
                path.into(),
            )))
            .size(px(size_px));
            with_status_pip(image, status_pip_hex, size_px, ground_hex)
        }
        ResolvedBotAvatar::Custom(img_arc) => {
            render_custom_avatar_image(img_arc, palette, status_pip_hex, size_px, ground_hex)
        }
    }
}

pub fn render_custom_avatar_image(
    img_arc: &Arc<gpui::Image>,
    palette: &ThemePalette,
    status_pip_hex: Option<u32>,
    size_px: f32,
    ground_hex: u32,
) -> Div {
    let image = div()
        .size(px(size_px))
        .rounded_full()
        .bg(rgb(palette.s2))
        .border_1()
        .border_color(rgba(palette.line2))
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .child(
            gpui::img(img_arc.clone())
                .size(px(size_px))
                .rounded_full()
                .object_fit(gpui::ObjectFit::Cover),
        );
    with_status_pip(image, status_pip_hex, size_px, ground_hex)
}

fn with_status_pip(
    image: impl IntoElement,
    status_pip_hex: Option<u32>,
    size_px: f32,
    ground_hex: u32,
) -> Div {
    let mut wrap = div()
        .relative()
        .size(px(size_px))
        .flex_shrink_0()
        .child(image);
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
                .p(px(offset))
                .child(div().size(px(pip_size)).rounded_full().bg(rgb(pip_hex))),
        );
    }

    wrap
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompositeAvatarSlot {
    pub x: f32,
    pub y: f32,
    pub diameter: f32,
}

pub fn composite_group_avatar_slots(member_count: usize, size_px: f32) -> Vec<CompositeAvatarSlot> {
    let clamped = size_px.max(12.0);
    match member_count {
        0 => Vec::new(),
        1 => vec![CompositeAvatarSlot {
            x: 0.0,
            y: 0.0,
            diameter: clamped,
        }],
        2 => {
            let d = (clamped * 0.68).max(8.0).min(clamped);
            let tail = (clamped - d).max(0.0);
            vec![
                CompositeAvatarSlot {
                    x: 0.0,
                    y: 0.0,
                    diameter: d,
                },
                CompositeAvatarSlot {
                    x: tail,
                    y: tail,
                    diameter: d,
                },
            ]
        }
        _ => {
            let d = (clamped * 0.56).max(7.0).min(clamped);
            let mid_x = ((clamped - d) * 0.5).max(0.0);
            let tail = (clamped - d).max(0.0);
            vec![
                CompositeAvatarSlot {
                    x: mid_x,
                    y: 0.0,
                    diameter: d,
                },
                CompositeAvatarSlot {
                    x: 0.0,
                    y: tail,
                    diameter: d,
                },
                CompositeAvatarSlot {
                    x: tail,
                    y: tail,
                    diameter: d,
                },
            ]
        }
    }
}

pub fn render_composite_group_avatar(
    avatars: &[ResolvedBotAvatar],
    palette: &ThemePalette,
    status_pip_hex: Option<u32>,
    size_px: f32,
    ground_hex: u32,
) -> Div {
    let clamped = size_px.max(12.0);
    if avatars.is_empty() {
        return render_resolved_bot_avatar(
            &ResolvedBotAvatar::Preset(0),
            palette,
            status_pip_hex,
            clamped,
            ground_hex,
        );
    }
    if avatars.len() == 1 {
        return render_resolved_bot_avatar(
            &avatars[0],
            palette,
            status_pip_hex,
            clamped,
            ground_hex,
        );
    }

    let slots = composite_group_avatar_slots(avatars.len(), clamped);
    let ring_pad = if clamped <= 20.0 { 1.0 } else { 1.5 };
    let mut wrap = div().relative().size(px(clamped)).flex_shrink_0();

    for (idx, (avatar, slot)) in avatars.iter().zip(slots.iter()).enumerate() {
        let inner_size = (slot.diameter - ring_pad * 2.0).max(6.0);
        let mut cell = div()
            .absolute()
            .left(px(slot.x))
            .top(px(slot.y))
            .size(px(slot.diameter))
            .rounded_full()
            .bg(rgb(ground_hex))
            .flex()
            .items_center()
            .justify_center()
            .child(render_resolved_bot_avatar(
                avatar, palette, None, inner_size, ground_hex,
            ));
        if idx > 0 {
            cell = cell.border_1().border_color(rgb(ground_hex));
        }
        wrap = wrap.child(cell);
    }

    if let Some(pip_hex) = status_pip_hex {
        let pip_size = (clamped * 0.30).clamp(5.5, 10.0);
        let notch_size = pip_size + (clamped * 0.10).clamp(2.0, 3.5);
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
                .p(px(offset))
                .child(div().size(px(pip_size)).rounded_full().bg(rgb(pip_hex))),
        );
    }

    wrap
}

#[cfg(test)]
mod tests {
    use super::*;

    const TINY_PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    #[test]
    fn resolve_preset_and_fallback_hash_behave_deterministically() {
        let dir = Path::new("/tmp/nonexistent-bot-avatars-test");
        match resolve_bot_avatar_in_dir(Some("preset:4"), "bot-1role", 7, dir) {
            ResolvedBotAvatar::Preset(idx) => assert_eq!(idx, 4),
            ResolvedBotAvatar::Custom(_) => panic!("expected preset"),
        }
        for i in 0..16 {
            assert!(
                matches!(resolve_bot_avatar_in_dir(Some(&format!("preset:{i}")), "bot-1role", 7, dir), ResolvedBotAvatar::Preset(idx) if idx == i)
            );
        }
        assert!(matches!(
            resolve_bot_avatar_in_dir(Some("preset:16"), "bot-1role", 7, dir),
            ResolvedBotAvatar::Preset(2)
        ));
        let f1 = match resolve_bot_avatar_in_dir(None, "bot-alpha", 7, dir) {
            ResolvedBotAvatar::Preset(idx) => idx,
            ResolvedBotAvatar::Custom(_) => panic!("expected preset"),
        };
        let f2 = match resolve_bot_avatar_in_dir(Some("img:../etc/passwd.png"), "bot-alpha", 7, dir)
        {
            ResolvedBotAvatar::Preset(idx) => idx,
            ResolvedBotAvatar::Custom(_) => panic!("unsafe path must fallback"),
        };
        assert_eq!(f1, f2);
        assert!(!is_safe_avatar_filename("../etc/passwd.png"));
        assert!(!is_safe_avatar_filename("a/b.png"));
        assert!(is_safe_avatar_filename("0123456789ab.png"));
    }

    #[test]
    fn import_custom_avatar_copies_valid_png_and_resolves() {
        let base = std::env::temp_dir().join(format!("af-avatar-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        let src = base.join("source.png");
        let store = base.join("store");
        std::fs::write(&src, TINY_PNG).unwrap();

        let (seed, _img) = import_custom_avatar_file_into(&src, &store).expect("import png");
        assert!(seed.starts_with("img:"));
        assert!(seed.ends_with(".png"));
        assert!(seed.len() <= 64);

        match resolve_bot_avatar_in_dir(Some(&seed), "fallback", 7, &store) {
            ResolvedBotAvatar::Custom(_) => {}
            ResolvedBotAvatar::Preset(_) => panic!("expected custom image after import"),
        }

        let bad_ext = base.join("notes.txt");
        std::fs::write(&bad_ext, b"hello").unwrap();
        assert!(import_custom_avatar_file_into(&bad_ext, &store).is_err());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn composite_group_avatar_slots_cover_two_and_three_bots_cleanly() {
        assert!(composite_group_avatar_slots(0, 18.0).is_empty());
        let one = composite_group_avatar_slots(1, 18.0);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].diameter, 18.0);

        let two = composite_group_avatar_slots(2, 20.0);
        assert_eq!(two.len(), 2);
        assert!(two[0].x < two[1].x && two[0].y < two[1].y);
        assert!(two[1].x + two[1].diameter <= 20.05);
        assert!(two[1].y + two[1].diameter <= 20.05);

        let three = composite_group_avatar_slots(5, 24.0);
        assert_eq!(three.len(), 3);
        assert!(three[0].y < three[1].y && three[0].y < three[2].y);
        assert!(three[1].x < three[2].x);

        for mode in [
            crate::theme::ThemeMode::Dark,
            crate::theme::ThemeMode::Light,
        ] {
            let palette = ThemePalette::for_mode(mode);
            let _two = render_composite_group_avatar(
                &[ResolvedBotAvatar::Preset(0), ResolvedBotAvatar::Preset(1)],
                palette,
                Some(palette.running),
                18.0,
                palette.sunk,
            );
            let _three = render_composite_group_avatar(
                &[
                    ResolvedBotAvatar::Preset(0),
                    ResolvedBotAvatar::Preset(2),
                    ResolvedBotAvatar::Preset(4),
                ],
                palette,
                None,
                26.0,
                palette.s1,
            );
        }
    }
}
