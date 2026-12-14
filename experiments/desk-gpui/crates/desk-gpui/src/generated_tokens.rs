pub const BRAND_AMBER_HEX: u32 = 0xf5a93c;

pub mod border {
    pub const HAIRLINE: f32 = 1.0;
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
    }

    pub const DARK: GeneratedPaletteColors = GeneratedPaletteColors {
        bg: 0x1c1b22,
        sunk: 0x16151b,
        s1: 0x22212a,
        s2: 0x353440,
        s3: 0x2f2e3a,
        fg: 0xf4f2fa,
        fg2: 0xb7b4c5,
        fg3: 0xa6a3b7,
        fg4: 0x78748a,
        hl: 0xc5adff1a,
        hl2: 0xc5adff2e,
        line: 0x3d3b49ff,
        line2: 0x514f61ff,
        ember: 0xc5adff,
        ember_ink: 0x211838,
        action_bg: 0xb69af8,
        action_fg: 0x211838,
        ring: 0xc5adff,
        brand_tile_bg: 0x6348b2,
        brand_amber: 0xf5a93c,
        running: 0x70cfe8,
        needs: 0xf6bf7a,
        done: 0x5cd9a3,
        failed: 0xff909d,
        idle: 0x9c99ad,
        refusal: 0xb3b0c4,
        sealed: 0xb0adff,
        human: 0x5cd6cc,
        merged: 0xc5adff,
        taint: 0xed9ce0,
        diff_add: 0x5cd9a3,
        diff_del: 0xff909d,
        agents: [
            0xb69af8, 0x70cfe8, 0xdaa1d4, 0xc5adff, 0xff909d, 0x5cd9a3, 0xf6bf7a,
        ],
    };

    pub const LIGHT: GeneratedPaletteColors = GeneratedPaletteColors {
        bg: 0xfcfbfd,
        sunk: 0xe9e8f1,
        s1: 0xf4f3f8,
        s2: 0xefeff5,
        s3: 0xffffff,
        fg: 0x222031,
        fg2: 0x625f73,
        fg3: 0x625f73,
        fg4: 0x827e94,
        hl: 0x6442ba14,
        hl2: 0x6442ba24,
        line: 0xdfdfe8ff,
        line2: 0xc8c6d6ff,
        ember: 0x6442ba,
        ember_ink: 0xffffff,
        action_bg: 0x6745bf,
        action_fg: 0xffffff,
        ring: 0x6442ba,
        brand_tile_bg: 0x6745bf,
        brand_amber: 0xf5a93c,
        running: 0x1f6f8b,
        needs: 0x96540a,
        done: 0x147c57,
        failed: 0xad344e,
        idle: 0x625f73,
        refusal: 0x575269,
        sealed: 0x4f46ba,
        human: 0x0e6f7a,
        merged: 0x6745bf,
        taint: 0xad344e,
        diff_add: 0x147c57,
        diff_del: 0xad344e,
        agents: [
            0x6745bf, 0x1f6f8b, 0x8462dd, 0x6442ba, 0xad344e, 0x147c57, 0x96540a,
        ],
    };
}
