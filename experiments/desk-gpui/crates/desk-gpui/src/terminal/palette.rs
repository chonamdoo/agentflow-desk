use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use gpui::{Hsla, Rgba, rgb};

pub const BG_HEX: u32 = 0x101318;
pub const FG_HEX: u32 = 0xe6ebf2;
pub const CURSOR_HEX: u32 = 0x67b8ff;

const ANSI_16: [u32; 16] = [
    0x1c2128, // Black
    0xf47067, // Red
    0x57ab5a, // Green
    0xc69026, // Yellow
    0x539bf5, // Blue
    0xb083f0, // Magenta
    0x39c5cf, // Cyan
    0xadbac7, // White
    0x636e7b, // Bright Black
    0xff938a, // Bright Red
    0x6bc46d, // Bright Green
    0xdaaa3f, // Bright Yellow
    0x6cb6ff, // Bright Blue
    0xdcbdfb, // Bright Magenta
    0x56d4dd, // Bright Cyan
    0xf0f6fc, // Bright White
];

pub fn default_bg() -> Hsla {
    rgb(BG_HEX).into()
}

pub fn default_fg() -> Hsla {
    rgb(FG_HEX).into()
}

pub fn resolve_color(color: Color, overrides: &Colors, is_bold: bool, is_dim: bool) -> Hsla {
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
                resolve_named(named, is_bold)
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
                resolve_indexed(idx)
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

pub fn resolve_cell_colors(
    fg: Color,
    bg: Color,
    flags: Flags,
    overrides: &Colors,
) -> (Hsla, Hsla) {
    let is_bold = flags.contains(Flags::BOLD);
    let is_dim = flags.contains(Flags::DIM);
    let mut fg_hsla = resolve_color(fg, overrides, is_bold, is_dim);
    let mut bg_hsla = resolve_color(bg, overrides, false, false);

    if flags.contains(Flags::INVERSE) {
        std::mem::swap(&mut fg_hsla, &mut bg_hsla);
    }
    if flags.contains(Flags::HIDDEN) {
        fg_hsla = bg_hsla;
    }

    (fg_hsla, bg_hsla)
}

fn resolve_named(named: NamedColor, is_bold: bool) -> Hsla {
    match named {
        NamedColor::Foreground => default_fg(),
        NamedColor::Background => default_bg(),
        NamedColor::Cursor => rgb(CURSOR_HEX).into(),
        NamedColor::BrightForeground => rgb(0xf0f6fc).into(),
        NamedColor::DimForeground => Hsla {
            a: 0.65,
            ..default_fg()
        },
        NamedColor::Black => rgb(ANSI_16[if is_bold { 8 } else { 0 }]).into(),
        NamedColor::Red => rgb(ANSI_16[if is_bold { 9 } else { 1 }]).into(),
        NamedColor::Green => rgb(ANSI_16[if is_bold { 10 } else { 2 }]).into(),
        NamedColor::Yellow => rgb(ANSI_16[if is_bold { 11 } else { 3 }]).into(),
        NamedColor::Blue => rgb(ANSI_16[if is_bold { 12 } else { 4 }]).into(),
        NamedColor::Magenta => rgb(ANSI_16[if is_bold { 13 } else { 5 }]).into(),
        NamedColor::Cyan => rgb(ANSI_16[if is_bold { 14 } else { 6 }]).into(),
        NamedColor::White => rgb(ANSI_16[if is_bold { 15 } else { 7 }]).into(),
        NamedColor::BrightBlack => rgb(ANSI_16[8]).into(),
        NamedColor::BrightRed => rgb(ANSI_16[9]).into(),
        NamedColor::BrightGreen => rgb(ANSI_16[10]).into(),
        NamedColor::BrightYellow => rgb(ANSI_16[11]).into(),
        NamedColor::BrightBlue => rgb(ANSI_16[12]).into(),
        NamedColor::BrightMagenta => rgb(ANSI_16[13]).into(),
        NamedColor::BrightCyan => rgb(ANSI_16[14]).into(),
        NamedColor::BrightWhite => rgb(ANSI_16[15]).into(),
        NamedColor::DimBlack => dim_of(ANSI_16[0]),
        NamedColor::DimRed => dim_of(ANSI_16[1]),
        NamedColor::DimGreen => dim_of(ANSI_16[2]),
        NamedColor::DimYellow => dim_of(ANSI_16[3]),
        NamedColor::DimBlue => dim_of(ANSI_16[4]),
        NamedColor::DimMagenta => dim_of(ANSI_16[5]),
        NamedColor::DimCyan => dim_of(ANSI_16[6]),
        NamedColor::DimWhite => dim_of(ANSI_16[7]),
    }
}

fn dim_of(hex: u32) -> Hsla {
    let base: Hsla = rgb(hex).into();
    Hsla {
        a: base.a * 0.65,
        ..base
    }
}

fn resolve_indexed(idx: u8) -> Hsla {
    match idx {
        0..=15 => rgb(ANSI_16[idx as usize]).into(),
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
