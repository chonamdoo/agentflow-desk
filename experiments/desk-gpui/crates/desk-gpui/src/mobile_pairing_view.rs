use crate::theme::{component_size, dim, opacity};
use crate::ui_components::{
    render_fill_column_compact, render_fill_column_wide, render_label_semibold_muted,
    render_raised_card_column, render_wrap_row_between_clamped, render_wrap_row_tight_clamped,
};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use desk_protocol::network::PairUriFields;
use desk_protocol::{
    MobilePairResponse, MobileScope, NetworkAddress, NetworkAddressKind, NetworkListeningMode,
    NetworkStatus, RemoteDevice, TailscalePairResponse, TailscaleServeState, TailscaleStatus,
    TailscaleVpnProbe, build_mobile_pair_deeplink,
};
use gpui::{
    Bounds, ClipboardItem, Context, FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement,
    IntoElement, KeyDownEvent, ParentElement, Pixels, Render, ScrollHandle, SharedString, Styled,
    Task, Window, canvas, div, fill, point, prelude::*, px, rgb, rgba, size,
};

use crate::icons::{IconName, icon_svg};
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemeMode, ThemePalette, danger_pill_colors,
    primary_action_style, radius, space, status_pill, type_scale,
};
use crate::ui_components::{
    format_remote_device_name, render_block_scroll_viewport, render_device_scope_pill,
};

const QR_QUIET_MODULES: usize = 4;
const ISSUANCE_QR_SIZE_PX: f32 = dim::legacy::D168;
const EXPIRY_TICK_INTERVAL: Duration = Duration::from_secs(1);
const PENDING_REFRESH_EVERY_TICKS: u32 = 5;
const ISSUED_PAIR_SCOPE: MobileScope = MobileScope::MobileStandard;
const ISSUANCE_READY_BANNER: &str = "휴대폰 연결 QR을 발급했습니다. 제한 시간 안에 Nara로 스캔하고, 휴대폰에 나온 코드가 대조 코드와 같은지 확인하세요.";
const ISSUANCE_EXPIRED_NOTICE: &str =
    "QR 유효 시간이 지났습니다. 'QR 다시 발급'을 눌러 새 QR을 만들어 주세요.";

/// Error returned when encoding a payload into a QR matrix fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QrEncodeError {
    EmptyPayload,
    PayloadTooLarge(usize),
}

impl std::fmt::Display for QrEncodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyPayload => write!(f, "QR payload must not be empty"),
            Self::PayloadTooLarge(len) => {
                write!(f, "QR payload of {len} bytes exceeds version 20 capacity")
            }
        }
    }
}

impl std::error::Error for QrEncodeError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QrEccLevel {
    M,
    L,
}

impl QrEccLevel {
    fn format_bits(self) -> u16 {
        match self {
            Self::L => 0b01,
            Self::M => 0b00,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct VersionSpec {
    version: usize,
    level: QrEccLevel,
    total_codewords: usize,
    ec_per_block: usize,
    g1_blocks: usize,
    g1_data: usize,
    g2_blocks: usize,
    g2_data: usize,
}

impl VersionSpec {
    const fn total_data_codewords(self) -> usize {
        self.g1_blocks * self.g1_data + self.g2_blocks * self.g2_data
    }

    const fn char_count_bits(self) -> usize {
        if self.version <= 9 { 8 } else { 16 }
    }
}

const VERSION_SPECS_M: [VersionSpec; 20] = [
    VersionSpec {
        version: 1,
        level: QrEccLevel::M,
        total_codewords: 26,
        ec_per_block: 10,
        g1_blocks: 1,
        g1_data: 16,
        g2_blocks: 0,
        g2_data: 0,
    },
    VersionSpec {
        version: 2,
        level: QrEccLevel::M,
        total_codewords: 44,
        ec_per_block: 16,
        g1_blocks: 1,
        g1_data: 28,
        g2_blocks: 0,
        g2_data: 0,
    },
    VersionSpec {
        version: 3,
        level: QrEccLevel::M,
        total_codewords: 70,
        ec_per_block: 26,
        g1_blocks: 1,
        g1_data: 44,
        g2_blocks: 0,
        g2_data: 0,
    },
    VersionSpec {
        version: 4,
        level: QrEccLevel::M,
        total_codewords: 100,
        ec_per_block: 18,
        g1_blocks: 2,
        g1_data: 32,
        g2_blocks: 0,
        g2_data: 0,
    },
    VersionSpec {
        version: 5,
        level: QrEccLevel::M,
        total_codewords: 134,
        ec_per_block: 24,
        g1_blocks: 2,
        g1_data: 43,
        g2_blocks: 0,
        g2_data: 0,
    },
    VersionSpec {
        version: 6,
        level: QrEccLevel::M,
        total_codewords: 172,
        ec_per_block: 16,
        g1_blocks: 4,
        g1_data: 27,
        g2_blocks: 0,
        g2_data: 0,
    },
    VersionSpec {
        version: 7,
        level: QrEccLevel::M,
        total_codewords: 196,
        ec_per_block: 18,
        g1_blocks: 4,
        g1_data: 31,
        g2_blocks: 0,
        g2_data: 0,
    },
    VersionSpec {
        version: 8,
        level: QrEccLevel::M,
        total_codewords: 242,
        ec_per_block: 22,
        g1_blocks: 2,
        g1_data: 38,
        g2_blocks: 2,
        g2_data: 39,
    },
    VersionSpec {
        version: 9,
        level: QrEccLevel::M,
        total_codewords: 292,
        ec_per_block: 22,
        g1_blocks: 3,
        g1_data: 36,
        g2_blocks: 2,
        g2_data: 37,
    },
    VersionSpec {
        version: 10,
        level: QrEccLevel::M,
        total_codewords: 346,
        ec_per_block: 26,
        g1_blocks: 4,
        g1_data: 43,
        g2_blocks: 1,
        g2_data: 44,
    },
    VersionSpec {
        version: 11,
        level: QrEccLevel::M,
        total_codewords: 404,
        ec_per_block: 30,
        g1_blocks: 1,
        g1_data: 50,
        g2_blocks: 4,
        g2_data: 51,
    },
    VersionSpec {
        version: 12,
        level: QrEccLevel::M,
        total_codewords: 466,
        ec_per_block: 22,
        g1_blocks: 6,
        g1_data: 36,
        g2_blocks: 2,
        g2_data: 37,
    },
    VersionSpec {
        version: 13,
        level: QrEccLevel::M,
        total_codewords: 532,
        ec_per_block: 22,
        g1_blocks: 8,
        g1_data: 37,
        g2_blocks: 1,
        g2_data: 38,
    },
    VersionSpec {
        version: 14,
        level: QrEccLevel::M,
        total_codewords: 581,
        ec_per_block: 24,
        g1_blocks: 4,
        g1_data: 40,
        g2_blocks: 5,
        g2_data: 41,
    },
    VersionSpec {
        version: 15,
        level: QrEccLevel::M,
        total_codewords: 655,
        ec_per_block: 24,
        g1_blocks: 5,
        g1_data: 41,
        g2_blocks: 5,
        g2_data: 42,
    },
    VersionSpec {
        version: 16,
        level: QrEccLevel::M,
        total_codewords: 733,
        ec_per_block: 28,
        g1_blocks: 7,
        g1_data: 45,
        g2_blocks: 3,
        g2_data: 46,
    },
    VersionSpec {
        version: 17,
        level: QrEccLevel::M,
        total_codewords: 815,
        ec_per_block: 28,
        g1_blocks: 10,
        g1_data: 46,
        g2_blocks: 1,
        g2_data: 47,
    },
    VersionSpec {
        version: 18,
        level: QrEccLevel::M,
        total_codewords: 901,
        ec_per_block: 26,
        g1_blocks: 9,
        g1_data: 43,
        g2_blocks: 4,
        g2_data: 44,
    },
    VersionSpec {
        version: 19,
        level: QrEccLevel::M,
        total_codewords: 991,
        ec_per_block: 26,
        g1_blocks: 3,
        g1_data: 44,
        g2_blocks: 11,
        g2_data: 45,
    },
    VersionSpec {
        version: 20,
        level: QrEccLevel::M,
        total_codewords: 1085,
        ec_per_block: 26,
        g1_blocks: 3,
        g1_data: 41,
        g2_blocks: 13,
        g2_data: 42,
    },
];

const VERSION_SPECS_L_HIGH: [VersionSpec; 5] = [
    VersionSpec {
        version: 16,
        level: QrEccLevel::L,
        total_codewords: 733,
        ec_per_block: 24,
        g1_blocks: 5,
        g1_data: 98,
        g2_blocks: 1,
        g2_data: 99,
    },
    VersionSpec {
        version: 17,
        level: QrEccLevel::L,
        total_codewords: 815,
        ec_per_block: 28,
        g1_blocks: 1,
        g1_data: 107,
        g2_blocks: 5,
        g2_data: 108,
    },
    VersionSpec {
        version: 18,
        level: QrEccLevel::L,
        total_codewords: 901,
        ec_per_block: 30,
        g1_blocks: 5,
        g1_data: 120,
        g2_blocks: 1,
        g2_data: 121,
    },
    VersionSpec {
        version: 19,
        level: QrEccLevel::L,
        total_codewords: 991,
        ec_per_block: 28,
        g1_blocks: 3,
        g1_data: 113,
        g2_blocks: 4,
        g2_data: 114,
    },
    VersionSpec {
        version: 20,
        level: QrEccLevel::L,
        total_codewords: 1085,
        ec_per_block: 28,
        g1_blocks: 3,
        g1_data: 107,
        g2_blocks: 5,
        g2_data: 108,
    },
];

fn alignment_centers(version: usize) -> &'static [usize] {
    match version {
        1 => &[],
        2 => &[6, 18],
        3 => &[6, 22],
        4 => &[6, 26],
        5 => &[6, 30],
        6 => &[6, 34],
        7 => &[6, 22, 38],
        8 => &[6, 24, 42],
        9 => &[6, 26, 46],
        10 => &[6, 28, 50],
        11 => &[6, 30, 54],
        12 => &[6, 32, 58],
        13 => &[6, 34, 62],
        14 => &[6, 26, 46, 66],
        15 => &[6, 26, 48, 70],
        16 => &[6, 26, 50, 74],
        17 => &[6, 30, 54, 78],
        18 => &[6, 30, 56, 82],
        19 => &[6, 30, 58, 86],
        20 => &[6, 34, 62, 90],
        _ => &[],
    }
}

fn select_version_spec(payload_len: usize) -> Result<VersionSpec, QrEncodeError> {
    if payload_len == 0 {
        return Err(QrEncodeError::EmptyPayload);
    }
    for spec in VERSION_SPECS_M {
        let header_bits = 4 + spec.char_count_bits();
        let required_bits = header_bits + payload_len * 8;
        if required_bits <= spec.total_data_codewords() * 8 {
            return Ok(spec);
        }
    }
    for spec in VERSION_SPECS_L_HIGH {
        let header_bits = 4 + spec.char_count_bits();
        let required_bits = header_bits + payload_len * 8;
        if required_bits <= spec.total_data_codewords() * 8 {
            return Ok(spec);
        }
    }
    Err(QrEncodeError::PayloadTooLarge(payload_len))
}

struct GfTables {
    exp: [u8; 512],
    log: [u8; 256],
}

const fn build_gf_tables() -> GfTables {
    let mut exp = [0u8; 512];
    let mut log = [0u8; 256];
    let mut x: u16 = 1;
    let mut i = 0;
    while i < 255 {
        exp[i] = x as u8;
        exp[i + 255] = x as u8;
        log[x as usize] = i as u8;
        x <<= 1;
        if x & 0x100 != 0 {
            x ^= 0x11d;
        }
        i += 1;
    }
    exp[510] = exp[0];
    exp[511] = exp[1];
    GfTables { exp, log }
}

const GF: GfTables = build_gf_tables();

fn gf_mul(a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 {
        return 0;
    }
    let idx = usize::from(GF.log[usize::from(a)]) + usize::from(GF.log[usize::from(b)]);
    GF.exp[idx]
}

fn rs_generator_poly(degree: usize) -> Vec<u8> {
    let mut poly = vec![1u8];
    for &root in &GF.exp[..degree] {
        let mut next = vec![0u8; poly.len() + 1];
        for (j, &coef) in poly.iter().enumerate() {
            next[j] ^= coef;
            next[j + 1] ^= gf_mul(coef, root);
        }
        poly = next;
    }
    poly
}

fn rs_compute_ecc(data: &[u8], ec_len: usize) -> Vec<u8> {
    let poly = rs_generator_poly(ec_len);
    let mut rem = vec![0u8; ec_len];
    for &byte in data {
        let factor = byte ^ rem[0];
        rem.copy_within(1.., 0);
        rem[ec_len - 1] = 0;
        for (i, &g_coef) in poly[1..].iter().enumerate() {
            rem[i] ^= gf_mul(g_coef, factor);
        }
    }
    rem
}

struct BitWriter {
    bytes: Vec<u8>,
    bit_len: usize,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            bytes: Vec::new(),
            bit_len: 0,
        }
    }

    fn push_bits(&mut self, value: usize, count: usize) {
        for shift in (0..count).rev() {
            let bit = (value >> shift) & 1;
            let byte_idx = self.bit_len / 8;
            if byte_idx == self.bytes.len() {
                self.bytes.push(0);
            }
            if bit != 0 {
                let bit_in_byte = 7 - (self.bit_len % 8);
                self.bytes[byte_idx] |= 1 << bit_in_byte;
            }
            self.bit_len += 1;
        }
    }
}

fn encode_data_codewords(payload: &[u8], spec: VersionSpec) -> Vec<u8> {
    let total_data = spec.total_data_codewords();
    let total_bits = total_data * 8;
    let mut writer = BitWriter::new();
    writer.push_bits(0b0100, 4);
    writer.push_bits(payload.len(), spec.char_count_bits());
    for &b in payload {
        writer.push_bits(usize::from(b), 8);
    }
    let terminator_bits = (total_bits - writer.bit_len).min(4);
    if terminator_bits > 0 {
        writer.push_bits(0, terminator_bits);
    }
    let rem_bits = writer.bit_len % 8;
    if rem_bits != 0 {
        writer.push_bits(0, 8 - rem_bits);
    }
    let mut pad_idx = 0usize;
    while writer.bytes.len() < total_data {
        let pad = if pad_idx.is_multiple_of(2) {
            0xEC
        } else {
            0x11
        };
        writer.bytes.push(pad);
        pad_idx += 1;
    }
    writer.bytes
}

fn interleave_codewords(data: &[u8], spec: VersionSpec) -> Vec<u8> {
    let total_blocks = spec.g1_blocks + spec.g2_blocks;
    let mut data_blocks: Vec<&[u8]> = Vec::with_capacity(total_blocks);
    let mut ec_blocks: Vec<Vec<u8>> = Vec::with_capacity(total_blocks);
    let mut offset = 0usize;
    for _ in 0..spec.g1_blocks {
        let slice = &data[offset..offset + spec.g1_data];
        ec_blocks.push(rs_compute_ecc(slice, spec.ec_per_block));
        data_blocks.push(slice);
        offset += spec.g1_data;
    }
    for _ in 0..spec.g2_blocks {
        let slice = &data[offset..offset + spec.g2_data];
        ec_blocks.push(rs_compute_ecc(slice, spec.ec_per_block));
        data_blocks.push(slice);
        offset += spec.g2_data;
    }

    let max_data_len = spec.g1_data.max(spec.g2_data);
    let mut out = Vec::with_capacity(spec.total_codewords);
    for col in 0..max_data_len {
        for block in &data_blocks {
            if col < block.len() {
                out.push(block[col]);
            }
        }
    }
    for col in 0..spec.ec_per_block {
        for ec in &ec_blocks {
            out.push(ec[col]);
        }
    }
    out
}

/// Square QR matrix where `modules[r * size + c]` is `true` for dark modules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrMatrix {
    pub size: usize,
    pub version: usize,
    pub modules: Vec<bool>,
}

impl QrMatrix {
    /// Returns whether the module at `(row, col)` is dark.
    pub fn get(&self, row: usize, col: usize) -> bool {
        if row >= self.size || col >= self.size {
            return false;
        }
        self.modules[row * self.size + col]
    }
}

struct QrCanvas {
    size: usize,
    modules: Vec<bool>,
    is_function: Vec<bool>,
}

impl QrCanvas {
    fn new(version: usize) -> Self {
        let size = version * 4 + 17;
        Self {
            size,
            modules: vec![false; size * size],
            is_function: vec![false; size * size],
        }
    }

    fn set_func(&mut self, r: usize, c: usize, dark: bool) {
        let idx = r * self.size + c;
        self.modules[idx] = dark;
        self.is_function[idx] = true;
    }

    fn draw_finder(&mut self, top: usize, left: usize) {
        for dr in -1_isize..=7 {
            for dc in -1_isize..=7 {
                let rr = top as isize + dr;
                let cc = left as isize + dc;
                if rr < 0 || cc < 0 || rr >= self.size as isize || cc >= self.size as isize {
                    continue;
                }
                let dark = (0..=6).contains(&dr)
                    && (0..=6).contains(&dc)
                    && (dr == 0
                        || dr == 6
                        || dc == 0
                        || dc == 6
                        || ((2..=4).contains(&dr) && (2..=4).contains(&dc)));
                self.set_func(rr as usize, cc as usize, dark);
            }
        }
    }

    fn draw_alignment(&mut self, center_r: usize, center_c: usize) {
        for dr in -2_isize..=2 {
            for dc in -2_isize..=2 {
                let r = (center_r as isize + dr) as usize;
                let c = (center_c as isize + dc) as usize;
                let dark = dr.abs().max(dc.abs()) != 1;
                self.set_func(r, c, dark);
            }
        }
    }

    fn place_function_patterns(&mut self, version: usize) {
        let n = self.size;
        self.draw_finder(0, 0);
        self.draw_finder(0, n - 7);
        self.draw_finder(n - 7, 0);

        for i in 8..n - 8 {
            let dark = i % 2 == 0;
            self.set_func(6, i, dark);
            self.set_func(i, 6, dark);
        }

        let centers = alignment_centers(version);
        for &r in centers {
            for &c in centers {
                let near_top_left = r <= 8 && c <= 8;
                let near_top_right = r <= 8 && c >= n - 9;
                let near_bottom_left = r >= n - 9 && c <= 8;
                if !(near_top_left || near_top_right || near_bottom_left) {
                    self.draw_alignment(r, c);
                }
            }
        }

        self.set_func(4 * version + 9, 8, true);

        for i in 0..=8 {
            if i != 6 {
                self.set_func(8, i, false);
                self.set_func(i, 8, false);
            }
        }
        for i in 0..7 {
            self.set_func(n - 1 - i, 8, false);
        }
        for i in 0..8 {
            self.set_func(8, n - 8 + i, false);
        }

        if version >= 7 {
            let bits = version_info_bits(version);
            for i in 0..18 {
                let dark = ((bits >> i) & 1) != 0;
                let a = i / 3;
                let b = i % 3;
                self.set_func(a, n - 11 + b, dark);
                self.set_func(n - 11 + b, a, dark);
            }
        }
    }

    fn place_data_bits(&mut self, codewords: &[u8]) {
        let n = self.size;
        let total_bits = codewords.len() * 8;
        let mut bit_idx = 0usize;
        let mut right = (n as isize) - 1;
        let mut upward = true;

        while right >= 1 {
            if right == 6 {
                right -= 1;
            }
            for step in 0..n {
                let row = if upward { n - 1 - step } else { step };
                for dx in 0..2 {
                    let col = (right - dx) as usize;
                    let idx = row * n + col;
                    if !self.is_function[idx] {
                        let bit = if bit_idx < total_bits {
                            let byte = codewords[bit_idx / 8];
                            let shift = 7 - (bit_idx % 8);
                            ((byte >> shift) & 1) != 0
                        } else {
                            false
                        };
                        self.modules[idx] = bit;
                        bit_idx += 1;
                    }
                }
            }
            upward = !upward;
            right -= 2;
        }
    }
}

fn mask_condition(mask_id: u8, r: usize, c: usize) -> bool {
    match mask_id {
        0 => (r + c).is_multiple_of(2),
        1 => r.is_multiple_of(2),
        2 => c.is_multiple_of(3),
        3 => (r + c).is_multiple_of(3),
        4 => ((r / 2) + (c / 3)).is_multiple_of(2),
        5 => (r * c).is_multiple_of(2) && (r * c).is_multiple_of(3),
        6 => ((r * c) % 2 + (r * c) % 3).is_multiple_of(2),
        7 => ((r + c) % 2 + (r * c) % 3).is_multiple_of(2),
        _ => false,
    }
}

fn format_info_bits(ecc_level: QrEccLevel, mask_id: u8) -> u16 {
    let data = (ecc_level.format_bits() << 3) | u16::from(mask_id & 0x07);
    let mut rem = data << 10;
    for shift in (0..=4).rev() {
        if (rem >> (shift + 10)) & 1 != 0 {
            rem ^= 0x537 << shift;
        }
    }
    ((data << 10) | rem) ^ 0x5412
}

fn version_info_bits(version: usize) -> u32 {
    let data = version as u32;
    let mut rem = data << 12;
    for shift in (0..=5).rev() {
        if (rem >> (shift + 12)) & 1 != 0 {
            rem ^= 0x1F25 << shift;
        }
    }
    (data << 12) | rem
}

fn write_format_bits(modules: &mut [bool], n: usize, ecc_level: QrEccLevel, mask_id: u8) {
    let bits = format_info_bits(ecc_level, mask_id);
    for i in 0..=5 {
        let dark = ((bits >> (14 - i)) & 1) != 0;
        modules[8 * n + i] = dark;
    }
    modules[8 * n + 7] = ((bits >> 8) & 1) != 0;
    modules[8 * n + 8] = ((bits >> 7) & 1) != 0;
    modules[7 * n + 8] = ((bits >> 6) & 1) != 0;
    for i in 0..=5 {
        let dark = ((bits >> i) & 1) != 0;
        modules[i * n + 8] = dark;
    }
    for i in 0..7 {
        let dark = ((bits >> (14 - i)) & 1) != 0;
        modules[(n - 1 - i) * n + 8] = dark;
    }
    for i in 0..8 {
        let dark = ((bits >> (7 - i)) & 1) != 0;
        modules[8 * n + (n - 8 + i)] = dark;
    }
}

fn penalty_score(modules: &[bool], n: usize) -> usize {
    let mut score = 0usize;
    let mut dark_count = 0usize;

    for r in 0..n {
        let mut run_color = modules[r * n];
        let mut run_len = 0usize;
        for c in 0..n {
            let cur = modules[r * n + c];
            if cur {
                dark_count += 1;
            }
            if cur == run_color {
                run_len += 1;
            } else {
                if run_len >= 5 {
                    score += run_len - 2;
                }
                run_color = cur;
                run_len = 1;
            }
        }
        if run_len >= 5 {
            score += run_len - 2;
        }
    }

    for c in 0..n {
        let mut run_color = modules[c];
        let mut run_len = 0usize;
        for r in 0..n {
            let cur = modules[r * n + c];
            if cur == run_color {
                run_len += 1;
            } else {
                if run_len >= 5 {
                    score += run_len - 2;
                }
                run_color = cur;
                run_len = 1;
            }
        }
        if run_len >= 5 {
            score += run_len - 2;
        }
    }

    for r in 0..n.saturating_sub(1) {
        for c in 0..n.saturating_sub(1) {
            let tl = modules[r * n + c];
            if tl == modules[r * n + c + 1]
                && tl == modules[(r + 1) * n + c]
                && tl == modules[(r + 1) * n + c + 1]
            {
                score += 3;
            }
        }
    }

    let check_pattern = |line: &[bool]| -> usize {
        let mut hits = 0usize;
        for w in line.windows(11) {
            let p1 = [
                true, false, true, true, true, false, true, false, false, false, false,
            ];
            let p2 = [
                false, false, false, false, true, false, true, true, true, false, true,
            ];
            if w == p1 || w == p2 {
                hits += 40;
            }
        }
        hits
    };
    for r in 0..n {
        score += check_pattern(&modules[r * n..(r + 1) * n]);
    }
    let mut col_buf = vec![false; n];
    for c in 0..n {
        for r in 0..n {
            col_buf[r] = modules[r * n + c];
        }
        score += check_pattern(&col_buf);
    }

    let total = n * n;
    let percent_x2 = (dark_count * 200) / total;
    let diff = percent_x2.abs_diff(100);
    score += (diff / 10) * 10;
    score
}

/// Encodes arbitrary UTF-8 or binary bytes into a standard ISO/IEC 18004 Byte-mode QR matrix.
pub fn encode_byte_qr(payload: &[u8]) -> Result<QrMatrix, QrEncodeError> {
    let spec = select_version_spec(payload.len())?;
    let data = encode_data_codewords(payload, spec);
    let codewords = interleave_codewords(&data, spec);

    let mut canvas = QrCanvas::new(spec.version);
    canvas.place_function_patterns(spec.version);
    canvas.place_data_bits(&codewords);

    let mut best_modules = Vec::new();
    let mut best_score = usize::MAX;
    for mask_id in 0..8u8 {
        let n = canvas.size;
        let mut masked = canvas.modules.clone();
        for r in 0..n {
            for c in 0..n {
                let idx = r * n + c;
                if !canvas.is_function[idx] && mask_condition(mask_id, r, c) {
                    masked[idx] = !masked[idx];
                }
            }
        }
        write_format_bits(&mut masked, n, spec.level, mask_id);
        let score = penalty_score(&masked, n);
        if score < best_score {
            best_score = score;
            best_modules = masked;
        }
    }

    Ok(QrMatrix {
        size: canvas.size,
        version: spec.version,
        modules: best_modules,
    })
}

/// Renders a QR matrix into a square GPUI canvas with a 4-module quiet zone using `ThemePalette` tokens.
pub fn render_qr_canvas(
    matrix: &QrMatrix,
    size_px: f32,
    palette: &'static ThemePalette,
) -> impl IntoElement {
    let qr = matrix.clone();
    let (light_hex, dark_hex) = match palette.mode {
        ThemeMode::Dark => (palette.fg, palette.bg),
        ThemeMode::Light => (palette.s1, palette.fg),
    };
    let light_color = rgb(light_hex);
    let dark_color = rgb(dark_hex);
    let border_color = rgba(palette.line2);

    div()
        .w(px(size_px))
        .h(px(size_px))
        .flex_shrink_0()
        .rounded(px(radius::LG))
        .bg(light_color)
        .border_1()
        .border_color(border_color)
        .overflow_hidden()
        .child(
            canvas(
                move |_, _, _| {},
                move |bounds: Bounds<gpui::Pixels>, _, window: &mut Window, _| {
                    window.paint_quad(fill(bounds, light_color));
                    let total_modules = (qr.size + QR_QUIET_MODULES * 2) as f32;
                    let side = bounds.size.width.min(bounds.size.height);
                    let pitch = side / total_modules;
                    let origin_x = bounds.left() + (bounds.size.width - side) / 2.0;
                    let origin_y = bounds.top() + (bounds.size.height - side) / 2.0;

                    for row in 0..qr.size {
                        let mut col = 0usize;
                        while col < qr.size {
                            if !qr.get(row, col) {
                                col += 1;
                                continue;
                            }
                            let run_start = col;
                            while col < qr.size && qr.get(row, col) {
                                col += 1;
                            }
                            let x = origin_x + pitch * ((run_start + QR_QUIET_MODULES) as f32);
                            let y = origin_y + pitch * ((row + QR_QUIET_MODULES) as f32);
                            let w = pitch * ((col - run_start) as f32);
                            let quad_bounds = Bounds::new(point(x, y), size(w, pitch));
                            window.paint_quad(fill(quad_bounds, dark_color));
                        }
                    }
                },
            )
            .size_full(),
        )
}

/// Returns current UNIX epoch seconds.
pub fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Parses an RFC 3339 timestamp string (UTC `Z` or `±HH:MM`) into UNIX epoch seconds.
pub fn parse_rfc3339_unix_secs(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.len() < 19 {
        return None;
    }
    let bytes = s.as_bytes();
    if bytes.get(4) != Some(&b'-')
        || bytes.get(7) != Some(&b'-')
        || !matches!(bytes.get(10), Some(b'T' | b't' | b' '))
        || bytes.get(13) != Some(&b':')
        || bytes.get(16) != Some(&b':')
    {
        return None;
    }
    let year: i64 = s.get(0..4)?.parse().ok()?;
    let month: i64 = s.get(5..7)?.parse().ok()?;
    let day: i64 = s.get(8..10)?.parse().ok()?;
    let hour: i64 = s.get(11..13)?.parse().ok()?;
    let minute: i64 = s.get(14..16)?.parse().ok()?;
    let second: i64 = s.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=60).contains(&second)
    {
        return None;
    }

    let rest = s.get(19..)?;
    let tz_start = rest.find(['Z', 'z', '+', '-'])?;
    let tz = &rest[tz_start..];
    let offset_secs: i64 = if tz.eq_ignore_ascii_case("z") {
        0
    } else {
        let sign = if tz.starts_with('-') { -1 } else { 1 };
        let digits = tz.get(1..)?;
        let (hh_str, mm_str) = if let Some((h, m)) = digits.split_once(':') {
            (h, m)
        } else if digits.len() >= 4 {
            (&digits[..2], &digits[2..4])
        } else {
            return None;
        };
        let off_h: i64 = hh_str.parse().ok()?;
        let off_m: i64 = mm_str.parse().ok()?;
        sign * (off_h * 3600 + off_m * 60)
    };

    let days = days_from_civil(year, month, day);
    Some(days * 86_400 + hour * 3600 + minute * 60 + second - offset_secs)
}

/// Formats remaining pairing TTL in Korean from an `expiresAt` UNIX epoch second.
pub fn format_remaining_ttl_ko(expires_at_secs: Option<i64>, now_secs: i64) -> String {
    let Some(exp_secs) = expires_at_secs else {
        return "유효 시간 확인 불가".to_string();
    };
    let remaining = exp_secs - now_secs;
    if remaining <= 0 {
        return "만료됨 · 새 QR을 발급하세요".to_string();
    }
    let mins = remaining / 60;
    let secs = remaining % 60;
    if mins > 0 {
        format!("남은 유효 시간 {mins}분 {secs:02}초")
    } else {
        format!("남은 유효 시간 {secs}초")
    }
}

/// Formats a past timestamp relative to `now_secs` in concise Korean.
pub fn format_relative_time_ko(ts: &str, now_secs: i64) -> String {
    let Some(secs) = parse_rfc3339_unix_secs(ts) else {
        return if ts.trim().is_empty() {
            "기록 없음".to_string()
        } else {
            ts.trim().to_string()
        };
    };
    let delta = (now_secs - secs).max(0);
    if delta < 60 {
        "방금 전".to_string()
    } else if delta < 3600 {
        format!("{}분 전", delta / 60)
    } else if delta < 86_400 {
        format!("{}시간 전", delta / 3600)
    } else {
        format!("{}일 전", delta / 86_400)
    }
}

/// Derives a readable device label from a raw browser user-agent or device label.
pub fn parse_device_display_name(raw: &str) -> String {
    format_remote_device_name(raw, crate::ui_components::nara::NaraDisplayLang::Ko)
}

/// Returns whether a base URL targets a loopback host that phones cannot reach directly.
pub fn is_loopback_base_url(raw: &str) -> bool {
    let trimmed = raw.trim().to_ascii_lowercase();
    let without_scheme = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .unwrap_or(trimmed.as_str());
    let authority = without_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let host = if authority.starts_with('[') {
        authority
            .find(']')
            .map(|end| &authority[..=end])
            .unwrap_or(authority)
    } else if authority.matches(':').count() == 1 {
        authority.split(':').next().unwrap_or(authority)
    } else {
        authority
    };
    matches!(host, "127.0.0.1" | "localhost" | "[::1]" | "::1")
}

fn should_accept_request_gen(active_gen: u64, response_gen: u64) -> bool {
    response_gen == 0 || response_gen == active_gen
}

/// Server endpoint that produced the active pairing issuance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssuanceSource {
    Local,
    Tailscale,
}

/// Scannable pairing issuance whose QR payload and copied link are the same server-issued URI.
#[derive(Clone, PartialEq, Eq)]
pub struct ScannableIssuance {
    pub source: IssuanceSource,
    pub pair_uri: String,
    pub code: String,
    pub host: String,
    pub scope: MobileScope,
    pub expires_at_secs: Option<i64>,
    pub verification_code: String,
    pub qr: QrMatrix,
}

impl std::fmt::Debug for ScannableIssuance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScannableIssuance")
            .field("source", &self.source)
            .field("pair_uri", &"[REDACTED]")
            .field("code", &"[REDACTED]")
            .field("host", &self.host)
            .field("scope", &self.scope)
            .field("expires_at_secs", &self.expires_at_secs)
            .field("verification_code", &self.verification_code)
            .finish()
    }
}

impl ScannableIssuance {
    /// Returns whether the issuance `expiresAt` has elapsed at `now_secs`.
    pub fn is_expired(&self, now_secs: i64) -> bool {
        self.expires_at_secs.is_some_and(|exp| exp <= now_secs)
    }
}

/// The single active pairing issuance shown in the modal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingIssuance {
    Scannable(ScannableIssuance),
    LoopbackOnly(MobilePairResponse),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum IssuanceBuildError {
    MissingPairUri,
    Qr(QrEncodeError),
}

impl IssuanceBuildError {
    fn message_ko(&self) -> String {
        match self {
            Self::MissingPairUri => {
                "서버가 연결 링크를 보내지 않았습니다. Nara 서버를 최신 버전으로 업데이트한 뒤 QR을 다시 발급해 주세요."
                    .to_string()
            }
            Self::Qr(err) => format!("QR 코드 생성 실패: {err}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IssuanceCopyTarget {
    Link,
    ManualCode,
}

fn build_scannable_issuance(
    source: IssuanceSource,
    pair_uri: &str,
    expires_at: &str,
    server_verification_code: Option<&str>,
) -> Result<ScannableIssuance, IssuanceBuildError> {
    let canonical_uri = pair_uri.trim();
    let fields = PairUriFields::parse(canonical_uri).ok_or(IssuanceBuildError::MissingPairUri)?;
    let qr = encode_byte_qr(canonical_uri.as_bytes()).map_err(IssuanceBuildError::Qr)?;
    let expires_at_secs = parse_rfc3339_unix_secs(expires_at)
        .or_else(|| fields.expires_at_ms.map(|ms| ms.div_euclid(1000)));
    Ok(ScannableIssuance {
        source,
        pair_uri: canonical_uri.to_string(),
        code: fields.code.trim().to_string(),
        host: fields.host.trim().to_string(),
        scope: fields.mobile_scope(),
        expires_at_secs,
        verification_code: fields.resolve_verification_code(server_verification_code),
        qr,
    })
}

fn issuance_from_mobile_pair(
    pair: MobilePairResponse,
    tailscale_enabled: bool,
) -> Result<PairingIssuance, IssuanceBuildError> {
    let is_loopback = pair
        .loopback_only
        .unwrap_or_else(|| is_loopback_base_url(&pair.recommended_base_url));
    if is_loopback && !tailscale_enabled {
        return Ok(PairingIssuance::LoopbackOnly(pair));
    }
    build_scannable_issuance(
        IssuanceSource::Local,
        &pair.pair_uri,
        &pair.expires_at,
        pair.verification_code.as_deref(),
    )
    .map(PairingIssuance::Scannable)
}

fn issuance_from_tailscale_pair(
    pair: &TailscalePairResponse,
) -> Result<PairingIssuance, IssuanceBuildError> {
    let pair_uri = build_mobile_pair_deeplink(pair).ok_or(IssuanceBuildError::MissingPairUri)?;
    build_scannable_issuance(
        IssuanceSource::Tailscale,
        &pair_uri,
        &pair.expires_at,
        pair.verification_code.as_deref(),
    )
    .map(PairingIssuance::Scannable)
}

fn copyable_issuance_text(
    issuance: Option<&PairingIssuance>,
    target: IssuanceCopyTarget,
    now_secs: i64,
) -> Option<String> {
    let Some(PairingIssuance::Scannable(active)) = issuance else {
        return None;
    };
    if active.is_expired(now_secs) {
        return None;
    }
    Some(match target {
        IssuanceCopyTarget::Link => active.pair_uri.clone(),
        IssuanceCopyTarget::ManualCode => active.code.clone(),
    })
}

fn phone_connection_confirmed(status: Option<&TailscaleStatus>) -> bool {
    status.is_some_and(|s| {
        s.enabled && (s.state == TailscaleServeState::PairedActive || s.paired_device_count > 0)
    })
}

fn tailscale_probe_badge_spec(
    ts_serve_ready: bool,
    phone_confirmed: bool,
    probe: &TailscaleVpnProbe,
) -> (&'static str, StatusTone) {
    if ts_serve_ready && phone_confirmed {
        ("휴대폰 연결 확인됨", StatusTone::Done)
    } else if ts_serve_ready {
        ("Mac에서 Tailscale Serve 실행 중", StatusTone::Running)
    } else if probe.connected && probe.https_serve_enabled {
        ("HTTPS 사용 가능", StatusTone::Idle)
    } else if probe.connected {
        ("VPN 연결됨", StatusTone::Idle)
    } else {
        ("연결 안 됨", StatusTone::Idle)
    }
}

fn tailscale_probe_summary_ko(probe: &TailscaleVpnProbe) -> (String, Option<&'static str>) {
    if probe.connected {
        let tailnet = probe
            .tailnet_name
            .as_deref()
            .map(|n| format!(" ({n})"))
            .unwrap_or_default();
        let label = format!(
            "Mac이 Tailscale에 연결됨{tailnet} · 다른 기기 {}/{}대 온라인",
            probe.online_peer_count, probe.peer_count
        );
        let hint = if probe.peer_count == 0 {
            Some(
                "이 tailnet에 다른 기기가 없습니다. 휴대폰에 Tailscale을 설치하고 Mac과 같은 계정으로 로그인해 주세요.",
            )
        } else if probe.online_peer_count == 0 {
            Some(
                "온라인인 다른 기기가 없습니다. 휴대폰에서 Tailscale VPN이 켜져 있고 MagicDNS가 켜져 있는지 확인해 주세요.",
            )
        } else {
            None
        };
        return (label, hint);
    }
    if probe.installed || probe.available == Some(true) {
        let st = if probe.backend_state.trim().is_empty() {
            "연결 대기 중"
        } else {
            probe.backend_state.as_str()
        };
        return (format!("Tailscale 상태: {st}"), None);
    }
    (
        "이 Mac에서 Tailscale 앱이 아직 확인되지 않았습니다.".to_string(),
        None,
    )
}

/// Maps a [`TailscaleServeState`] to its design-system [`StatusTone`].
pub fn tailscale_state_tone(state: TailscaleServeState) -> StatusTone {
    match state {
        TailscaleServeState::PairedActive => StatusTone::Done,
        TailscaleServeState::ServeReady | TailscaleServeState::PairingOpen => StatusTone::Running,
        TailscaleServeState::Degraded => StatusTone::Failed,
        TailscaleServeState::Checking
        | TailscaleServeState::Disabled
        | TailscaleServeState::Unknown => StatusTone::Idle,
    }
}

fn format_tailscale_error_ko(code: &str, message: &str) -> String {
    match code.trim() {
        "tailscale_not_installed" => {
            "이 Mac에 Tailscale 앱이 설치되어 있지 않습니다. 아래 1단계에서 Tailscale을 설치한 뒤 다시 확인해 주세요."
                .to_string()
        }
        "tailscale_needs_login" => {
            "Tailscale 앱에 로그인되어 있지 않습니다. Mac 메뉴 막대의 Tailscale 아이콘에서 먼저 로그인해 주세요."
                .to_string()
        }
        "tailscale_not_running" => {
            "Tailscale이 아직 켜지지 않았습니다. Mac 메뉴 막대에서 Tailscale을 연결한 뒤 다시 눌러 주세요."
                .to_string()
        }
        "tailscale_https_disabled" => {
            "Tailscale 관리 콘솔에서 HTTPS Certificates가 꺼져 있습니다. 아래 2단계의 DNS 설정에서 켠 뒤 다시 눌러 주세요."
                .to_string()
        }
        "tailscale_magicdns_missing" => {
            "Tailscale의 MagicDNS가 꺼져 있습니다. 아래 2단계의 DNS 설정에서 MagicDNS를 켠 뒤 다시 눌러 주세요."
                .to_string()
        }
        "tailscale_route_in_use" => {
            "다른 프로그램이 Tailscale 443 포트를 이미 사용 중입니다. 기존 Serve 설정을 끄고 다시 시도해 주세요."
                .to_string()
        }
        "tailscale_serve_failed" => {
            "Tailscale 보안 연결을 켜지 못했습니다. Tailscale 앱의 연결 상태를 확인한 뒤 다시 시도해 주세요."
                .to_string()
        }
        "tailscale_timeout" => {
            "Tailscale 상태 확인 시간이 초과되었습니다. Tailscale 앱이 응답하는지 확인한 뒤 다시 시도해 주세요."
                .to_string()
        }
        "tailscale_status_failed" => {
            "Tailscale 상태를 확인하지 못했습니다. Tailscale 앱이 실행 중인지 확인한 뒤 다시 눌러 주세요."
                .to_string()
        }
        "tailscale_not_enabled" => {
            "휴대폰 연결이 아직 꺼져 있습니다. 위 '휴대폰 연결 켜고 QR 만들기'를 눌러 Tailscale 보안 연결을 먼저 켜 주세요."
                .to_string()
        }
        "tailscale_unavailable" => {
            "이 Mac에서 Tailscale을 사용할 수 없습니다. 아래 1단계 안내에 따라 Tailscale을 설치하고 로그인한 뒤 다시 시도해 주세요."
                .to_string()
        }
        _ => {
            let trimmed = message.trim();
            if trimmed.is_empty() {
                "Tailscale 연결 중 오류가 발생했습니다. 잠시 후 다시 시도해 주세요.".to_string()
            } else {
                format!("Tailscale 연결 중 오류가 발생했습니다: {trimmed}")
            }
        }
    }
}

fn format_tailscale_raw_error_ko(raw: &str) -> String {
    match extract_error_code(raw) {
        Some((code, msg)) => format_tailscale_error_ko(&code, &msg),
        None => format_tailscale_error_ko("", raw),
    }
}

fn format_pairing_issue_error_ko(raw: &str) -> String {
    match extract_error_code(raw) {
        Some((code, msg)) if code.starts_with("tailscale_") => {
            format_tailscale_error_ko(&code, &msg)
        }
        _ => raw.to_string(),
    }
}

fn extract_error_code(raw: &str) -> Option<(String, String)> {
    let json_start = raw.find('{')?;
    let val = serde_json::from_str::<serde_json::Value>(&raw[json_start..]).ok()?;
    let err_obj = val.get("error").unwrap_or(&val);
    let code = err_obj.get("code").and_then(|v| v.as_str())?;
    let msg = err_obj
        .get("message")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    Some((code.to_string(), msg.to_string()))
}

/// Structured payload returned after revoking one or all paired devices.
#[derive(Debug, Clone)]
pub struct RevokeDeviceUpdate {
    pub message: String,
    pub network: NetworkStatus,
    pub tailscale: Option<TailscaleStatus>,
    pub tailscale_error: Option<String>,
    pub vpn_probe: Option<TailscaleVpnProbe>,
}

pub type MobilePairingClickProbe =
    Rc<dyn Fn(&mut MobilePairingView, &mut Context<MobilePairingView>)>;

/// Measured GPUI/Taffy layout snapshot emitted by [`MobilePairingView`] during prepaint.
#[derive(Clone, Default)]
pub struct MobilePairingMeasuredBounds {
    pub modal_children: Vec<Bounds<Pixels>>,
    pub scroll_children: Vec<Bounds<Pixels>>,
    pub body_sections: Vec<Bounds<Pixels>>,
    pub qr_canvas_bounds: Option<Bounds<Pixels>>,
    pub expired_notice_bounds: Option<Bounds<Pixels>>,
    pub sas_row_children: Vec<Bounds<Pixels>>,
    pub issuance_action_buttons: Vec<Bounds<Pixels>>,
    pub tailscale_toggle_btn_bounds: Option<Bounds<Pixels>>,
    pub sim_link_btn_bounds: Option<Bounds<Pixels>>,
    pub scope_caption_bounds: Option<Bounds<Pixels>>,
    pub rendered_scope_caption: Option<String>,
    pub device_row_children: Vec<Vec<Bounds<Pixels>>>,
    pub device_meta_bounds: Vec<Bounds<Pixels>>,
    pub device_meta_texts: Vec<String>,
    pub tailscale_toggle_click: Option<MobilePairingClickProbe>,
    pub sim_link_click: Option<MobilePairingClickProbe>,
}

impl std::fmt::Debug for MobilePairingMeasuredBounds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MobilePairingMeasuredBounds")
            .field("modal_children", &self.modal_children)
            .field("scroll_children", &self.scroll_children)
            .field("body_sections", &self.body_sections)
            .field("qr_canvas_bounds", &self.qr_canvas_bounds)
            .field("expired_notice_bounds", &self.expired_notice_bounds)
            .field("sas_row_children", &self.sas_row_children)
            .field("issuance_action_buttons", &self.issuance_action_buttons)
            .field(
                "tailscale_toggle_btn_bounds",
                &self.tailscale_toggle_btn_bounds,
            )
            .field("sim_link_btn_bounds", &self.sim_link_btn_bounds)
            .field("scope_caption_bounds", &self.scope_caption_bounds)
            .field("rendered_scope_caption", &self.rendered_scope_caption)
            .field("device_row_children", &self.device_row_children)
            .field("device_meta_bounds", &self.device_meta_bounds)
            .field("device_meta_texts", &self.device_meta_texts)
            .field(
                "tailscale_toggle_click",
                &self.tailscale_toggle_click.as_ref().map(|_| "<fn>"),
            )
            .field(
                "sim_link_click",
                &self.sim_link_click.as_ref().map(|_| "<fn>"),
            )
            .finish()
    }
}

/// Observer callback invoked after prepaint when layout measurement probes are attached.
pub type MobilePairingBoundsObserver = Rc<dyn Fn(MobilePairingMeasuredBounds)>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingPairingRequestItem {
    pub id: String,
    pub device_label: String,
    pub scope: MobileScope,
    pub expires_at_secs: Option<i64>,
}

impl PendingPairingRequestItem {
    pub fn is_expired(&self, now_secs: i64) -> bool {
        self.expires_at_secs.is_some_and(|exp| exp <= now_secs)
    }
}

pub fn dismiss_pending_pairing_request_in_list(
    requests: &mut Vec<PendingPairingRequestItem>,
    id: &str,
    read_only: bool,
) -> Option<PendingPairingRequestItem> {
    if read_only {
        return None;
    }
    let pos = requests.iter().position(|req| req.id == id)?;
    Some(requests.remove(pos))
}

fn safe_pairing_request_id(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 64
        || trimmed.to_ascii_lowercase().starts_with("afp_")
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    Some(trimmed)
}

fn format_code_only_request_label(
    pair_id: &str,
    lang: crate::ui_components::nara::NaraDisplayLang,
) -> String {
    let base = lang.text(
        "발급된 페어링 코드 · 기기 미확인",
        "Issued pairing code · device unknown",
    );
    match safe_pairing_request_id(pair_id) {
        Some(id) => format!("{base} ({id})"),
        None => base.to_string(),
    }
}

fn effective_active_pairings(status: &TailscaleStatus) -> &[desk_protocol::TailscaleActivePairing] {
    match status.active_pairings.as_deref() {
        Some(list) => list,
        None => status
            .active_pairing
            .as_ref()
            .map_or(&[], std::slice::from_ref),
    }
}

pub fn sync_pending_requests_from_tailscale(
    tailscale: Option<&TailscaleStatus>,
    dismissed_ids: &BTreeSet<String>,
) -> Vec<PendingPairingRequestItem> {
    let Some(status) = tailscale else {
        return Vec::new();
    };
    let mut seen = BTreeSet::new();
    let mut items = Vec::new();
    for active in effective_active_pairings(status) {
        let id = active.pair_id.trim();
        if id.is_empty() || !seen.insert(id.to_string()) || dismissed_ids.contains(id) {
            continue;
        }
        items.push(PendingPairingRequestItem {
            id: id.to_string(),
            device_label: String::new(),
            scope: active.scope,
            expires_at_secs: parse_rfc3339_unix_secs(&active.expires_at),
        });
    }
    items
}

fn has_dismissed_open_pairing(
    tailscale: Option<&TailscaleStatus>,
    dismissed_ids: &BTreeSet<String>,
) -> bool {
    tailscale.is_some_and(|status| {
        status.state == TailscaleServeState::PairingOpen
            && effective_active_pairings(status).iter().any(|active| {
                let id = active.pair_id.trim();
                !id.is_empty() && dismissed_ids.contains(id)
            })
    })
}

const AUTO_REFRESH_ERROR_THRESHOLD: u32 = 2;

fn has_open_pairing_without_detail(tailscale: Option<&TailscaleStatus>) -> bool {
    tailscale.is_some_and(|status| {
        status.state == TailscaleServeState::PairingOpen
            && !effective_active_pairings(status)
                .iter()
                .any(|active| !active.pair_id.trim().is_empty())
    })
}

/// Action callbacks supplied by the host application to [`MobilePairingView`].
#[derive(Clone)]
pub struct MobilePairingCallbacks {
    pub on_refresh: Arc<dyn Fn() + Send + Sync>,
    pub on_issue_mobile_pair: Arc<dyn Fn(MobileScope) + Send + Sync>,
    pub on_toggle_tailscale: Arc<dyn Fn(bool) + Send + Sync>,
    pub on_issue_tailscale_pair: Arc<dyn Fn(MobileScope) + Send + Sync>,
    pub on_revoke_device: Arc<dyn Fn(String) + Send + Sync>,
    pub on_revoke_all_devices: Arc<dyn Fn() + Send + Sync>,
    pub on_close: Arc<dyn Fn() + Send + Sync>,
}

pub type ScopedTailscaleToggleCallback = Arc<dyn Fn(bool, MobileScope, u64) + Send + Sync>;
pub type ScopedMobilePairCallback = Arc<dyn Fn(MobileScope, bool, u64) + Send + Sync>;
pub type ScopedPairCallback = Arc<dyn Fn(MobileScope, u64) + Send + Sync>;

/// Standalone GPUI modal view for mobile QR pairing, Tailscale ingress, and paired-device management.
pub struct MobilePairingView {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub display_lang: crate::ui_components::nara::NaraDisplayLang,
    pub network: NetworkStatus,
    pub tailscale: Option<TailscaleStatus>,
    pub tailscale_error: Option<String>,
    pub vpn_probe: Option<TailscaleVpnProbe>,
    pub active_issuance: Option<PairingIssuance>,
    pub pending_requests: Vec<PendingPairingRequestItem>,
    dismissed_pending_request_ids: BTreeSet<String>,
    requested_issuance: Option<IssuanceSource>,
    expiry_tick_task: Option<Task<()>>,
    modal_open: bool,
    network_refresh_in_flight: bool,
    network_refresh_is_auto: bool,
    auto_refresh_failure_count: u32,
    auto_refresh_error: Option<String>,
    pub now_override_secs: Option<i64>,
    pub loading: bool,
    pub pair_busy: bool,
    pub tailscale_busy: bool,
    pub pending_tailscale_opt_in: bool,
    pub devices_busy: bool,
    pub tailscale_request_gen: u64,
    pub mobile_pair_request_gen: u64,
    pub network_status_gen: u64,
    pub error_message: Option<String>,
    pub status_banner: Option<String>,
    pub setup_guide_expanded_when_enabled: bool,
    pub(crate) scroll: ScrollHandle,
    callbacks: MobilePairingCallbacks,
    on_toggle_tailscale_scoped: Option<ScopedTailscaleToggleCallback>,
    on_issue_mobile_pair_gen: Option<ScopedMobilePairCallback>,
    on_issue_tailscale_pair_gen: Option<ScopedPairCallback>,
    pub layout_observer: Option<MobilePairingBoundsObserver>,
}

impl Focusable for MobilePairingView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

struct SetupGuideStepSpec {
    title: &'static str,
    pill_glyph: &'static str,
    pill_label: &'static str,
    pill_tone: StatusTone,
    description: &'static str,
    actions: Vec<gpui::Stateful<gpui::Div>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MobilePairingEscapeAction {
    CancelTailscaleOptIn,
    CloseModal,
}

fn mobile_pairing_escape_action(pending_tailscale_opt_in: bool) -> MobilePairingEscapeAction {
    if pending_tailscale_opt_in {
        MobilePairingEscapeAction::CancelTailscaleOptIn
    } else {
        MobilePairingEscapeAction::CloseModal
    }
}

impl MobilePairingView {
    /// Creates a new [`MobilePairingView`] entity state.
    pub fn new(cx: &mut Context<Self>, callbacks: MobilePairingCallbacks) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            display_lang: crate::ui_components::nara::NaraDisplayLang::Ko,
            network: NetworkStatus::default(),
            tailscale: None,
            tailscale_error: None,
            vpn_probe: None,
            active_issuance: None,
            pending_requests: Vec::new(),
            dismissed_pending_request_ids: BTreeSet::new(),
            requested_issuance: None,
            expiry_tick_task: None,
            modal_open: false,
            network_refresh_in_flight: false,
            network_refresh_is_auto: false,
            auto_refresh_failure_count: 0,
            auto_refresh_error: None,
            now_override_secs: None,
            loading: false,
            pair_busy: false,
            tailscale_busy: false,
            pending_tailscale_opt_in: false,
            devices_busy: false,
            tailscale_request_gen: 0,
            mobile_pair_request_gen: 0,
            network_status_gen: 0,
            error_message: None,
            status_banner: None,
            setup_guide_expanded_when_enabled: false,
            scroll: ScrollHandle::new(),
            callbacks,
            on_toggle_tailscale_scoped: None,
            on_issue_mobile_pair_gen: None,
            on_issue_tailscale_pair_gen: None,
            layout_observer: None,
        }
    }

    /// Attaches scope- and generation-aware callbacks for live desktop pairing orchestration.
    pub fn set_scoped_callbacks(
        &mut self,
        on_toggle_tailscale_scoped: Arc<dyn Fn(bool, MobileScope, u64) + Send + Sync>,
        on_issue_mobile_pair_gen: ScopedMobilePairCallback,
        on_issue_tailscale_pair_gen: Arc<dyn Fn(MobileScope, u64) + Send + Sync>,
    ) {
        self.on_toggle_tailscale_scoped = Some(on_toggle_tailscale_scoped);
        self.on_issue_mobile_pair_gen = Some(on_issue_mobile_pair_gen);
        self.on_issue_tailscale_pair_gen = Some(on_issue_tailscale_pair_gen);
    }

    fn next_tailscale_request_gen(&mut self) -> u64 {
        self.tailscale_request_gen = self.tailscale_request_gen.wrapping_add(1).max(1);
        self.tailscale_request_gen
    }

    fn next_mobile_pair_request_gen(&mut self) -> u64 {
        self.mobile_pair_request_gen = self.mobile_pair_request_gen.wrapping_add(1).max(1);
        self.mobile_pair_request_gen
    }

    pub fn set_modal_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.modal_open = open;
        self.sync_expiry_ticker(cx);
        cx.notify();
    }

    fn clear_active_issuance(&mut self) {
        self.active_issuance = None;
        if !self.modal_open {
            self.expiry_tick_task = None;
        }
    }

    fn set_active_issuance(&mut self, issuance: PairingIssuance, cx: &mut Context<Self>) {
        self.active_issuance = Some(issuance);
        self.sync_expiry_ticker(cx);
    }

    pub(crate) fn begin_network_refresh(&mut self, is_auto: bool) {
        self.network_refresh_in_flight = true;
        self.network_refresh_is_auto = is_auto;
    }

    fn clear_network_refresh_in_flight(&mut self) {
        self.network_refresh_in_flight = false;
        self.network_refresh_is_auto = false;
    }

    fn finish_network_refresh(&mut self) -> bool {
        let preserve_ui = !self.network_refresh_in_flight || self.network_refresh_is_auto;
        self.clear_network_refresh_in_flight();
        preserve_ui
    }

    fn trigger_auto_refresh(&mut self) {
        if self.network_refresh_in_flight
            || self.loading
            || self.devices_busy
            || self.tailscale_busy
            || self.pair_busy
        {
            return;
        }
        self.begin_network_refresh(true);
        (self.callbacks.on_refresh)();
    }

    fn trigger_manual_refresh(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        self.begin_network_refresh(false);
        cx.notify();
        (self.callbacks.on_refresh)();
    }

    fn sync_expiry_ticker(&mut self, cx: &mut Context<Self>) {
        let now = self.current_unix_secs();
        let should_tick = self.has_live_scannable_issuance(now) || self.modal_open;
        if should_tick {
            if self.expiry_tick_task.is_none() {
                self.expiry_tick_task = Some(Self::spawn_expiry_ticker(cx));
            }
        } else {
            self.expiry_tick_task = None;
        }
    }

    fn current_unix_secs(&self) -> i64 {
        self.now_override_secs.unwrap_or_else(now_unix_secs)
    }

    fn spawn_expiry_ticker(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let mut tick: u32 = 0;
            loop {
                cx.background_executor().timer(EXPIRY_TICK_INTERVAL).await;
                tick = tick.wrapping_add(1);
                let still_live = this
                    .update(cx, |view, cx| {
                        let now = view.current_unix_secs();
                        let live_issuance = view.has_live_scannable_issuance(now);
                        let poll_open = view.modal_open;
                        if poll_open && tick.is_multiple_of(PENDING_REFRESH_EVERY_TICKS) {
                            view.trigger_auto_refresh();
                        }
                        cx.notify();
                        let keep_running = live_issuance || poll_open;
                        if !keep_running {
                            view.expiry_tick_task = None;
                        }
                        keep_running
                    })
                    .unwrap_or(false);
                if !still_live {
                    break;
                }
            }
        })
    }

    fn has_live_scannable_issuance(&self, now_secs: i64) -> bool {
        matches!(
            self.active_issuance.as_ref(),
            Some(PairingIssuance::Scannable(active)) if !active.is_expired(now_secs)
        )
    }

    fn accepts_issuance(&self, source: IssuanceSource, request_gen: u64) -> bool {
        request_gen == 0 || self.requested_issuance == Some(source)
    }

    pub(super) fn begin_local_pair_request(&mut self, cx: &mut Context<Self>) -> u64 {
        let req_gen = self.next_mobile_pair_request_gen();
        self.requested_issuance = Some(IssuanceSource::Local);
        self.pair_busy = true;
        self.error_message = None;
        cx.notify();
        req_gen
    }

    pub(super) fn begin_tailscale_toggle(&mut self, enable: bool, cx: &mut Context<Self>) -> u64 {
        let req_gen = self.next_tailscale_request_gen();
        self.requested_issuance = enable.then_some(IssuanceSource::Tailscale);
        self.tailscale_busy = true;
        self.loading = false;
        self.clear_network_refresh_in_flight();
        self.error_message = None;
        self.tailscale_error = None;
        cx.notify();
        req_gen
    }

    pub(super) fn begin_tailscale_pair_request(&mut self, cx: &mut Context<Self>) -> u64 {
        let req_gen = self.next_tailscale_request_gen();
        self.requested_issuance = Some(IssuanceSource::Tailscale);
        self.tailscale_busy = true;
        self.loading = false;
        self.clear_network_refresh_in_flight();
        self.error_message = None;
        self.tailscale_error = None;
        cx.notify();
        req_gen
    }

    fn on_tailscale_toggle_click(&mut self, cx: &mut Context<Self>) {
        let ts_enabled = self.tailscale.as_ref().is_some_and(|s| s.enabled);
        let enable = !ts_enabled;
        let req_gen = self.begin_tailscale_toggle(enable, cx);
        if let Some(cb) = self.on_toggle_tailscale_scoped.as_ref() {
            cb(enable, ISSUED_PAIR_SCOPE, req_gen);
        } else {
            (self.callbacks.on_toggle_tailscale)(enable);
        }
    }

    fn hide_active_issuance(&mut self, cx: &mut Context<Self>) {
        self.clear_active_issuance();
        self.requested_issuance = None;
        self.pending_tailscale_opt_in = false;
        cx.notify();
    }

    pub(super) fn request_tailscale_opt_in(&mut self, cx: &mut Context<Self>) {
        self.pending_tailscale_opt_in = true;
        self.error_message = None;
        cx.notify();
    }

    pub(super) fn cancel_tailscale_opt_in(&mut self, cx: &mut Context<Self>) {
        if self.pending_tailscale_opt_in {
            self.pending_tailscale_opt_in = false;
            cx.notify();
        }
    }

    pub(super) fn confirm_tailscale_opt_in(&mut self, cx: &mut Context<Self>) {
        if self.tailscale_busy || self.pair_busy || self.network.remote {
            return;
        }
        self.pending_tailscale_opt_in = false;
        let req_gen = self.begin_tailscale_toggle(true, cx);
        if let Some(cb) = self.on_toggle_tailscale_scoped.as_ref() {
            cb(true, ISSUED_PAIR_SCOPE, req_gen);
        } else {
            (self.callbacks.on_toggle_tailscale)(true);
        }
    }

    fn active_scope_description(&self) -> &'static str {
        let scope = match self.active_issuance.as_ref() {
            Some(PairingIssuance::Scannable(active)) => active.scope,
            _ => ISSUED_PAIR_SCOPE,
        };
        scope.description_ko()
    }

    pub fn set_pending_requests(
        &mut self,
        requests: Vec<PendingPairingRequestItem>,
        cx: &mut Context<Self>,
    ) {
        self.pending_requests = requests;
        self.sync_expiry_ticker(cx);
        cx.notify();
    }

    pub fn dismiss_pending_request(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        if let Some(removed) = dismiss_pending_pairing_request_in_list(
            &mut self.pending_requests,
            id,
            self.network.remote,
        ) {
            self.dismissed_pending_request_ids
                .insert(removed.id.clone());
            let name = if removed.device_label.trim().is_empty() {
                format_code_only_request_label(&removed.id, self.display_lang)
            } else {
                format_remote_device_name(&removed.device_label, self.display_lang)
            };
            let tail = if self.pending_requests.is_empty()
                && has_dismissed_open_pairing(
                    self.tailscale.as_ref(),
                    &self.dismissed_pending_request_ids,
                ) {
                "화면에서 닫았지만 서버에 열린 코드가 남아 있습니다.".to_string()
            } else {
                format!("남은 요청은 {}건입니다.", self.pending_requests.len())
            };
            self.status_banner = Some(format!(
                "{name} 표시를 화면에서 닫았습니다. 서버 취소는 지원되지 않으며 로컬 표시만 닫히고 기기 승인은 아닙니다. {tail}"
            ));
            self.error_message = None;
            self.begin_network_refresh(true);
            (self.callbacks.on_refresh)();
            self.sync_expiry_ticker(cx);
            cx.notify();
            true
        } else {
            false
        }
    }

    /// Clears issued pairing QR codes and advances request generations on connection change.
    pub fn on_connection_generation_changed(&mut self, cx: &mut Context<Self>) {
        self.clear_active_issuance();
        self.pending_requests.clear();
        self.dismissed_pending_request_ids.clear();
        if let Some(ts) = self.tailscale.as_mut() {
            ts.active_pairing = None;
            ts.active_pairings = None;
            if ts.state == TailscaleServeState::PairingOpen {
                ts.state = TailscaleServeState::Unknown;
            }
        }
        self.requested_issuance = None;
        self.tailscale_busy = false;
        self.pending_tailscale_opt_in = false;
        self.pair_busy = false;
        self.loading = false;
        self.clear_network_refresh_in_flight();
        self.auto_refresh_failure_count = 0;
        self.auto_refresh_error = None;
        self.next_tailscale_request_gen();
        self.next_mobile_pair_request_gen();
        cx.notify();
    }

    /// Updates network, Tailscale, and VPN probe snapshots from the backend.
    #[allow(dead_code)]
    pub fn apply_network_state(
        &mut self,
        network: NetworkStatus,
        tailscale: Option<TailscaleStatus>,
        tailscale_error: Option<String>,
        vpn_probe: Option<TailscaleVpnProbe>,
        cx: &mut Context<Self>,
    ) {
        self.apply_network_state_with_gen(0, network, tailscale, tailscale_error, vpn_probe, cx);
    }

    /// Updates network, Tailscale, and VPN probe snapshots while rejecting stale generations.
    pub fn apply_network_state_with_gen(
        &mut self,
        request_gen: u64,
        network: NetworkStatus,
        tailscale: Option<TailscaleStatus>,
        tailscale_error: Option<String>,
        vpn_probe: Option<TailscaleVpnProbe>,
        cx: &mut Context<Self>,
    ) {
        if request_gen != 0 && request_gen < self.network_status_gen {
            return;
        }
        if request_gen != 0 {
            self.network_status_gen = request_gen;
        }
        let prev_enabled = self.tailscale.as_ref().is_some_and(|s| s.enabled);
        let next_enabled = tailscale.as_ref().is_some_and(|s| s.enabled);
        let prev_base = self.tailscale.as_ref().and_then(|s| s.base_url.as_deref());
        let next_base = tailscale.as_ref().and_then(|s| s.base_url.as_deref());
        let prev_ingress = self.tailscale.as_ref().and_then(|s| s.ts_ingress_port);
        let next_ingress = tailscale.as_ref().and_then(|s| s.ts_ingress_port);
        let port_changed = self.network.port != 0 && self.network.port != network.port;
        if port_changed {
            self.dismissed_pending_request_ids.clear();
        }
        if (prev_enabled
            && (!next_enabled || prev_base != next_base || prev_ingress != next_ingress))
            || port_changed
        {
            self.clear_active_issuance();
        }
        if next_enabled {
            self.pending_tailscale_opt_in = false;
        }
        self.pending_requests = sync_pending_requests_from_tailscale(
            tailscale.as_ref(),
            &self.dismissed_pending_request_ids,
        );
        self.network = network;
        self.tailscale = tailscale;
        let preserve_ui = self.finish_network_refresh();
        if !preserve_ui || tailscale_error.is_some() {
            self.tailscale_error = tailscale_error.map(|e| format_tailscale_raw_error_ko(&e));
        }
        self.vpn_probe = vpn_probe;
        self.auto_refresh_failure_count = 0;
        self.auto_refresh_error = None;
        if !preserve_ui {
            self.loading = false;
            self.error_message = None;
        }
        self.sync_expiry_ticker(cx);
        cx.notify();
    }

    pub fn apply_network_error_with_gen(
        &mut self,
        request_gen: u64,
        err: String,
        cx: &mut Context<Self>,
    ) {
        if request_gen != 0 && request_gen < self.network_status_gen {
            return;
        }
        if request_gen != 0 {
            self.network_status_gen = request_gen;
        }
        let preserve_ui = self.finish_network_refresh();
        if preserve_ui {
            self.auto_refresh_failure_count = self.auto_refresh_failure_count.saturating_add(1);
            self.auto_refresh_error = Some(err);
        } else {
            self.loading = false;
            self.error_message = Some(err);
            self.auto_refresh_failure_count = 0;
            self.auto_refresh_error = None;
        }
        cx.notify();
    }

    /// Applies the result of issuing a local mobile pairing QR payload.
    #[allow(dead_code)]
    pub fn apply_mobile_pair(
        &mut self,
        res: Result<MobilePairResponse, String>,
        cx: &mut Context<Self>,
    ) {
        self.apply_mobile_pair_with_gen(0, ISSUED_PAIR_SCOPE, res, cx);
    }

    /// Applies the result of issuing a local mobile pairing QR payload with generation tracking.
    ///
    /// The issued scope is always read back from the canonical `pairUri`; the requested scope is
    /// only echoed by the backend message.
    pub fn apply_mobile_pair_with_gen(
        &mut self,
        request_gen: u64,
        _requested_scope: MobileScope,
        res: Result<MobilePairResponse, String>,
        cx: &mut Context<Self>,
    ) {
        if !should_accept_request_gen(self.mobile_pair_request_gen, request_gen) {
            return;
        }
        self.pair_busy = false;
        if !self.accepts_issuance(IssuanceSource::Local, request_gen) {
            cx.notify();
            return;
        }
        let ts_enabled = self.tailscale.as_ref().is_some_and(|s| s.enabled);
        match res {
            Ok(pair) => match issuance_from_mobile_pair(pair, ts_enabled) {
                Ok(issuance) => {
                    self.status_banner = Some(match issuance {
                        PairingIssuance::LoopbackOnly(_) => {
                            "현재 로컬 전용(127.0.0.1) 주소입니다. 위 '휴대폰 연결 켜고 QR 만들기'를 눌러 휴대폰 연결을 켜 주세요."
                                .to_string()
                        }
                        PairingIssuance::Scannable(_) => ISSUANCE_READY_BANNER.to_string(),
                    });
                    self.error_message = None;
                    self.set_active_issuance(issuance, cx);
                }
                Err(err) => {
                    self.clear_active_issuance();
                    self.error_message = Some(err.message_ko());
                }
            },
            Err(err) => {
                self.clear_active_issuance();
                self.error_message = Some(format_pairing_issue_error_ko(&err));
            }
        }
        cx.notify();
    }

    /// Applies the result of enabling or disabling Tailscale ingress with generation and busy-lock state.
    pub fn apply_tailscale_status_with_gen(
        &mut self,
        request_gen: u64,
        keep_busy: bool,
        res: Result<TailscaleStatus, String>,
        cx: &mut Context<Self>,
    ) {
        if !should_accept_request_gen(self.tailscale_request_gen, request_gen) {
            return;
        }
        match res {
            Ok(status) => {
                self.tailscale_busy = keep_busy && status.enabled;
                if !self.tailscale_busy {
                    self.loading = false;
                    self.clear_network_refresh_in_flight();
                }
                if !status.enabled {
                    self.tailscale_busy = false;
                    self.clear_active_issuance();
                }
                let has_last_error = status.last_error.is_some();
                let banner = if has_last_error {
                    None
                } else if status.enabled {
                    Some("Tailscale 모바일 페어링이 켜졌습니다.".to_string())
                } else if !status.is_available() {
                    Some(
                        "Tailscale 앱이 아직 확인되지 않았습니다. 아래 1단계 안내에 따라 설치 후 다시 확인해 주세요."
                            .to_string(),
                    )
                } else {
                    Some("Tailscale 모바일 페어링이 꺼졌습니다.".to_string())
                };
                self.pending_requests = sync_pending_requests_from_tailscale(
                    Some(&status),
                    &self.dismissed_pending_request_ids,
                );
                self.tailscale = Some(status);
                self.tailscale_error = None;
                self.error_message = None;
                self.status_banner = banner;
                self.sync_expiry_ticker(cx);
            }
            Err(err) => {
                self.tailscale_busy = false;
                self.loading = false;
                self.clear_network_refresh_in_flight();
                self.clear_active_issuance();
                self.error_message = None;
                self.tailscale_error = Some(format_tailscale_raw_error_ko(&err));
                self.status_banner = None;
            }
        }
        cx.notify();
    }

    /// Applies the result of issuing a Tailscale mobile pairing QR payload with generation tracking.
    pub fn apply_tailscale_pair_with_gen(
        &mut self,
        request_gen: u64,
        res: Result<TailscalePairResponse, String>,
        cx: &mut Context<Self>,
    ) {
        if !should_accept_request_gen(self.tailscale_request_gen, request_gen) {
            return;
        }
        self.tailscale_busy = false;
        if !self.accepts_issuance(IssuanceSource::Tailscale, request_gen) {
            cx.notify();
            return;
        }
        match res {
            Ok(pair) if pair.enabled == Some(false) => {
                self.loading = false;
                self.clear_network_refresh_in_flight();
                self.clear_active_issuance();
                self.error_message = None;
                self.tailscale_error = None;
                self.status_banner = Some(
                    "Tailscale 연결이 꺼져 있습니다. 먼저 'Tailscale 켜기'를 눌러 주세요."
                        .to_string(),
                );
            }
            Ok(pair) => match issuance_from_tailscale_pair(&pair) {
                Ok(issuance) => {
                    self.error_message = None;
                    self.tailscale_error = None;
                    self.status_banner = Some(ISSUANCE_READY_BANNER.to_string());
                    self.set_active_issuance(issuance, cx);
                    self.loading = false;
                    self.begin_network_refresh(true);
                    (self.callbacks.on_refresh)();
                }
                Err(err) => {
                    self.loading = false;
                    self.clear_network_refresh_in_flight();
                    self.clear_active_issuance();
                    self.error_message = None;
                    self.tailscale_error = Some(err.message_ko());
                }
            },
            Err(err) => {
                self.loading = false;
                self.clear_network_refresh_in_flight();
                self.clear_active_issuance();
                self.error_message = None;
                self.tailscale_error = Some(format_tailscale_raw_error_ko(&err));
                self.status_banner = None;
            }
        }
        cx.notify();
    }

    /// Applies the result of revoking one or all paired devices.
    pub fn apply_device_revoked(
        &mut self,
        res: Result<RevokeDeviceUpdate, String>,
        cx: &mut Context<Self>,
    ) {
        self.devices_busy = false;
        self.loading = false;
        self.clear_network_refresh_in_flight();
        match res {
            Ok(update) => {
                self.pending_requests = sync_pending_requests_from_tailscale(
                    update.tailscale.as_ref(),
                    &self.dismissed_pending_request_ids,
                );
                self.network = update.network;
                self.tailscale = update.tailscale;
                self.tailscale_error = update.tailscale_error;
                self.vpn_probe = update.vpn_probe;
                self.auto_refresh_failure_count = 0;
                self.auto_refresh_error = None;
                self.error_message = None;
                self.status_banner = Some(update.message);
                self.sync_expiry_ticker(cx);
            }
            Err(err) => {
                self.error_message = Some(err);
            }
        }
        cx.notify();
    }

    /// Sets a loading indicator while network status is being fetched.
    pub fn set_loading(&mut self, loading: bool, cx: &mut Context<Self>) {
        self.loading = loading;
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            cx.stop_propagation();
            match mobile_pairing_escape_action(self.pending_tailscale_opt_in) {
                MobilePairingEscapeAction::CancelTailscaleOptIn => {
                    self.cancel_tailscale_opt_in(cx);
                }
                MobilePairingEscapeAction::CloseModal => {
                    (self.callbacks.on_close)();
                }
            }
        }
    }

    fn copy_text(&mut self, value: String, label: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(value));
        self.status_banner = Some(format!("{label} 클립보드에 복사했습니다."));
        self.error_message = None;
        cx.notify();
    }

    fn render_pill_button(
        id: SharedString,
        label: &'static str,
        enabled: bool,
        palette: &'static ThemePalette,
        on_click: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        Self::render_pill_button_with_probe(id, label, enabled, palette, on_click, None, cx)
    }

    fn render_pill_button_with_probe(
        id: SharedString,
        label: &'static str,
        enabled: bool,
        palette: &'static ThemePalette,
        on_click: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        click_probe: Option<&Rc<std::cell::RefCell<MobilePairingMeasuredBounds>>>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let handler: MobilePairingClickProbe = Rc::new(on_click);
        let probe_is_sim_link = id.as_ref() == "mobile-issue-sim-link";
        div()
            .id(id)
            .flex_shrink_0()
            .px(px(space::S2_5U))
            .py(px(space::legacy::PX5_5))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .hover(|s| s.bg(rgb(palette.s3)))
            .border_1()
            .border_color(rgba(palette.line2))
            .text_size(px(type_scale::legacy::T11_5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(palette.fg2))
            .whitespace_nowrap()
            .when(enabled, |d| {
                if let Some(slot) = click_probe {
                    let mut guard = slot.borrow_mut();
                    if probe_is_sim_link {
                        guard.sim_link_click = Some(Rc::clone(&handler));
                    } else {
                        guard.tailscale_toggle_click = Some(Rc::clone(&handler));
                    }
                }
                let on_click_handler = Rc::clone(&handler);
                d.cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        on_click_handler(this, cx);
                    }))
            })
            .when(!enabled, |d| d.opacity(opacity::MUTED))
            .child(label)
    }

    fn copy_active_issuance(&mut self, target: IssuanceCopyTarget, cx: &mut Context<Self>) {
        let Some(text) = copyable_issuance_text(
            self.active_issuance.as_ref(),
            target,
            self.current_unix_secs(),
        ) else {
            self.status_banner = None;
            self.error_message = Some(ISSUANCE_EXPIRED_NOTICE.to_string());
            cx.notify();
            return;
        };
        let label = match target {
            IssuanceCopyTarget::Link => "연결 링크를",
            IssuanceCopyTarget::ManualCode => "수동 교환 코드를",
        };
        self.copy_text(text, label, cx);
    }

    fn render_expired_qr_placeholder(palette: &'static ThemePalette) -> gpui::Div {
        div()
            .w(px(ISSUANCE_QR_SIZE_PX))
            .h(px(ISSUANCE_QR_SIZE_PX))
            .flex_shrink_0()
            .rounded(px(radius::LG))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line2))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(space::S1U))
            .child(
                div()
                    .text_size(px(type_scale::legacy::T13))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg2))
                    .child("QR 만료됨"),
            )
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child("새 QR을 발급해 주세요"),
            )
    }

    fn render_issuance_card(
        &self,
        palette: &'static ThemePalette,
        now_secs: i64,
        issuance: &ScannableIssuance,
        measure_slot: Option<&Rc<std::cell::RefCell<MobilePairingMeasuredBounds>>>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let expired = issuance.is_expired(now_secs);
        let ttl_text = format_remaining_ttl_ko(issuance.expires_at_secs, now_secs);
        let qr_slot = {
            let mut slot_wrapper = div().flex_shrink_0().child(if expired {
                Self::render_expired_qr_placeholder(palette).into_any_element()
            } else {
                render_qr_canvas(&issuance.qr, ISSUANCE_QR_SIZE_PX, palette).into_any_element()
            });
            if let Some(slot) = measure_slot {
                let slot_visual = Rc::clone(slot);
                slot_wrapper = slot_wrapper.on_children_prepainted(move |children, _, _| {
                    let mut guard = slot_visual.borrow_mut();
                    let first = children.first().copied();
                    if expired {
                        guard.qr_canvas_bounds = None;
                        guard.expired_notice_bounds = first;
                    } else {
                        guard.qr_canvas_bounds = first;
                        guard.expired_notice_bounds = None;
                    }
                });
            }
            slot_wrapper
        };
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        let mut comparison_row = div()
            .w_full()
            .min_w_0()
            .px(px(space::S3U))
            .py(px(space::S2_5U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(if expired {
                rgba(palette.line)
            } else {
                palette.tint_border(palette.ember)
            })
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S2_5U))
            .child(render_label_semibold_muted(palette).child("휴대폰과 대조할 코드:"))
            .child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(type_scale::DISPLAY))
                    .line_height(px(type_scale::LH_DISPLAY))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(if expired { palette.fg3 } else { palette.fg }))
                    .child(issuance.verification_code.clone()),
            );

        if let Some(slot) = measure_slot {
            let slot_sas = Rc::clone(slot);
            comparison_row = comparison_row.on_children_prepainted(move |children, _, _| {
                slot_sas.borrow_mut().sas_row_children = children;
            });
        }

        let guidance = if expired {
            div()
                .w_full()
                .min_w_0()
                .px(px(space::S2_5U))
                .py(px(space::legacy::PX7))
                .rounded(px(radius::MD))
                .bg(danger_bg)
                .border_1()
                .border_color(danger_border)
                .text_size(px(type_scale::legacy::T11_5))
                .text_color(danger_fg)
                .child(ISSUANCE_EXPIRED_NOTICE)
        } else {
            div()
                .w_full()
                .min_w_0()
                .text_size(px(type_scale::legacy::T11_5))
                .text_color(rgb(palette.fg3))
                .child("휴대폰에 나온 코드가 같을 때만 연결을 승인하세요.")
        };

        let mut action_row = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S2U))
            .child(Self::render_pill_button(
                SharedString::from("pair-copy-link"),
                "연결 링크 복사",
                !expired,
                palette,
                |this, cx| this.copy_active_issuance(IssuanceCopyTarget::Link, cx),
                cx,
            ))
            .child(Self::render_pill_button(
                SharedString::from("pair-copy-code"),
                "수동 교환 코드 복사",
                !expired,
                palette,
                |this, cx| this.copy_active_issuance(IssuanceCopyTarget::ManualCode, cx),
                cx,
            ))
            .child(Self::render_pill_button(
                SharedString::from("pair-hide-qr"),
                crate::ui_components::nara::UiCopyKey::SettingsPhoneQrHide.text(self.display_lang),
                true,
                palette,
                |this, cx| this.hide_active_issuance(cx),
                cx,
            ));
        if let Some(slot) = measure_slot {
            let slot_btns = Rc::clone(slot);
            action_row = action_row.on_children_prepainted(move |children, _, _| {
                slot_btns.borrow_mut().issuance_action_buttons = children;
            });
        }

        div()
            .w_full()
            .min_w_0()
            .p(px(space::S3_5U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(palette.tint_border(palette.ember))
            .flex()
            .flex_wrap()
            .items_start()
            .gap(px(space::S3_5U))
            .child(qr_slot)
            .child(
                div()
                    .flex_1()
                    .min_w(px(dim::legacy::D220))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .gap(px(space::S2U))
                    .child(render_wrap_row_tight_clamped().child(status_pill(
                        palette,
                        "⏱",
                        ttl_text,
                        if expired {
                            StatusTone::Failed
                        } else {
                            StatusTone::Done
                        },
                    )))
                    .child(comparison_row)
                    .child(guidance)
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(px(type_scale::legacy::T11_5))
                            .text_color(rgb(palette.fg2))
                            .child(format!("연결 주소: {}", issuance.host)),
                    )
                    .when(issuance.scope != ISSUED_PAIR_SCOPE, |col| {
                        col.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(px(type_scale::legacy::T11_5))
                                .text_color(rgb(palette.fg2))
                                .child(issuance.scope.label_ko()),
                        )
                    })
                    .child(action_row)
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(
                                crate::ui_components::nara::UiCopyKey::SettingsPhoneQrHideNotice
                                    .text(self.display_lang),
                            ),
                    ),
            )
    }

    fn render_local_pairing_section(
        &self,
        palette: &'static ThemePalette,
        now_secs: i64,
        measure_slot: Option<&Rc<std::cell::RefCell<MobilePairingMeasuredBounds>>>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let ts_enabled = self.tailscale.as_ref().is_some_and(|s| s.enabled);
        let is_remote = self.network.remote;
        let is_busy = self.pair_busy || self.tailscale_busy;
        let (action_bg, action_fg) = primary_action_style(palette, !is_busy && !is_remote);
        let on_issue = self.callbacks.on_issue_mobile_pair.clone();
        let on_issue_gen = self.on_issue_mobile_pair_gen.clone();
        let on_issue_sim_fallback = self.callbacks.on_issue_mobile_pair.clone();
        let on_issue_gen_sim_fallback = self.on_issue_mobile_pair_gen.clone();
        let button_label = if !ts_enabled {
            if is_busy {
                "연결 중…"
            } else {
                "휴대폰 연결 켜고 QR 만들기"
            }
        } else if is_busy {
            "발급 중…"
        } else if self.active_issuance.is_some() {
            "QR 다시 발급"
        } else {
            "페어링 QR 발급"
        };

        let scope_caption = self.active_scope_description();

        let mut caption_wrap = div().w_full().min_w_0().child(
            div()
                .w_full()
                .text_size(px(type_scale::legacy::T11_5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg2))
                .child(scope_caption),
        );
        if let Some(slot) = measure_slot {
            let slot_caption = Rc::clone(slot);
            caption_wrap = caption_wrap.on_children_prepainted(move |children, _, _| {
                if let Some(bounds) = children.first().copied() {
                    let mut guard = slot_caption.borrow_mut();
                    guard.scope_caption_bounds = Some(bounds);
                    guard.rendered_scope_caption = Some(scope_caption.to_string());
                }
            });
        }

        let mut section = div()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .p(px(space::S4U))
            .rounded(px(radius::XL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line))
            .shadow(palette.lift_1())
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2_5U))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(dim::legacy::D200))
                            .flex()
                            .flex_col()
                            .gap(px(space::legacy::PX3))
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T13_5))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.fg))
                                    .child("QR 코드 모바일 페어링"),
                            )
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .text_color(rgb(palette.fg3))
                                    .child(
                                        "일회용 페어링 코드를 발급해 Nara 앱에서 즉시 연결합니다.",
                                    ),
                            ),
                    )
                    .when(!is_remote, |row| {
                        row.child(
                            div()
                                .id("mobile-issue-qr")
                                .flex_shrink_0()
                                .px(px(space::S3U))
                                .py(px(space::legacy::PX7))
                                .rounded(px(radius::MD))
                                .bg(action_bg)
                                .shadow(palette.lift_1())
                                .text_size(px(type_scale::legacy::T11_5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(action_fg)
                                .whitespace_nowrap()
                                .when(!is_busy, |d| {
                                    d.cursor_pointer().on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            if ts_enabled {
                                                let req_gen = this.begin_local_pair_request(cx);
                                                if let Some(cb) = on_issue_gen.as_ref() {
                                                    cb(ISSUED_PAIR_SCOPE, false, req_gen);
                                                } else {
                                                    on_issue(ISSUED_PAIR_SCOPE);
                                                }
                                            } else {
                                                this.request_tailscale_opt_in(cx);
                                            }
                                        },
                                    ))
                                })
                                .child(button_label),
                        )
                    }),
            )
            .child(caption_wrap);

        if is_remote {
            return section.child(
                div()
                    .w_full()
                    .px(px(space::S3U))
                    .py(px(space::S2_5U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.fg3))
                    .child("원격 기기에서는 보기만 가능합니다. 새 페어링 QR 발급과 연결 변경은 호스트에서 진행하세요."),
            );
        }

        if self.pending_tailscale_opt_in && !ts_enabled {
            let lang = self.display_lang;
            let (confirm_bg, confirm_fg) = primary_action_style(palette, !is_busy);
            section = section.child(
                div()
                    .id("mobile-tailscale-optin-confirm")
                    .w_full()
                    .min_w_0()
                    .p(px(space::S3_5U))
                    .rounded(px(radius::LG))
                    .bg(palette.tint_bg(palette.ember))
                    .border_1()
                    .border_color(palette.tint_border(palette.ember))
                    .flex()
                    .flex_col()
                    .gap(px(space::S2_5U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(
                                crate::ui_components::nara::UiCopyKey::SettingsPhoneOptInTitle
                                    .text(lang),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T11_5))
                            .text_color(rgb(palette.fg2))
                            .child(
                                crate::ui_components::nara::UiCopyKey::SettingsPhoneOptInBody
                                    .text(lang),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .id("mobile-tailscale-optin-confirm-btn")
                                    .px(px(space::S3U))
                                    .py(px(space::legacy::PX6_5))
                                    .rounded(px(radius::MD))
                                    .bg(confirm_bg)
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(confirm_fg)
                                    .when(!is_busy, |btn| {
                                        btn.cursor_pointer().on_click(cx.listener(
                                            |this, _, _, cx| {
                                                this.confirm_tailscale_opt_in(cx);
                                            },
                                        ))
                                    })
                                    .child(
                                        crate::ui_components::nara::UiCopyKey::SettingsPhoneOptInConfirm
                                            .text(lang),
                                    ),
                            )
                            .child(Self::render_pill_button(
                                SharedString::from("mobile-tailscale-optin-cancel-btn"),
                                crate::ui_components::nara::UiCopyKey::SettingsCancel.text(lang),
                                true,
                                palette,
                                |this, cx| this.cancel_tailscale_opt_in(cx),
                                cx,
                            )),
                    ),
            );
        }

        match self.active_issuance.as_ref() {
            Some(PairingIssuance::LoopbackOnly(pair)) if !ts_enabled => {
                let has_dns = pair
                    .tailscale_dns_name
                    .as_deref()
                    .or_else(|| {
                        self.vpn_probe.as_ref().and_then(|p| {
                            p.dns_name
                                .as_deref()
                                .or(p.magic_dns_name.as_deref())
                                .or(p.host.as_deref())
                        })
                    })
                    .or_else(|| {
                        self.tailscale.as_ref().and_then(|t| {
                            t.dns_name
                                .as_deref()
                                .or(t.magic_dns_name.as_deref())
                                .or(t.host.as_deref())
                        })
                    })
                    .is_some_and(|s| !s.trim().is_empty());
                let https_disabled = pair.tailscale_https_enabled == Some(false)
                    || self.tailscale.as_ref().and_then(|t| t.https_serve_enabled) == Some(false)
                    || self
                        .vpn_probe
                        .as_ref()
                        .is_some_and(|p| p.connected && !p.https_serve_enabled);
                let warning_text = if has_dns && https_disabled {
                    "Tailscale에 연결돼 있지만 HTTPS 인증서가 꺼져 있습니다. 아래 2단계에서 HTTPS Certificates를 켠 뒤 위 '휴대폰 연결 켜고 QR 만들기'를 눌러 주세요."
                } else {
                    "아직 휴대폰 보안 연결이 꺼져 있습니다. 위 '휴대폰 연결 켜고 QR 만들기' 버튼을 누르면 바로 스캔할 수 있는 QR 코드가 만들어집니다."
                };
                let sim_uri = pair.pair_uri.clone();
                section = section.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .p(px(space::S3_5U))
                        .rounded(px(radius::LG))
                        .bg(palette.tint_bg(palette.needs))
                        .border_1()
                        .border_color(palette.needs_rim_border())
                        .flex()
                        .flex_col()
                        .gap(px(space::S2_5U))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(space::S2U))
                                .child(status_pill(
                                    palette,
                                    "!",
                                    "휴대폰 연결 불가 · 로컬 전용",
                                    StatusTone::Needs,
                                )),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg))
                                .child(warning_text),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(space::S2U))
                                .child(Self::render_pill_button(
                                    SharedString::from("mobile-copy-sim-link"),
                                    "시뮬레이터용 로컬 링크 복사",
                                    true,
                                    palette,
                                    move |this, cx| {
                                        this.copy_text(
                                            sim_uri.clone(),
                                            "시뮬레이터용 로컬 링크를",
                                            cx,
                                        );
                                    },
                                    cx,
                                )),
                        ),
                );
            }
            Some(PairingIssuance::Scannable(active)) => {
                section = section.child(self.render_issuance_card(
                    palette,
                    now_secs,
                    active,
                    measure_slot,
                    cx,
                ));
            }
            _ => {
                let empty_hint = if ts_enabled {
                    "상단 '페어링 QR 발급'을 누르면 일회용 QR 코드와 대조 코드가 만들어집니다."
                } else {
                    "위 '휴대폰 연결 켜고 QR 만들기' 버튼을 누르면 보안 연결을 켠 뒤 바로 스캔할 수 있는 QR 코드가 만들어집니다."
                };
                let mut empty_card = div()
                    .w_full()
                    .min_w_0()
                    .px(px(space::S3U))
                    .py(px(space::S2_5U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .flex_col()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(px(type_scale::legacy::T11_5))
                            .text_color(rgb(palette.fg3))
                            .child(empty_hint),
                    );
                if !ts_enabled {
                    let mut sim_btn_wrap = div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::S2U))
                        .child(Self::render_pill_button_with_probe(
                            SharedString::from("mobile-issue-sim-link"),
                            "시뮬레이터용 로컬 링크",
                            !is_busy,
                            palette,
                            move |this, cx| {
                                let req_gen = this.begin_local_pair_request(cx);
                                if let Some(cb) = on_issue_gen_sim_fallback.as_ref() {
                                    cb(ISSUED_PAIR_SCOPE, true, req_gen);
                                } else {
                                    on_issue_sim_fallback(ISSUED_PAIR_SCOPE);
                                }
                            },
                            measure_slot,
                            cx,
                        ));
                    if let Some(slot) = measure_slot {
                        let slot_sim = Rc::clone(slot);
                        sim_btn_wrap =
                            sim_btn_wrap.on_children_prepainted(move |children, _, _| {
                                slot_sim.borrow_mut().sim_link_btn_bounds =
                                    children.first().copied();
                            });
                    }
                    empty_card = empty_card.child(sim_btn_wrap);
                }
                section = section.child(empty_card);
            }
        }

        section
    }

    fn render_tailscale_section(
        &self,
        palette: &'static ThemePalette,
        measure_slot: Option<&Rc<std::cell::RefCell<MobilePairingMeasuredBounds>>>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut section = render_raised_card_column(palette);

        if self.network.remote {
            return section
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T13_5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.fg))
                        .child("Tailscale 원격 네트워크"),
                )
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T12))
                        .text_color(rgb(palette.fg3))
                        .child("원격 기기에서는 보기만 가능합니다. 연결 설정은 이 Mac에서 직접 변경하세요."),
                );
        }

        let ts_status = self.tailscale.as_ref();
        let ts_enabled = ts_status.is_some_and(|s| s.enabled);
        let ts_serve_ready =
            ts_enabled && ts_status.is_some_and(|s| s.ok != Some(false) && s.last_error.is_none());
        let ts_available = ts_status.is_some_and(TailscaleStatus::is_available);
        let ts_state = ts_status
            .map(|s| s.state)
            .unwrap_or(TailscaleServeState::Disabled);
        let on_ts_pair = self.callbacks.on_issue_tailscale_pair.clone();
        let on_ts_pair_gen = self.on_issue_tailscale_pair_gen.clone();
        let phone_confirmed = phone_connection_confirmed(ts_status);

        let help_text = match ts_status {
            Some(s) if s.enabled => s
                .base_url
                .as_deref()
                .map(|url| format!("{url} 에서 안전하게 제공 중"))
                .unwrap_or_else(|| "Tailscale 보안 연결(HTTPS)이 켜져 있습니다.".to_string()),
            Some(s) if !s.is_available() => {
                "Tailscale 앱이 아직 확인되지 않았습니다. 아래 3단계 가이드를 확인하세요."
                    .to_string()
            }
            Some(_) => "기본값은 꺼짐입니다. 본인 tailnet에서만 안전하게 연결합니다.".to_string(),
            None if self.tailscale_error.is_some() => {
                "Tailscale 상태를 확인하지 못했습니다.".to_string()
            }
            None => "Tailscale 상태를 확인하는 중입니다.".to_string(),
        };

        let toggle_enabled =
            !self.tailscale_busy && ts_state != TailscaleServeState::Checking && ts_available;

        let toggle_btn_wrap = {
            let mut wrap = div()
                .flex_shrink_0()
                .child(Self::render_pill_button_with_probe(
                    SharedString::from("tailscale-toggle-btn"),
                    if ts_enabled {
                        "Tailscale 끄기"
                    } else {
                        "Tailscale 켜기"
                    },
                    toggle_enabled,
                    palette,
                    move |this, cx| {
                        this.on_tailscale_toggle_click(cx);
                    },
                    measure_slot,
                    cx,
                ));
            if let Some(slot) = measure_slot {
                let slot_btn = Rc::clone(slot);
                wrap = wrap.on_children_prepainted(move |children, _, _| {
                    slot_btn.borrow_mut().tailscale_toggle_btn_bounds = children.first().copied();
                });
            }
            wrap
        };

        section = section.child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2_5U))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(dim::legacy::D200))
                        .flex()
                        .flex_col()
                        .gap(px(space::legacy::PX3))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(space::S2U))
                                .child(
                                    div()
                                        .text_size(px(type_scale::legacy::T13_5))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(palette.fg))
                                        .child("Tailscale 원격 네트워크"),
                                )
                                .child(status_pill(
                                    palette,
                                    "●",
                                    ts_state.label_ko(),
                                    tailscale_state_tone(ts_state),
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T11_5))
                                .text_color(rgb(palette.fg3))
                                .child(help_text),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::S2U))
                        .flex_shrink_0()
                        .child(toggle_btn_wrap)
                        .when(ts_enabled, |row| {
                            row.child(Self::render_pill_button(
                                SharedString::from("tailscale-pair-btn"),
                                "Tailscale QR 생성",
                                !self.tailscale_busy,
                                palette,
                                move |this, cx| {
                                    let req_gen = this.begin_tailscale_pair_request(cx);
                                    if let Some(cb) = on_ts_pair_gen.as_ref() {
                                        cb(ISSUED_PAIR_SCOPE, req_gen);
                                    } else {
                                        on_ts_pair(ISSUED_PAIR_SCOPE);
                                    }
                                },
                                cx,
                            ))
                        }),
                ),
        );

        if let Some(probe) = self.vpn_probe.as_ref() {
            let (probe_label, probe_hint) = tailscale_probe_summary_ko(probe);

            let (probe_pill_label, probe_pill_tone) =
                tailscale_probe_badge_spec(ts_serve_ready, phone_confirmed, probe);

            section = section.child(
                div()
                    .w_full()
                    .min_w_0()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(dim::legacy::D180))
                            .text_size(px(type_scale::legacy::T11_5))
                            .text_color(rgb(palette.fg2))
                            .child(probe_label),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .flex_shrink_0()
                            .when_some(probe.tailscale_ipv4.as_ref(), |row, ip| {
                                row.child(
                                    div()
                                        .px(px(space::S2U))
                                        .py(px(space::legacy::PX2_5))
                                        .rounded(px(radius::PILL))
                                        .bg(rgb(palette.s2))
                                        .border_1()
                                        .border_color(rgba(palette.line))
                                        .text_size(px(type_scale::legacy::T10_5))
                                        .font_family(MONO_FONT_FAMILY)
                                        .text_color(rgb(palette.fg2))
                                        .child(ip.clone()),
                                )
                            })
                            .child(status_pill(palette, "●", probe_pill_label, probe_pill_tone)),
                    )
                    .when_some(probe_hint, |row, hint| {
                        row.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(px(type_scale::legacy::T11_5))
                                .text_color(palette.badge_colors(StatusTone::Needs).0)
                                .child(hint),
                        )
                    }),
            );
        }

        let single_ts_error = ts_status
            .and_then(|s| s.last_error.as_ref())
            .map(|err| format_tailscale_error_ko(&err.code, &err.message))
            .or_else(|| self.tailscale_error.clone());
        if let Some(err_msg) = single_ts_error {
            let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
            section = section.child(
                div()
                    .w_full()
                    .min_w_0()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(danger_fg)
                    .child(err_msg),
            );
        }

        section
    }

    fn render_setup_guide_step(
        spec: SetupGuideStepSpec,
        palette: &'static ThemePalette,
    ) -> gpui::Div {
        let mut step = div()
            .w_full()
            .min_w_0()
            .px(px(space::S3U))
            .py(px(space::S2_5U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .child(
                render_wrap_row_between_clamped()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(dim::legacy::D180))
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(spec.title),
                    )
                    .child(status_pill(
                        palette,
                        spec.pill_glyph,
                        spec.pill_label,
                        spec.pill_tone,
                    )),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.fg2))
                    .child(spec.description),
            );

        if !spec.actions.is_empty() {
            let mut row = div()
                .w_full()
                .min_w_0()
                .pt(px(space::S0_5U))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S2U));
            for action in spec.actions {
                row = row.child(action);
            }
            step = step.child(row);
        }

        step
    }

    fn render_setup_guide_card(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let ts_enabled = self.tailscale.as_ref().is_some_and(|s| s.enabled);
        let phone_confirmed = phone_connection_confirmed(self.tailscale.as_ref());
        let expanded = !ts_enabled || self.setup_guide_expanded_when_enabled;

        let step1_done = ts_enabled
            || self.vpn_probe.as_ref().is_some_and(|p| {
                p.running
                    .unwrap_or_else(|| p.connected || p.available == Some(true))
                    || p.connected
            });
        let step2_done = ts_enabled
            || self.tailscale.as_ref().and_then(|s| s.https_serve_enabled) == Some(true)
            || self
                .vpn_probe
                .as_ref()
                .is_some_and(|p| p.https_serve_enabled);

        let mut header_right = div()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S2U));
        if ts_enabled {
            header_right = header_right
                .child(if phone_confirmed {
                    status_pill(palette, "✓", "휴대폰 연결 확인됨", StatusTone::Done)
                } else {
                    status_pill(
                        palette,
                        "●",
                        "Mac 준비됨 · 휴대폰 확인 전",
                        StatusTone::Running,
                    )
                })
                .child(Self::render_pill_button(
                    SharedString::from("mobile-setup-guide-toggle"),
                    if self.setup_guide_expanded_when_enabled {
                        "가이드 접기"
                    } else {
                        "설정 가이드 보기"
                    },
                    true,
                    palette,
                    |this, cx| {
                        this.setup_guide_expanded_when_enabled =
                            !this.setup_guide_expanded_when_enabled;
                        cx.notify();
                    },
                    cx,
                ));
        } else {
            header_right =
                header_right.child(status_pill(palette, "●", "3단계 안내", StatusTone::Running));
        }

        let mut card = render_raised_card_column(palette).child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2_5U))
                .child(
                    render_fill_column_wide()
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T13_5))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.fg))
                                .child("휴대폰 연결 준비 가이드"),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T11_5))
                                .text_color(rgb(palette.fg3))
                                .child("처음 연결할 때 아래 3단계를 순서대로 확인해 주세요."),
                        ),
                )
                .child(header_right),
        );

        if expanded {
            let step1_actions = vec![Self::render_pill_button(
                SharedString::from("mobile-guide-download-ts"),
                "Tailscale 다운로드 열기",
                true,
                palette,
                |_, cx| {
                    cx.open_url("https://tailscale.com/download");
                },
                cx,
            )];
            let step2_actions = vec![
                Self::render_pill_button(
                    SharedString::from("mobile-guide-open-dns"),
                    "Tailscale DNS 설정 열기",
                    true,
                    palette,
                    |_, cx| {
                        cx.open_url("https://login.tailscale.com/admin/dns");
                    },
                    cx,
                ),
                Self::render_pill_button(
                    SharedString::from("mobile-guide-recheck"),
                    if self.loading {
                        "확인 중…"
                    } else {
                        "다시 확인"
                    },
                    !self.loading,
                    palette,
                    |this, cx| {
                        this.trigger_manual_refresh(cx);
                    },
                    cx,
                ),
            ];

            card = card
                .child(Self::render_setup_guide_step(
                    SetupGuideStepSpec {
                        title: "1단계 · Tailscale 설치 및 로그인",
                        pill_glyph: if step1_done { "✓" } else { "●" },
                        pill_label: if step1_done { "완료" } else { "필요" },
                        pill_tone: if step1_done {
                            StatusTone::Done
                        } else {
                            StatusTone::Needs
                        },
                        description: "Mac과 휴대폰에 Tailscale 앱을 설치하고 같은 계정으로 로그인하세요.",
                        actions: step1_actions,
                    },
                    palette,
                ))
                .child(Self::render_setup_guide_step(
                    SetupGuideStepSpec {
                        title: "2단계 · Tailscale 관리 페이지에서 HTTPS 켜기 (최초 1회)",
                        pill_glyph: if step2_done { "✓" } else { "●" },
                        pill_label: if step2_done { "완료" } else { "설정 필요" },
                        pill_tone: if step2_done {
                            StatusTone::Done
                        } else {
                            StatusTone::Needs
                        },
                        description: "Tailscale 관리 콘솔 → DNS 메뉴에서 'MagicDNS'와 'HTTPS Certificates'를 켜세요. (무료·최초 1회)",
                        actions: step2_actions,
                    },
                    palette,
                ))
                .child(Self::render_setup_guide_step(
                    SetupGuideStepSpec {
                        title: "3단계 · Tailscale 켜기 → QR 스캔",
                        pill_glyph: if phone_confirmed { "✓" } else { "●" },
                        pill_label: if phone_confirmed {
                            "휴대폰 연결 확인됨"
                        } else if ts_enabled {
                            "스캔 대기 중"
                        } else {
                            "대기 중"
                        },
                        pill_tone: if phone_confirmed {
                            StatusTone::Done
                        } else if ts_enabled {
                            StatusTone::Running
                        } else {
                            StatusTone::Idle
                        },
                        description: "'Tailscale 켜기'를 누르면 https://*.ts.net 보안 QR 코드가 만들어집니다. 휴대폰의 Nara 앱으로 스캔하세요.",
                        actions: Vec::new(),
                    },
                    palette,
                ));
        }

        card
    }

    fn render_network_addresses_section(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let ts_enabled = self.tailscale.as_ref().is_some_and(|s| s.enabled);
        let network_listening = self.network.listening == NetworkListeningMode::Network
            || self.network.enabled
            || ts_enabled;
        let addresses: &[NetworkAddress] =
            if (self.network.enabled || network_listening) && !self.network.addresses.is_empty() {
                &self.network.addresses
            } else if !self.network.candidates.is_empty() {
                &self.network.candidates
            } else {
                &self.network.addresses
            };

        let listening_label = if network_listening {
            "네트워크 열림"
        } else {
            "로컬 전용 (127.0.0.1)"
        };
        let password_label = if self.network.password_set {
            "비밀번호 설정됨"
        } else {
            "비밀번호 미설정"
        };

        let mut cards = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .gap(px(space::S2U));

        for (ix, addr) in addresses.iter().enumerate() {
            let url_copy = addr.url.clone();
            let live = self.network.enabled
                || addr.kind == NetworkAddressKind::Local
                || (addr.kind == NetworkAddressKind::Vpn && ts_enabled);
            cards = cards.child(
                div()
                    .id(SharedString::from(format!("net-addr-{ix}")))
                    .flex_1()
                    .min_w(px(dim::legacy::D200))
                    .max_w_full()
                    .p(px(space::legacy::PX11))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .when(!live, |d| d.opacity(opacity::legacy::O0_65))
                    .hover(|s| s.bg(rgb(palette.s2)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.copy_text(url_copy.clone(), "접속 주소를", cx);
                    }))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .child(status_pill(
                                palette,
                                "●",
                                addr.kind.label_ko(),
                                if live {
                                    StatusTone::Done
                                } else {
                                    StatusTone::Idle
                                },
                            ))
                            .when(!addr.label.is_empty(), |row| {
                                row.child(
                                    div()
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg3))
                                        .child(addr.label.clone()),
                                )
                            }),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_family(MONO_FONT_FAMILY)
                            .text_color(rgb(palette.fg))
                            .truncate()
                            .child(addr.url.clone()),
                    ),
            );
        }

        let mut section = render_raised_card_column(palette).child(
            render_wrap_row_between_clamped()
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T13_5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.fg))
                        .child("네트워크 접속 상태"),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .child(status_pill(
                            palette,
                            "●",
                            listening_label,
                            if network_listening {
                                StatusTone::Done
                            } else {
                                StatusTone::Idle
                            },
                        ))
                        .child(status_pill(
                            palette,
                            "●",
                            password_label,
                            if self.network.password_set {
                                StatusTone::Done
                            } else {
                                StatusTone::Needs
                            },
                        )),
                ),
        );

        if addresses.is_empty() {
            section = section.child(
                div()
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.fg3))
                    .child(format!(
                        "로컬 리스너 포트 {}에서 대기 중입니다. 상단 QR 발급으로 모바일 앱을 바로 연결할 수 있습니다.",
                        self.network.port
                    )),
            );
        } else {
            section = section.child(cards);
        }

        section
    }

    fn render_device_row(
        &self,
        ix: usize,
        device: &RemoteDevice,
        now_secs: i64,
        palette: &'static ThemePalette,
        measure_slot: Option<&Rc<std::cell::RefCell<MobilePairingMeasuredBounds>>>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let on_revoke = self.callbacks.on_revoke_device.clone();
        let dev_id = device.id.clone();
        let display_name = parse_device_display_name(&device.label);
        let seen_ko = format_relative_time_ko(&device.last_seen_at, now_secs);
        let created_ko = format_relative_time_ko(&device.created_at, now_secs);
        let addr_label = device
            .address
            .as_deref()
            .or(device.bound_host.as_deref())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("직접 페어링");
        let meta = format!("{addr_label} · 최근 접속 {seen_ko} · 연결 {created_ko}");
        let meta_for_probe = meta.clone();

        let mut info_col = div()
            .flex_1()
            .min_w(px(dim::legacy::D180))
            .max_w_full()
            .flex()
            .flex_col()
            .gap(px(space::legacy::PX3))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .min_w(px(dim::legacy::D120))
                            .max_w_full()
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(display_name),
                    )
                    .when(device.current, |row| {
                        row.child(status_pill(palette, "●", "현재 기기", StatusTone::Done))
                    })
                    .child(render_device_scope_pill(
                        palette,
                        device.scope.as_deref(),
                        crate::ui_components::nara::NaraDisplayLang::Ko,
                    ))
                    .when(device.biometric_key_registered, |row| {
                        row.child(status_pill(palette, "✓", "생체인증", StatusTone::Done))
                    }),
            )
            .child(
                div()
                    .w_full()
                    .min_w(px(dim::legacy::D160))
                    .max_w_full()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::legacy::LH_16_5))
                    .text_color(rgb(palette.fg3))
                    .child(meta),
            );

        if let Some(slot) = measure_slot {
            let slot_meta = Rc::clone(slot);
            info_col = info_col.on_children_prepainted(move |children, _, _| {
                if let Some(meta_bounds) = children.get(1).copied() {
                    let mut guard = slot_meta.borrow_mut();
                    guard.device_meta_bounds.push(meta_bounds);
                    guard.device_meta_texts.push(meta_for_probe.clone());
                }
            });
        }

        let mut row = div()
            .w_full()
            .min_w_0()
            .px(px(space::S3U))
            .py(px(space::S2_5U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2_5U))
            .child(info_col)
            .when(!self.network.remote, |row| {
                row.child(
                    div()
                        .id(SharedString::from(format!("mobile-revoke-device-{ix}")))
                        .flex_shrink_0()
                        .px(px(space::S2_5U))
                        .py(px(space::legacy::PX5))
                        .rounded(px(radius::MD))
                        .bg(danger_bg)
                        .border_1()
                        .border_color(danger_border)
                        .text_size(px(type_scale::legacy::T11_5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(danger_fg)
                        .whitespace_nowrap()
                        .when(!self.devices_busy, |d| {
                            d.cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.devices_busy = true;
                                    this.loading = false;
                                    this.clear_network_refresh_in_flight();
                                    cx.notify();
                                    on_revoke(dev_id.clone());
                                }))
                        })
                        .when(self.devices_busy, |d| {
                            d.bg(rgb(palette.s2)).text_color(rgb(palette.text_disabled))
                        })
                        .child("연결 해제"),
                )
            });

        if let Some(slot) = measure_slot {
            let slot_row = Rc::clone(slot);
            row = row.on_children_prepainted(move |children, _, _| {
                slot_row.borrow_mut().device_row_children.push(children);
            });
        }
        row
    }

    fn render_pending_requests_section(
        &self,
        palette: &'static ThemePalette,
        now_secs: i64,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        if self.pending_requests.is_empty() {
            if has_dismissed_open_pairing(
                self.tailscale.as_ref(),
                &self.dismissed_pending_request_ids,
            ) {
                return Some(
                    render_raised_card_column(palette).child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(space::S1U))
                            .child(
                                render_wrap_row_between_clamped()
                                    .child(
                                        div()
                                            .text_size(px(type_scale::legacy::T13_5))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(palette.fg))
                                            .child("화면에서 닫음 · 서버에 열린 코드 있음"),
                                    )
                                    .child(status_pill(
                                        palette,
                                        "!",
                                        "열린 코드 유지",
                                        StatusTone::Needs,
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .text_color(rgb(palette.fg3))
                                    .child(
                                        "표시하던 페어링 코드를 화면에서 닫았지만 서버에는 열린 코드가 아직 남아 있을 수 있습니다. 닫기는 취소나 승인이 아닙니다.",
                                    ),
                            ),
                    ),
                );
            }
            if has_open_pairing_without_detail(self.tailscale.as_ref()) {
                return Some(
                    render_raised_card_column(palette).child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(space::S1U))
                            .child(
                                render_wrap_row_between_clamped()
                                    .child(
                                        div()
                                            .text_size(px(type_scale::legacy::T13_5))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(palette.fg))
                                            .child("열린 요청 있음 · 상세 확인 불가"),
                                    )
                                    .child(status_pill(
                                        palette,
                                        "!",
                                        "상세 미제공",
                                        StatusTone::Needs,
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .text_color(rgb(palette.fg3))
                                    .child(
                                        "서버가 열린 연결 요청 상태(pairing_open)를 알렸지만 기기·범위·만료 정보는 아직 내려주지 않았습니다. 자동 승인이나 취소는 실행하지 않습니다.",
                                    ),
                            ),
                    ),
                );
            }
            return None;
        }
        let lang = self.display_lang;
        let is_remote = self.network.remote;
        let mut section = render_raised_card_column(palette).child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(space::S0_5U))
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T13_5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.fg))
                        .child(format!(
                            "대기 중인 연결 요청 ({})",
                            self.pending_requests.len()
                        )),
                )
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T11_5))
                        .text_color(rgb(palette.fg3))
                        .child(if is_remote {
                            "읽기 전용 세션에서는 요청을 확인할 수만 있으며 승인이나 취소를 실행할 수 없습니다."
                        } else {
                            "닫기·거절·만료는 승인 처리가 아닙니다. 한 요청을 닫아도 다른 기기 요청은 남습니다."
                        }),
                ),
        );

        for (ix, req) in self.pending_requests.iter().enumerate() {
            let expired = req.is_expired(now_secs);
            let ttl_label = format_remaining_ttl_ko(req.expires_at_secs, now_secs);
            let is_code_only = req.device_label.trim().is_empty();
            let display_name = if is_code_only {
                format_code_only_request_label(&req.id, lang)
            } else {
                format_remote_device_name(&req.device_label, lang)
            };
            let req_id = req.id.clone();
            let row = div()
                .id(SharedString::from(format!("mobile-pending-request-{ix}")))
                .w_full()
                .min_w_0()
                .px(px(space::S3U))
                .py(px(space::S2_5U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.sunk))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2_5U))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(dim::legacy::D180))
                        .flex()
                        .flex_col()
                        .gap(px(space::S1U))
                        .child(
                            render_wrap_row_tight_clamped()
                                .child(
                                    div()
                                        .min_w_0()
                                        .max_w_full()
                                        .text_size(px(type_scale::UI))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .child(display_name),
                                )
                                .child(render_device_scope_pill(
                                    palette,
                                    Some(req.scope.as_str()),
                                    lang,
                                ))
                                .child(status_pill(
                                    palette,
                                    "⏱",
                                    ttl_label,
                                    if expired {
                                        StatusTone::Failed
                                    } else {
                                        StatusTone::Idle
                                    },
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .child(if expired {
                                    if is_code_only {
                                        "만료된 발급 코드입니다. 자동 승인되지 않습니다.".to_string()
                                    } else {
                                        "만료된 요청입니다. 자동 승인되지 않습니다.".to_string()
                                    }
                                } else if is_code_only {
                                    format!(
                                        "{} · 기기별 승인 요청이 아닌 발급 코드입니다. 서버 취소 불가(화면 닫기만 가능).",
                                        req.scope.description_ko()
                                    )
                                } else {
                                    req.scope.description_ko().to_string()
                                }),
                        ),
                )
                .when(!is_remote, |row| {
                    row.child(Self::render_pill_button(
                        SharedString::from(format!("mobile-dismiss-pending-request-{ix}")),
                        "닫기",
                        true,
                        palette,
                        move |this, cx| {
                            this.dismiss_pending_request(&req_id, cx);
                        },
                        cx,
                    ))
                });
            section = section.child(row);
        }

        Some(section)
    }

    fn render_devices_section(
        &self,
        palette: &'static ThemePalette,
        now_secs: i64,
        measure_slot: Option<&Rc<std::cell::RefCell<MobilePairingMeasuredBounds>>>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let on_revoke_all = self.callbacks.on_revoke_all_devices.clone();
        let count = self.network.devices.len();

        let mut section = render_raised_card_column(palette)
            .child(
                render_wrap_row_between_clamped()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(space::S0_5U))
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T13_5))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(format!("연결된 기기 ({count})")),
                            )
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .text_color(rgb(palette.fg3))
                                    .child("페어링된 모바일 앱과 원격 세션을 개별 또는 일괄 해제할 수 있습니다."),
                            ),
                    )
                    .when(count > 0 && !self.network.remote, |header| {
                        header.child(
                            div()
                                .id("mobile-revoke-all-devices")
                                .flex_shrink_0()
                                .px(px(space::S2_5U))
                                .py(px(space::legacy::PX5_5))
                                .rounded(px(radius::MD))
                                .bg(danger_bg)
                                .border_1()
                                .border_color(danger_border)
                                .text_size(px(type_scale::legacy::T11_5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(danger_fg)
                                .whitespace_nowrap()
                                .when(!self.devices_busy, |d| {
                                    d.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                                        this.devices_busy = true;
                                        this.loading = false;
                                        this.clear_network_refresh_in_flight();
                                        cx.notify();
                                        on_revoke_all();
                                    }))
                                })
                                .when(self.devices_busy, |d| d.opacity(opacity::MUTED))
                                .child("모두 로그아웃"),
                        )
                    }),
            );

        if self.network.devices.is_empty() {
            section = section.child(
                div()
                    .w_full()
                    .min_w_0()
                    .px(px(space::S3U))
                    .py(px(space::S2_5U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.fg3))
                    .child("연결된 모바일 또는 원격 기기가 없습니다."),
            );
        } else {
            for (ix, device) in self.network.devices.iter().enumerate() {
                section = section.child(self.render_device_row(
                    ix,
                    device,
                    now_secs,
                    palette,
                    measure_slot,
                    cx,
                ));
            }
        }

        section
    }
}

impl Render for MobilePairingView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme_mode);
        let max_modal_h =
            (window.viewport_size().height - px(space::S8U)).max(px(dim::legacy::D240));
        let now_secs = self.current_unix_secs();
        let on_close = self.callbacks.on_close.clone();

        let header = div()
            .id("mobile-pairing-header")
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .px(px(space::S5U))
            .py(px(space::S4U))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S3U))
            .child(
                div()
                    .flex_1()
                    .min_w(px(dim::legacy::D200))
                    .flex()
                    .items_center()
                    .gap(px(space::S2_5U))
                    .child(
                        div()
                            .size(px(component_size::LEADING_ICON_TILE_SIZE))
                            .flex_shrink_0()
                            .rounded(px(radius::LG))
                            .bg(palette.tint_bg(palette.ember))
                            .border_1()
                            .border_color(palette.tint_border(palette.ember))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon_svg(
                                IconName::Link,
                                15.0,
                                Hsla::from(rgb(palette.ember)),
                            )),
                    )
                    .child(
                        render_fill_column_compact()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(space::S2U))
                                    .child(
                                        div()
                                            .text_size(px(type_scale::TITLE))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(palette.fg))
                                            .child("모바일 기기 연결"),
                                    )
                                    .child(status_pill(
                                        palette,
                                        "●",
                                        format!("기기 {}대", self.network.devices.len()),
                                        if self.network.devices.is_empty() {
                                            StatusTone::Idle
                                        } else {
                                            StatusTone::Done
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .text_color(rgb(palette.fg3))
                                    .child("QR 코드 페어링, Tailscale HTTPS, 연결된 모바일 기기를 한곳에서 관리합니다."),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S2U))
                    .flex_shrink_0()
                    .child(Self::render_pill_button(
                        SharedString::from("mobile-pairing-refresh"),
                        if self.loading { "불러오는 중…" } else { "새로고침" },
                        !self.loading,
                        palette,
                        |this, cx| {
                            this.trigger_manual_refresh(cx);
                        },
                        cx,
                    ))
                    .child(
                        crate::ui_components::render_modal_close_button(
                            "mobile-pairing-close",
                            "닫기",
                            palette,
                        )
                        .on_click(move |_, _, _| on_close()),
                    ),
            );

        let mut body_col = div()
            .w_full()
            .min_w_0()
            .px(px(space::S5U))
            .py(px(space::S4U))
            .flex()
            .flex_col()
            .gap(px(space::S3_5U));

        if let Some(err) = self.error_message.as_deref() {
            let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
            body_col = body_col.child(
                div()
                    .w_full()
                    .min_w_0()
                    .px(px(space::S3U))
                    .py(px(space::legacy::PX9))
                    .rounded(px(radius::LG))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(danger_fg)
                    .child(err.to_string()),
            );
        }

        let auto_notice = (self.auto_refresh_failure_count >= AUTO_REFRESH_ERROR_THRESHOLD)
            .then_some(self.auto_refresh_error.as_deref())
            .flatten()
            .map(|err| {
                format!(
                    "자동 확인 실패 ({}회 연속): {err}",
                    self.auto_refresh_failure_count
                )
            });
        let status_banner_text = match (self.status_banner.as_deref(), auto_notice.as_deref()) {
            (Some(banner), Some(notice)) => Some(format!("{banner} · {notice}")),
            (Some(banner), None) => Some(banner.to_string()),
            (None, Some(notice)) => Some(notice.to_string()),
            (None, None) => None,
        };
        if let Some(banner) = status_banner_text {
            body_col = body_col.child(
                div()
                    .w_full()
                    .min_w_0()
                    .px(px(space::S3U))
                    .py(px(space::legacy::PX9))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(palette.active_border())
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg))
                    .child(banner),
            );
        }

        let shared_measure = self.layout_observer.as_ref().map(|_| {
            Rc::new(std::cell::RefCell::new(
                MobilePairingMeasuredBounds::default(),
            ))
        });

        body_col = body_col
            .children(self.render_pending_requests_section(palette, now_secs, cx))
            .child(self.render_local_pairing_section(
                palette,
                now_secs,
                shared_measure.as_ref(),
                cx,
            ))
            .child(self.render_tailscale_section(palette, shared_measure.as_ref(), cx))
            .child(self.render_setup_guide_card(palette, cx))
            .child(self.render_network_addresses_section(palette, cx))
            .child(self.render_devices_section(palette, now_secs, shared_measure.as_ref(), cx));

        if let Some(ref slot) = shared_measure {
            let slot_sections = Rc::clone(slot);
            body_col = body_col.on_children_prepainted(move |children, _, _| {
                slot_sections.borrow_mut().body_sections = children;
            });
        }

        let scroll_content = if let Some(ref slot) = shared_measure {
            let slot_scroll = Rc::clone(slot);
            div()
                .w_full()
                .min_w_0()
                .on_children_prepainted(move |children, _, _| {
                    slot_scroll.borrow_mut().scroll_children = children;
                })
                .child(body_col)
        } else {
            div().w_full().min_w_0().child(body_col)
        };

        let scroll =
            render_block_scroll_viewport("mobile-pairing-scroll", &self.scroll, scroll_content);

        let observer = self.layout_observer.clone();
        let inner_layout = div()
            .w_full()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .when_some(observer.zip(shared_measure), |d, (obs, slot)| {
                d.on_children_prepainted(move |children, _, _| {
                    let mut snap = slot.borrow().clone();
                    snap.modal_children = children;
                    obs(snap);
                })
            })
            .child(header)
            .child(scroll);

        div()
            .id("mobile-pairing-modal")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .w_full()
            .max_w(px(dim::legacy::D760))
            .max_h(max_modal_h)
            .min_w_0()
            .min_h_0()
            .rounded(px(radius::XXL))
            .bg(rgb(palette.bg))
            .shadow(palette.lift_3())
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(inner_layout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_version_specs_and_function_module_capacities_match_iso_18004() {
        for spec in VERSION_SPECS_M {
            let canvas = QrCanvas::new(spec.version);
            let mut c = QrCanvas {
                size: canvas.size,
                modules: canvas.modules,
                is_function: canvas.is_function,
            };
            c.place_function_patterns(spec.version);
            let data_module_count = c.is_function.iter().filter(|&&f| !f).count();
            assert_eq!(
                data_module_count / 8,
                spec.total_codewords,
                "version {} byte capacity mismatch",
                spec.version
            );
            assert_eq!(
                spec.g1_blocks * (spec.g1_data + spec.ec_per_block)
                    + spec.g2_blocks * (spec.g2_data + spec.ec_per_block),
                spec.total_codewords,
                "version {} block sum mismatch",
                spec.version
            );
        }
        for spec in VERSION_SPECS_L_HIGH {
            assert_eq!(
                spec.g1_blocks * (spec.g1_data + spec.ec_per_block)
                    + spec.g2_blocks * (spec.g2_data + spec.ec_per_block),
                spec.total_codewords
            );
        }
    }

    #[test]
    fn qr_encoder_encodes_short_and_pairing_uri_with_valid_finders_and_rs_ecc() {
        let short_qr = encode_byte_qr(b"hello").expect("encode hello");
        assert_eq!(short_qr.version, 1);
        assert_eq!(short_qr.size, 21);

        let uri = b"agentflow://pair?host=http%3A%2F%2F127.0.0.1%3A4317&code=afp_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef&env=env-1234&version=0.7.10";
        let qr = encode_byte_qr(uri).expect("encode pairing uri");
        assert!(qr.version >= 8);
        assert_eq!(qr.size, qr.version * 4 + 17);

        for (top, left) in [(0, 0), (0, qr.size - 7), (qr.size - 7, 0)] {
            for r in 0..7 {
                for c in 0..7 {
                    let expected = r == 0
                        || r == 6
                        || c == 0
                        || c == 6
                        || ((2..=4).contains(&r) && (2..=4).contains(&c));
                    assert_eq!(qr.get(top + r, left + c), expected);
                }
            }
        }
        assert!(qr.get(4 * qr.version + 9, 8));

        let spec = select_version_spec(b"hello".len()).expect("spec");
        let data = encode_data_codewords(b"hello", spec);
        let ecc = rs_compute_ecc(&data, spec.ec_per_block);
        let mut combined = data;
        combined.extend_from_slice(&ecc);
        let syndrome_rem = rs_compute_ecc(&combined, spec.ec_per_block);
        assert!(syndrome_rem.iter().all(|&b| b == 0));

        assert_eq!(encode_byte_qr(b""), Err(QrEncodeError::EmptyPayload));
        assert_eq!(
            encode_byte_qr(&vec![b'a'; 1000]),
            Err(QrEncodeError::PayloadTooLarge(1000))
        );
    }

    #[test]
    fn rfc3339_expiry_ttl_and_device_display_names_format_correctly() {
        let base = parse_rfc3339_unix_secs("2026-11-30T00:00:00.000Z").expect("base ts");
        let exp = "2026-11-30T00:02:05.000Z";
        let exp_secs = parse_rfc3339_unix_secs(exp);
        assert_eq!(
            format_remaining_ttl_ko(exp_secs, base),
            "남은 유효 시간 2분 05초"
        );
        assert_eq!(
            format_remaining_ttl_ko(exp_secs, base + 125),
            "만료됨 · 새 QR을 발급하세요"
        );
        assert_eq!(format_remaining_ttl_ko(None, base), "유효 시간 확인 불가");
        assert_eq!(
            format_relative_time_ko("2026-11-30T00:00:00.000Z", base + 180),
            "3분 전"
        );
        assert_eq!(
            parse_device_display_name(
                "Mozilla/5.0 (iPhone; CPU iPhone OS 19_1 like Mac OS X) Safari/605.1.15"
            ),
            "iPhone · Safari"
        );
        assert_eq!(parse_device_display_name("My Pixel 9"), "My Pixel 9");
        assert!(is_loopback_base_url("http://127.0.0.1:4317"));
        assert!(is_loopback_base_url("http://localhost:4317"));
        assert!(is_loopback_base_url("http://[::1]:4317"));
        assert!(!is_loopback_base_url("https://desk-mac.tailnet.ts.net"));
    }

    #[test]
    fn format_tailscale_error_ko_maps_known_codes_and_fallback() {
        let known_codes = [
            "tailscale_not_installed",
            "tailscale_needs_login",
            "tailscale_not_running",
            "tailscale_https_disabled",
            "tailscale_magicdns_missing",
            "tailscale_route_in_use",
            "tailscale_serve_failed",
            "tailscale_timeout",
            "tailscale_status_failed",
            "tailscale_not_enabled",
            "tailscale_unavailable",
        ];
        for code in known_codes {
            let msg = format_tailscale_error_ko(code, "raw english message");
            assert!(
                !msg.contains(code),
                "known code {code} should not leak raw code in Korean copy: {msg}"
            );
            assert!(
                !msg.contains("raw english message"),
                "known code {code} should use plain Korean instead of raw English: {msg}"
            );
            assert!(
                msg.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
                "known code {code} output must contain Korean: {msg}"
            );
        }

        assert!(format_tailscale_error_ko("tailscale_not_installed", "").contains("설치"));
        assert!(format_tailscale_error_ko("tailscale_needs_login", "").contains("로그인"));
        assert!(format_tailscale_error_ko("tailscale_not_running", "").contains("켜지지"));
        assert!(
            format_tailscale_error_ko("tailscale_https_disabled", "")
                .contains("HTTPS Certificates")
        );
        assert!(format_tailscale_error_ko("tailscale_magicdns_missing", "").contains("MagicDNS"));
        assert!(format_tailscale_error_ko("tailscale_route_in_use", "").contains("443"));
        assert!(format_tailscale_error_ko("tailscale_serve_failed", "").contains("보안 연결"));
        assert!(format_tailscale_error_ko("tailscale_timeout", "").contains("시간이 초과"));
        assert!(format_tailscale_error_ko("tailscale_status_failed", "").contains("상태"));

        let fallback = format_tailscale_error_ko("unknown_code", "custom detail");
        assert!(fallback.contains("Tailscale 연결 중 오류가 발생했습니다"));
        assert!(fallback.contains("custom detail"));
        assert!(!fallback.contains("unknown_code"));

        let empty_fallback = format_tailscale_error_ko("unknown_code", "   ");
        assert_eq!(
            empty_fallback,
            "Tailscale 연결 중 오류가 발생했습니다. 잠시 후 다시 시도해 주세요."
        );

        let raw_json_err = format_tailscale_raw_error_ko(
            "http error 409: {\"error\":{\"code\":\"tailscale_needs_login\",\"message\":\"Tailscale requires sign-in.\"}}",
        );
        assert_eq!(
            raw_json_err,
            format_tailscale_error_ko("tailscale_needs_login", "Tailscale requires sign-in.")
        );
    }

    const GOLDEN_PAIR_URI: &str = "agentflow://pair?host=https%3A%2F%2Fmacbookpro.tail64535c.ts.net&code=afp_test_0123456789abcdef&env=env-test-1&version=0.1.0&scope=mobile%3Astandard&expiresAt=1764460800000";
    const GOLDEN_EXPIRES_AT: &str = "2026-11-30T00:00:00.000Z";

    fn golden_tailscale_pair() -> TailscalePairResponse {
        TailscalePairResponse {
            pair_id: "pair-golden".to_string(),
            code: "afp_test_0123456789abcdef".to_string(),
            qr_uri: "afdesk-pair://v1?url=https%3A%2F%2Fmacbookpro.tail64535c.ts.net&code=afp_test_0123456789abcdef&env=env-test-1".to_string(),
            pair_uri: Some(GOLDEN_PAIR_URI.to_string()),
            base_url: Some("https://macbookpro.tail64535c.ts.net".to_string()),
            scope: MobileScope::MobileStandard,
            host: "macbookpro.tail64535c.ts.net".to_string(),
            expires_at: GOLDEN_EXPIRES_AT.to_string(),
            ..TailscalePairResponse::default()
        }
    }

    fn golden_mobile_pair() -> MobilePairResponse {
        MobilePairResponse {
            recommended_base_url: "https://macbookpro.tail64535c.ts.net".to_string(),
            pair_uri: GOLDEN_PAIR_URI.to_string(),
            code: "afp_test_0123456789abcdef".to_string(),
            expires_at: GOLDEN_EXPIRES_AT.to_string(),
            environment_id: "env-test-1".to_string(),
            loopback_only: Some(false),
            ..MobilePairResponse::default()
        }
    }

    fn scannable(issuance: PairingIssuance) -> ScannableIssuance {
        match issuance {
            PairingIssuance::Scannable(active) => active,
            PairingIssuance::LoopbackOnly(_) => panic!("expected a scannable issuance"),
        }
    }

    #[test]
    fn mobile_pairing_issuance_qr_payload_equals_copied_link_and_shows_golden_sas() {
        let exp = parse_rfc3339_unix_secs(GOLDEN_EXPIRES_AT).expect("golden expiry");
        let live_now = exp - 60;
        for (expected_source, issuance) in [
            (
                IssuanceSource::Tailscale,
                issuance_from_tailscale_pair(&golden_tailscale_pair()).expect("tailscale issuance"),
            ),
            (
                IssuanceSource::Local,
                issuance_from_mobile_pair(golden_mobile_pair(), true).expect("local issuance"),
            ),
        ] {
            let copied_link =
                copyable_issuance_text(Some(&issuance), IssuanceCopyTarget::Link, live_now)
                    .expect("live link copy");
            let copied_code =
                copyable_issuance_text(Some(&issuance), IssuanceCopyTarget::ManualCode, live_now)
                    .expect("live manual code copy");
            let active = scannable(issuance);
            assert_eq!(active.source, expected_source);
            assert_eq!(copied_link, GOLDEN_PAIR_URI);
            assert_eq!(active.pair_uri, GOLDEN_PAIR_URI);
            assert_eq!(
                active.qr,
                encode_byte_qr(copied_link.as_bytes()).expect("encode copied link"),
                "QR payload must be byte-identical to the copied link"
            );
            assert_eq!(copied_code, "afp_test_0123456789abcdef");
            assert_eq!(active.verification_code, "9ED \u{2014} CA4");
            assert_eq!(active.host, "https://macbookpro.tail64535c.ts.net");
            assert_eq!(active.scope, MobileScope::MobileStandard);
            assert_eq!(active.expires_at_secs, Some(exp));
            assert!(!format!("{active:?}").contains("afp_test"));
        }

        let server_sas = TailscalePairResponse {
            verification_code: Some("0AB \u{2014} CDE".to_string()),
            ..golden_tailscale_pair()
        };
        let preferred = scannable(issuance_from_tailscale_pair(&server_sas).expect("issuance"));
        assert_eq!(preferred.verification_code, "0AB \u{2014} CDE");
        assert_eq!(preferred.pair_uri, GOLDEN_PAIR_URI);
    }

    #[test]
    fn mobile_pairing_expired_issuance_disables_qr_and_copy_buttons() {
        let issuance =
            issuance_from_tailscale_pair(&golden_tailscale_pair()).expect("tailscale issuance");
        let exp = parse_rfc3339_unix_secs(GOLDEN_EXPIRES_AT).expect("golden expiry");
        let active = scannable(issuance.clone());
        assert!(!active.is_expired(exp - 1));
        assert!(active.is_expired(exp));
        assert!(active.is_expired(exp + 600));
        for target in [IssuanceCopyTarget::Link, IssuanceCopyTarget::ManualCode] {
            assert!(copyable_issuance_text(Some(&issuance), target, exp - 1).is_some());
            assert_eq!(copyable_issuance_text(Some(&issuance), target, exp), None);
            assert_eq!(copyable_issuance_text(None, target, exp - 1), None);
        }
        assert_eq!(
            format_remaining_ttl_ko(active.expires_at_secs, exp),
            "만료됨 · 새 QR을 발급하세요"
        );

        let uri_expiry_only = TailscalePairResponse {
            expires_at: String::new(),
            ..golden_tailscale_pair()
        };
        let from_uri = scannable(issuance_from_tailscale_pair(&uri_expiry_only).expect("issuance"));
        assert_eq!(from_uri.expires_at_secs, Some(1_764_460_800));
        assert!(from_uri.is_expired(1_764_460_800));

        let loopback = issuance_from_mobile_pair(
            MobilePairResponse {
                recommended_base_url: "http://127.0.0.1:4317".to_string(),
                loopback_only: Some(true),
                ..golden_mobile_pair()
            },
            false,
        )
        .expect("loopback issuance");
        assert!(matches!(loopback, PairingIssuance::LoopbackOnly(_)));
        assert_eq!(
            copyable_issuance_text(Some(&loopback), IssuanceCopyTarget::Link, exp - 1),
            None
        );
    }

    #[test]
    fn mobile_pairing_missing_canonical_uri_fails_closed_without_divergent_qr() {
        let no_pair_uri = TailscalePairResponse {
            pair_uri: None,
            ..golden_tailscale_pair()
        };
        assert_eq!(
            issuance_from_tailscale_pair(&no_pair_uri),
            Err(IssuanceBuildError::MissingPairUri)
        );
        let legacy_only = TailscalePairResponse {
            pair_uri: Some(golden_tailscale_pair().qr_uri),
            ..golden_tailscale_pair()
        };
        assert_eq!(
            issuance_from_tailscale_pair(&legacy_only),
            Err(IssuanceBuildError::MissingPairUri)
        );
        assert_eq!(
            issuance_from_mobile_pair(
                MobilePairResponse {
                    pair_uri: String::new(),
                    ..golden_mobile_pair()
                },
                true,
            ),
            Err(IssuanceBuildError::MissingPairUri)
        );
        assert!(
            IssuanceBuildError::MissingPairUri
                .message_ko()
                .contains("연결 링크")
        );
    }

    #[test]
    fn mobile_pairing_issues_standard_scope_only_with_single_description() {
        assert_eq!(ISSUED_PAIR_SCOPE, MobileScope::MobileStandard);
        assert_eq!(
            ISSUED_PAIR_SCOPE.description_ko(),
            "이 휴대폰에서 조회·승인할 수 있어요"
        );
        let legacy_readonly = TailscalePairResponse {
            pair_uri: Some(GOLDEN_PAIR_URI.replace("mobile%3Astandard", "mobile%3Areadonly")),
            ..golden_tailscale_pair()
        };
        let readonly = scannable(issuance_from_tailscale_pair(&legacy_readonly).expect("issuance"));
        assert_eq!(readonly.scope, MobileScope::MobileReadonly);
        assert_ne!(readonly.verification_code, "9ED \u{2014} CA4");

        let prod_source = include_str!("mobile_pairing_view.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap_or("");
        for removed in [
            "권한 범위",
            "render_scope_chip",
            "pair-scope-",
            "selected_scope",
            "MobileScope::MobileReadonly, palette",
            "2분간",
            "\"Serve HTTPS\"",
            "\"원격 연결 준비됨\"",
            "\"연결 준비됨\"",
            "URI 복사",
        ] {
            assert!(
                !prod_source.contains(removed),
                "production view must not contain {removed}"
            );
        }
        assert!(prod_source.contains("\"휴대폰과 대조할 코드:\""));
        assert!(prod_source.contains("\"연결 링크 복사\""));
        assert!(prod_source.contains("\"수동 교환 코드 복사\""));
        assert!(prod_source.contains("\"HTTPS 사용 가능\""));
    }

    #[test]
    fn mobile_pairing_probe_badge_separates_mac_serve_from_phone_confirmation() {
        assert!(should_accept_request_gen(3, 3));
        assert!(should_accept_request_gen(3, 0));
        assert!(!should_accept_request_gen(3, 2));

        let probe_https = TailscaleVpnProbe {
            installed: true,
            connected: true,
            https_serve_enabled: true,
            peer_count: 4,
            online_peer_count: 0,
            ..Default::default()
        };
        assert_eq!(
            tailscale_probe_badge_spec(false, false, &probe_https),
            ("HTTPS 사용 가능", StatusTone::Idle)
        );
        assert_eq!(
            tailscale_probe_badge_spec(true, false, &probe_https),
            ("Mac에서 Tailscale Serve 실행 중", StatusTone::Running)
        );
        assert_eq!(
            tailscale_probe_badge_spec(true, true, &probe_https),
            ("휴대폰 연결 확인됨", StatusTone::Done)
        );
        let probe_vpn_only = TailscaleVpnProbe {
            installed: true,
            connected: true,
            https_serve_enabled: false,
            ..Default::default()
        };
        assert_eq!(
            tailscale_probe_badge_spec(false, false, &probe_vpn_only),
            ("VPN 연결됨", StatusTone::Idle)
        );
        assert_eq!(
            tailscale_probe_badge_spec(false, false, &TailscaleVpnProbe::default()),
            ("연결 안 됨", StatusTone::Idle)
        );

        let (label, hint) = tailscale_probe_summary_ko(&probe_https);
        assert!(label.contains("0/4"));
        assert!(!label.contains("휴대폰 연결"));
        let hint = hint.expect("0/N peers online must prompt phone checks");
        assert!(hint.contains("Tailscale VPN") && hint.contains("MagicDNS"));
        let (_, no_peer_hint) = tailscale_probe_summary_ko(&TailscaleVpnProbe {
            peer_count: 0,
            ..probe_https.clone()
        });
        assert!(no_peer_hint.is_some_and(|h| h.contains("같은 계정")));
        let (_, online_hint) = tailscale_probe_summary_ko(&TailscaleVpnProbe {
            online_peer_count: 2,
            ..probe_https
        });
        assert_eq!(online_hint, None);

        let serve_ready = TailscaleStatus {
            enabled: true,
            state: TailscaleServeState::ServeReady,
            ..TailscaleStatus::default()
        };
        assert!(!phone_connection_confirmed(Some(&serve_ready)));
        assert!(phone_connection_confirmed(Some(&TailscaleStatus {
            state: TailscaleServeState::PairedActive,
            ..serve_ready.clone()
        })));
        assert!(phone_connection_confirmed(Some(&TailscaleStatus {
            paired_device_count: 1,
            ..serve_ready.clone()
        })));
        assert!(!phone_connection_confirmed(Some(&TailscaleStatus {
            enabled: false,
            paired_device_count: 1,
            ..serve_ready
        })));
        assert!(!phone_connection_confirmed(None));
        assert_eq!(
            tailscale_state_tone(TailscaleServeState::ServeReady),
            StatusTone::Running
        );
    }

    #[test]
    fn mobile_pairing_issue_errors_map_fail_closed_codes_to_plain_korean() {
        let not_enabled = format_pairing_issue_error_ko(
            "http error 409: {\"error\":{\"code\":\"tailscale_not_enabled\",\"message\":\"Serve not verified\"}}",
        );
        assert!(not_enabled.contains("휴대폰 연결 켜고 QR 만들기"));
        assert!(!not_enabled.contains("tailscale_not_enabled"));
        assert_eq!(
            format_pairing_issue_error_ko("Nara 서버에 연결되지 않았습니다."),
            "Nara 서버에 연결되지 않았습니다."
        );
        let other = "http error 400: {\"error\":{\"code\":\"invalid_scope\",\"message\":\"bad\"}}";
        assert_eq!(format_pairing_issue_error_ko(other), other);
    }

    #[test]
    fn mobile_pairing_scope_description_matches_active_issuance_scope() {
        let standard = scannable(
            issuance_from_tailscale_pair(&golden_tailscale_pair()).expect("standard issuance"),
        );
        assert_eq!(
            standard.scope.description_ko(),
            "이 휴대폰에서 조회·승인할 수 있어요"
        );
        let readonly_pair = TailscalePairResponse {
            pair_uri: Some(GOLDEN_PAIR_URI.replace("mobile%3Astandard", "mobile%3Areadonly")),
            ..golden_tailscale_pair()
        };
        let readonly =
            scannable(issuance_from_tailscale_pair(&readonly_pair).expect("readonly issuance"));
        assert_eq!(
            readonly.scope.description_ko(),
            "이 휴대폰에서 조회만 할 수 있어요"
        );
        assert_ne!(
            readonly.scope.description_ko(),
            ISSUED_PAIR_SCOPE.description_ko()
        );
    }

    #[test]
    fn mobile_pairing_escape_cancels_opt_in_before_closing_modal() {
        assert_eq!(
            mobile_pairing_escape_action(true),
            MobilePairingEscapeAction::CancelTailscaleOptIn
        );
        assert_eq!(
            mobile_pairing_escape_action(false),
            MobilePairingEscapeAction::CloseModal
        );
    }

    #[test]
    fn pending_pairing_requests_dismiss_individually_without_approval_and_block_readonly() {
        let now_secs = 1_800_000_000;
        let mut requests = vec![
            PendingPairingRequestItem {
                id: "req-1".to_string(),
                device_label: "iPhone".to_string(),
                scope: MobileScope::MobileStandard,
                expires_at_secs: Some(now_secs + 600),
            },
            PendingPairingRequestItem {
                id: "req-2".to_string(),
                device_label: "Tablet".to_string(),
                scope: MobileScope::MobileReadonly,
                expires_at_secs: Some(now_secs - 10),
            },
        ];

        assert!(!requests[0].is_expired(now_secs));
        assert!(requests[1].is_expired(now_secs));

        assert!(dismiss_pending_pairing_request_in_list(&mut requests, "req-1", true).is_none());
        assert_eq!(requests.len(), 2);

        let removed = dismiss_pending_pairing_request_in_list(&mut requests, "req-1", false)
            .expect("host dismisses single request");
        assert_eq!(removed.id, "req-1");
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].id, "req-2");
        assert_eq!(requests[0].scope, MobileScope::MobileReadonly);
    }

    #[test]
    fn pending_requests_sync_from_tailscale_handles_dismiss_and_missing_detail() {
        let mut dismissed = BTreeSet::new();
        let open_without_detail = TailscaleStatus {
            state: TailscaleServeState::PairingOpen,
            active_pairing: None,
            ..Default::default()
        };
        assert!(has_open_pairing_without_detail(Some(&open_without_detail)));
        assert!(
            sync_pending_requests_from_tailscale(Some(&open_without_detail), &dismissed).is_empty()
        );

        let with_active = TailscaleStatus {
            state: TailscaleServeState::PairingOpen,
            active_pairing: Some(desk_protocol::TailscaleActivePairing {
                pair_id: "pair-1".to_string(),
                scope: MobileScope::MobileReadonly,
                expires_at: "2026-11-30T23:59:59.000Z".to_string(),
            }),
            ..Default::default()
        };
        assert!(!has_open_pairing_without_detail(Some(&with_active)));
        let synced = sync_pending_requests_from_tailscale(Some(&with_active), &dismissed);
        assert_eq!(synced.len(), 1);
        assert_eq!(synced[0].id, "pair-1");
        assert_eq!(synced[0].scope, MobileScope::MobileReadonly);
        assert_eq!(
            synced[0].expires_at_secs,
            parse_rfc3339_unix_secs("2026-11-30T23:59:59.000Z")
        );

        dismissed.insert("pair-1".to_string());
        assert!(sync_pending_requests_from_tailscale(Some(&with_active), &dismissed).is_empty());

        let replaced = TailscaleStatus {
            state: TailscaleServeState::PairingOpen,
            active_pairing: Some(desk_protocol::TailscaleActivePairing {
                pair_id: "pair-2".to_string(),
                scope: MobileScope::MobileStandard,
                expires_at: "2026-11-30T23:59:59.000Z".to_string(),
            }),
            ..Default::default()
        };
        let next = sync_pending_requests_from_tailscale(Some(&replaced), &dismissed);
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].id, "pair-2");
        assert_eq!(next[0].scope, MobileScope::MobileStandard);
    }
}
