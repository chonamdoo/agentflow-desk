pub const BRAND_AMBER_HEX: u32 = 0xf4f4f5;

pub mod border {
    pub const HAIRLINE: f32 = 1.0;
    pub const FOCUS: f32 = 1.5;
    pub const THICK: f32 = 2.0;
}

pub mod radius {
    pub const XS: f32 = 4.0;
    pub const SM: f32 = 6.0;
    pub const MD: f32 = 10.0;
    pub const LG: f32 = 16.0;
    pub const XL: f32 = 20.0;
    pub const XXL: f32 = 24.0;
    pub const PILL: f32 = 999.0;

    pub const RADIUS_SCALE: [f32; 7] = [XS, SM, MD, LG, XL, XXL, PILL];
}

pub mod duration {
    use std::time::Duration;

    pub const DUR_1: Duration = Duration::from_millis(120);
    pub const DUR_EXIT: Duration = Duration::from_millis(150);
    pub const DUR_2: Duration = Duration::from_millis(180);
    pub const DUR_ENTER: Duration = Duration::from_millis(220);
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
    pub const CONTROL_MD: f32 = 36.0;
    pub const CONTROL_LG: f32 = 44.0;
    pub const AVATAR_SM: f32 = 24.0;
    pub const AVATAR_MD: f32 = 32.0;
    pub const COMPOSER_MAX_WIDTH: f32 = 680.0;
    pub const COMPOSER_MIN_HEIGHT: f32 = 108.0;
    pub const BUTTON_RADIUS: f32 = 10.0;
    pub const COMPOSER_RADIUS: f32 = 20.0;
    pub const COMPOSER_BUTTON: f32 = 36.0;
    pub const COMPOSER_COMPACT_BUTTON: f32 = 36.0;
    pub const COMPOSER_PANEL: f32 = 342.0;
}

pub mod type_scale {
    pub const HERO: f32 = 24.0;
    pub const LH_HERO: f32 = 32.0;
    pub const DISPLAY: f32 = 24.0;
    pub const LH_DISPLAY: f32 = 32.0;
    pub const H2: f32 = 18.0;
    pub const LH_H2: f32 = 26.0;
    pub const MESSAGE: f32 = 16.0;
    pub const LH_MESSAGE: f32 = 26.0;
    pub const TITLE: f32 = 16.0;
    pub const LH_TITLE: f32 = 24.0;
    pub const BODY: f32 = 14.0;
    pub const LH_BODY: f32 = 22.0;
    pub const UI: f32 = 13.0;
    pub const LH_UI: f32 = 20.0;
    pub const XS2: f32 = 12.0;
    pub const LH_XS2: f32 = 18.0;
    pub const XS3: f32 = 12.0;
    pub const LH_XS3: f32 = 18.0;

    pub const TYPE_SCALE: [(f32, f32); 9] = [
        (XS3, LH_XS3),
        (XS2, LH_XS2),
        (UI, LH_UI),
        (BODY, LH_BODY),
        (TITLE, LH_TITLE),
        (MESSAGE, LH_MESSAGE),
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
        pub lift: u32,
        pub ambs: u32,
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
        pub hov: u32,
        pub sel: u32,
        pub tint: u32,
        pub edge: u32,
        pub mkl: u32,
        pub scrim: u32,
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
        pub amb: u32,
        pub diff_add: u32,
        pub diff_del: u32,
        pub agents: [u32; 7],
        pub ansi: [u32; 16],
    }

    pub const DARK: GeneratedPaletteColors = GeneratedPaletteColors {
        bg: 0x0d0d0e,
        sunk: 0x070708,
        s1: 0x18181a,
        lift: 0x18181a,
        ambs: 0x2a2012,
        s2: 0x222225,
        s3: 0x2e2e32,
        fg: 0xf4f4f5,
        fg2: 0xcdcdd1,
        fg3: 0xa2a2a8,
        fg4: 0x94949b,
        hl: 0xffffff12,
        hl2: 0xffffff1a,
        line: 0x2b2b2eff,
        line2: 0x66666dff,
        hov: 0xffffff0f,
        sel: 0xffffff1a,
        tint: 0xffffff1a,
        edge: 0xffffff33,
        mkl: 0x00000000,
        scrim: 0x00000099,
        ember: 0xf4f4f5,
        ember_ink: 0x0d0d0e,
        action_bg: 0xf4f4f5,
        action_fg: 0x0d0d0e,
        ring: 0xa2a2a8,
        brand_tile_bg: 0x222225,
        brand_amber: 0xf4f4f5,
        running: 0xcdcdd1,
        needs: 0x7db4ff,
        done: 0xa2a2a8,
        failed: 0xff7a70,
        idle: 0x94949b,
        refusal: 0xff7a70,
        sealed: 0xcdcdd1,
        human: 0x7db4ff,
        merged: 0xa2a2a8,
        taint: 0xff7a70,
        amb: 0xecc071,
        diff_add: 0x5fc98b,
        diff_del: 0xff7a70,
        agents: [
            0x79a2ff, 0x56dbca, 0xff9cc3, 0xba9cfb, 0xffa381, 0x79dfb3, 0xffce6a,
        ],
        ansi: [
            0x2e2e32, 0xff8a7a, 0x5cd9a3, 0xf6bf7a, 0x9dbaff, 0xf290a6, 0x70cfe8, 0xb0b8c5,
            0x767e8d, 0xffb3a6, 0x7ee6b7, 0xfad29e, 0xbfd2ff, 0xf7aebf, 0x98e3f4, 0xf2f4fa,
        ],
    };

    pub const LIGHT: GeneratedPaletteColors = GeneratedPaletteColors {
        bg: 0xffffff,
        sunk: 0xf1f1f3,
        s1: 0xf6f6f7,
        lift: 0xf3f3f5,
        ambs: 0xfdf1d8,
        s2: 0xececef,
        s3: 0xe0e0e4,
        fg: 0x151517,
        fg2: 0x38383d,
        fg3: 0x55555b,
        fg4: 0x626269,
        hl: 0x00000014,
        hl2: 0x00000024,
        line: 0xe4e4e7ff,
        line2: 0xa9a9b0ff,
        hov: 0x0000000b,
        sel: 0x00000014,
        tint: 0x00000014,
        edge: 0x0000002e,
        mkl: 0x0000002e,
        scrim: 0x00000052,
        ember: 0x18181a,
        ember_ink: 0xffffff,
        action_bg: 0x18181a,
        action_fg: 0xffffff,
        ring: 0x55555b,
        brand_tile_bg: 0xececef,
        brand_amber: 0x151517,
        running: 0x38383d,
        needs: 0x0b57c9,
        done: 0x55555b,
        failed: 0xa8221a,
        idle: 0x626269,
        refusal: 0xa8221a,
        sealed: 0x38383d,
        human: 0x0b57c9,
        merged: 0x55555b,
        taint: 0xa8221a,
        amb: 0x714a00,
        diff_add: 0x17693d,
        diff_del: 0xa8221a,
        agents: [
            0x4477e9, 0x1db6ad, 0xe971a5, 0x9472e1, 0xef8662, 0x4abf8e, 0xf3bc44,
        ],
        ansi: [
            0x000000, 0xb3261e, 0x0f6a4a, 0x96540a, 0x2f55a8, 0xa8455e, 0x0d6873, 0x6f7682,
            0x4b525e, 0xc4382f, 0x168660, 0xa86214, 0x3d68c0, 0xb85470, 0x147999, 0x181c23,
        ],
    };
}
