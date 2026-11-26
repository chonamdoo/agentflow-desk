use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use gpui::{Hsla, Rgba, rgb};

use crate::theme::{ThemeMode, ThemePalette};

const DARK_ANSI_16: [u32; 16] = [
    0x151920, // Black
    0xfd595f, // Red
    0x43cc87, // Green
    0xfbad35, // Yellow
    0x3cb2f9, // Blue
    0xbd96f6, // Magenta
    0x00c0de, // Cyan
    0xbabec5, // White
    0x656971, // Bright Black
    0xff8a8e, // Bright Red
    0x74dfa9, // Bright Green
    0xffc76e, // Bright Yellow
    0x78cbff, // Bright Blue
    0xd3b9fb, // Bright Magenta
    0x5bd9ee, // Bright Cyan
    0xf1f2f5, // Bright White
];

const LIGHT_ANSI_16: [u32; 16] = [
    0x12151b, // Black
    0xd01d21, // Red
    0x007f43, // Green
    0xb26200, // Yellow
    0x006dbd, // Blue
    0x7444b4, // Magenta
    0x00779a, // Cyan
    0x636870, // White
    0x70757d, // Bright Black
    0xe03b3f, // Bright Red
    0x19995a, // Bright Green
    0xda7000, // Bright Yellow
    0x1b84d4, // Bright Blue
    0x8b5ad0, // Bright Magenta
    0x0b91b5, // Bright Cyan
    0x3d4149, // Bright White
];

pub fn default_bg_for(mode: ThemeMode) -> Hsla {
    rgb(ThemePalette::for_mode(mode).sunk).into()
}

pub fn default_fg_for(mode: ThemeMode) -> Hsla {
    rgb(ThemePalette::for_mode(mode).fg).into()
}

pub fn cursor_hex_for(mode: ThemeMode) -> u32 {
    ThemePalette::for_mode(mode).term_cursor
}

pub fn ansi_16_for(mode: ThemeMode) -> &'static [u32; 16] {
    match mode {
        ThemeMode::Dark => &DARK_ANSI_16,
        ThemeMode::Light => &LIGHT_ANSI_16,
    }
}

pub fn resolve_color_for_mode(
    color: Color,
    overrides: &Colors,
    is_bold: bool,
    is_dim: bool,
    mode: ThemeMode,
) -> Hsla {
    let base = match color {
        Color::Spec(Rgb { r, g, b }) => Rgba {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: 1.0,
        }
        .into(),
        Color::Named(named) => {
            if let Some(Rgb { r, g, b }) = overrides[named] {
                Rgba {
                    r: r as f32 / 255.0,
                    g: g as f32 / 255.0,
                    b: b as f32 / 255.0,
                    a: 1.0,
                }
                .into()
            } else {
                resolve_named(named, is_bold, mode)
            }
        }
        Color::Indexed(idx) => {
            if let Some(Rgb { r, g, b }) = overrides[idx as usize] {
                Rgba {
                    r: r as f32 / 255.0,
                    g: g as f32 / 255.0,
                    b: b as f32 / 255.0,
                    a: 1.0,
                }
                .into()
            } else {
                resolve_indexed(idx, mode)
            }
        }
    };

    if is_dim {
        Hsla {
            a: base.a * 0.62,
            ..base
        }
    } else {
        base
    }
}

pub fn resolve_cell_colors_for_mode(
    fg: Color,
    bg: Color,
    flags: Flags,
    overrides: &Colors,
    mode: ThemeMode,
) -> (Hsla, Hsla) {
    let is_bold = flags.contains(Flags::BOLD);
    let is_dim = flags.contains(Flags::DIM);
    let mut fg_hsla = resolve_color_for_mode(fg, overrides, is_bold, is_dim, mode);
    let mut bg_hsla = resolve_color_for_mode(bg, overrides, false, false, mode);

    if flags.contains(Flags::INVERSE) {
        std::mem::swap(&mut fg_hsla, &mut bg_hsla);
    }
    if flags.contains(Flags::HIDDEN) {
        fg_hsla = bg_hsla;
    }

    (fg_hsla, bg_hsla)
}

#[allow(dead_code)]
pub fn resolve_cell_colors(
    fg: Color,
    bg: Color,
    flags: Flags,
    overrides: &Colors,
) -> (Hsla, Hsla) {
    resolve_cell_colors_for_mode(fg, bg, flags, overrides, ThemeMode::Dark)
}

fn resolve_named(named: NamedColor, is_bold: bool, mode: ThemeMode) -> Hsla {
    let palette = ansi_16_for(mode);
    match named {
        NamedColor::Foreground => default_fg_for(mode),
        NamedColor::Background => default_bg_for(mode),
        NamedColor::Cursor => rgb(cursor_hex_for(mode)).into(),
        NamedColor::BrightForeground => rgb(ThemePalette::for_mode(mode).fg).into(),
        NamedColor::DimForeground => Hsla {
            a: 0.65,
            ..default_fg_for(mode)
        },
        NamedColor::Black => rgb(palette[if is_bold { 8 } else { 0 }]).into(),
        NamedColor::Red => rgb(palette[if is_bold { 9 } else { 1 }]).into(),
        NamedColor::Green => rgb(palette[if is_bold { 10 } else { 2 }]).into(),
        NamedColor::Yellow => rgb(palette[if is_bold { 11 } else { 3 }]).into(),
        NamedColor::Blue => rgb(palette[if is_bold { 12 } else { 4 }]).into(),
        NamedColor::Magenta => rgb(palette[if is_bold { 13 } else { 5 }]).into(),
        NamedColor::Cyan => rgb(palette[if is_bold { 14 } else { 6 }]).into(),
        NamedColor::White => rgb(palette[if is_bold { 15 } else { 7 }]).into(),
        NamedColor::BrightBlack => rgb(palette[8]).into(),
        NamedColor::BrightRed => rgb(palette[9]).into(),
        NamedColor::BrightGreen => rgb(palette[10]).into(),
        NamedColor::BrightYellow => rgb(palette[11]).into(),
        NamedColor::BrightBlue => rgb(palette[12]).into(),
        NamedColor::BrightMagenta => rgb(palette[13]).into(),
        NamedColor::BrightCyan => rgb(palette[14]).into(),
        NamedColor::BrightWhite => rgb(palette[15]).into(),
        NamedColor::DimBlack => dim_of(palette[0]),
        NamedColor::DimRed => dim_of(palette[1]),
        NamedColor::DimGreen => dim_of(palette[2]),
        NamedColor::DimYellow => dim_of(palette[3]),
        NamedColor::DimBlue => dim_of(palette[4]),
        NamedColor::DimMagenta => dim_of(palette[5]),
        NamedColor::DimCyan => dim_of(palette[6]),
        NamedColor::DimWhite => dim_of(palette[7]),
    }
}

fn dim_of(hex: u32) -> Hsla {
    let base: Hsla = rgb(hex).into();
    Hsla {
        a: base.a * 0.65,
        ..base
    }
}

fn resolve_indexed(idx: u8, mode: ThemeMode) -> Hsla {
    let palette = ansi_16_for(mode);
    match idx {
        0..=15 => rgb(palette[idx as usize]).into(),
        16..=231 => {
            let v = idx - 16;
            let r = v / 36;
            let g = (v / 6) % 6;
            let b = v % 6;
            let level = |c: u8| if c == 0 { 0.0 } else { (55 + 40 * c as u16) as f32 / 255.0 };
            Rgba {
                r: level(r),
                g: level(g),
                b: level(b),
                a: 1.0,
            }
            .into()
        }
        232..=255 => {
            let shade = (8 + 10 * (idx - 232) as u16) as f32 / 255.0;
            Rgba {
                r: shade,
                g: shade,
                b: shade,
                a: 1.0,
            }
            .into()
        }
    }
}
