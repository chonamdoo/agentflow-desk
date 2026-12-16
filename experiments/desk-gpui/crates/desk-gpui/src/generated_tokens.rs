pub const BRAND_AMBER_HEX: u32 = 0xa4c8ff;

pub mod border {
    pub const HAIRLINE: f32 = 1.0;
    pub const FOCUS: f32 = 1.5;
    pub const THICK: f32 = 2.0;
}

pub mod radius {
    pub const XS: f32 = 5.0;
    pub const SM: f32 = 7.0;
    pub const MD: f32 = 9.0;
    pub const LG: f32 = 12.0;
    pub const XL: f32 = 16.0;
    pub const XXL: f32 = 22.0;
    pub const PILL: f32 = 999.0;

    pub const RADIUS_SCALE: [f32; 7] = [XS, SM, MD, LG, XL, XXL, PILL];
}

pub mod duration {
    use std::time::Duration;

    pub const DUR_1: Duration = Duration::from_millis(120);
    pub const DUR_2: Duration = Duration::from_millis(180);
    pub const DUR_3: Duration = Duration::from_millis(260);
    pub const DUR_4: Duration = Duration::from_millis(420);
}

pub mod motion {
    pub const PRESS_SCALE: f32 = 0.985;
}

pub mod opacity {
    pub const TINT_BG: f32 = 0.15;
    pub const TINT_BORDER: f32 = 0.3;
    pub const DISABLED: f32 = 0.36;
    pub const MUTED: f32 = 0.45;
    pub const SCRIM: f32 = 0.68;
}

pub mod component_size {
    pub const ICON_SM: f32 = 13.0;
    pub const ICON_MD: f32 = 16.0;
    pub const ICON_LG: f32 = 20.0;
    pub const CONTROL_SM: f32 = 28.0;
    pub const CONTROL_MD: f32 = 34.0;
    pub const CONTROL_LG: f32 = 44.0;
    pub const AVATAR_SM: f32 = 24.0;
    pub const AVATAR_MD: f32 = 32.0;
    pub const COMPOSER_MAX_WIDTH: f32 = 780.0;
    pub const COMPOSER_MIN_HEIGHT: f32 = 108.0;
    pub const COMPOSER_RADIUS: f32 = 16.0;
    pub const COMPOSER_BUTTON: f32 = 36.0;
    pub const COMPOSER_COMPACT_BUTTON: f32 = 40.0;
    pub const COMPOSER_PANEL: f32 = 342.0;
}

pub mod type_scale {
    pub const HERO: f32 = 40.0;
    pub const LH_HERO: f32 = 44.0;
    pub const DISPLAY: f32 = 27.0;
    pub const LH_DISPLAY: f32 = 34.0;
    pub const H2: f32 = 19.0;
    pub const LH_H2: f32 = 26.0;
    pub const TITLE: f32 = 15.5;
    pub const LH_TITLE: f32 = 22.0;
    pub const BODY: f32 = 14.0;
    pub const LH_BODY: f32 = 22.0;
    pub const UI: f32 = 12.5;
    pub const LH_UI: f32 = 18.0;
    pub const XS2: f32 = 11.0;
    pub const LH_XS2: f32 = 15.0;
    pub const XS3: f32 = 10.0;
    pub const LH_XS3: f32 = 13.0;

    pub const TYPE_SCALE: [(f32, f32); 8] = [
        (XS3, LH_XS3),
        (XS2, LH_XS2),
        (UI, LH_UI),
        (BODY, LH_BODY),
        (TITLE, LH_TITLE),
        (H2, LH_H2),
        (DISPLAY, LH_DISPLAY),
        (HERO, LH_HERO),
    ];
}

pub mod palette {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct GeneratedPaletteColors {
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
        pub hl2: u32,
        pub line: u32,
        pub line2: u32,
        pub ember: u32,
        pub ember_ink: u32,
        pub action_bg: u32,
        pub action_fg: u32,
        pub ring: u32,
        pub brand_tile_bg: u32,
        pub brand_amber: u32,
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
        pub agents: [u32; 7],
        pub ansi: [u32; 16],
    }

    pub const DARK: GeneratedPaletteColors = GeneratedPaletteColors {
        bg: 0x07090f,
        sunk: 0x05060a,
        s1: 0x0e1117,
        s2: 0x171b22,
        s3: 0x23272e,
        fg: 0xf2f4fa,
        fg2: 0xd6dbe4,
        fg3: 0xb0b8c5,
        fg4: 0x959fac,
        hl: 0xeceef21a,
        hl2: 0xeceef22e,
        line: 0x2b303aff,
        line2: 0x555b65ff,
        ember: 0xe2e5ea,
        ember_ink: 0x12151a,
        action_bg: 0xeceef2,
        action_fg: 0x12151a,
        ring: 0x95bcff,
        brand_tile_bg: 0x161b22,
        brand_amber: 0xa4c8ff,
        running: 0x70cfe8,
        needs: 0xf6bf7a,
        done: 0x5cd9a3,
        failed: 0xff909d,
        idle: 0x9aa2ae,
        refusal: 0xa9b8cc,
        sealed: 0x9dbaff,
        human: 0x5cd6cc,
        merged: 0x73e2c8,
        taint: 0xf290a6,
        diff_add: 0x5cd9a3,
        diff_del: 0xff909d,
        agents: [
            0x9ab7f5, 0x70cfe8, 0xff91be, 0xced5de, 0xffaa82, 0xb1d980, 0xf8d667,
        ],
        ansi: [
            0x23272e, 0xff8a7a, 0x5cd9a3, 0xf6bf7a, 0x9dbaff, 0xf290a6, 0x70cfe8, 0xb0b8c5,
            0x767e8d, 0xffb3a6, 0x7ee6b7, 0xfad29e, 0xbfd2ff, 0xf7aebf, 0x98e3f4, 0xf2f4fa,
        ],
    };

    pub const LIGHT: GeneratedPaletteColors = GeneratedPaletteColors {
        bg: 0xf6f7fa,
        sunk: 0xedeff3,
        s1: 0xffffff,
        s2: 0xe9ebef,
        s3: 0xf3f4f7,
        fg: 0x181c23,
        fg2: 0x343a45,
        fg3: 0x505866,
        fg4: 0x606876,
        hl: 0x21252b14,
        hl2: 0x21252b24,
        line: 0xd7dce4ff,
        line2: 0xa3a8b1ff,
        ember: 0x292e36,
        ember_ink: 0xffffff,
        action_bg: 0x21252b,
        action_fg: 0xffffff,
        ring: 0x2a58ae,
        brand_tile_bg: 0xedf0f5,
        brand_amber: 0x224b9b,
        running: 0x1d6680,
        needs: 0x96540a,
        done: 0x116c4c,
        failed: 0xa8324c,
        idle: 0x5d6573,
        refusal: 0x3f5a78,
        sealed: 0x2f55a8,
        human: 0x0d6873,
        merged: 0x006b68,
        taint: 0xad344e,
        diff_add: 0x147c57,
        diff_del: 0xad344e,
        agents: [
            0x4f6eb7, 0x1f6f8b, 0xa23860, 0x525c70, 0xab4111, 0x4b7118, 0x806300,
        ],
        ansi: [
            0x000000, 0xb3261e, 0x0f6a4a, 0x96540a, 0x2f55a8, 0xa8455e, 0x0d6873, 0x6f7682,
            0x4b525e, 0xc4382f, 0x168660, 0xa86214, 0x3d68c0, 0xb85470, 0x147999, 0x181c23,
        ],
    };
}
