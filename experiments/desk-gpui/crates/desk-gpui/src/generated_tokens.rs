pub const BRAND_AMBER_HEX: u32 = 0xbed6ff;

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
    pub const CONTROL_MD: f32 = 34.0;
    pub const CONTROL_LG: f32 = 44.0;
    pub const AVATAR_SM: f32 = 24.0;
    pub const AVATAR_MD: f32 = 32.0;
    pub const COMPOSER_MAX_WIDTH: f32 = 780.0;
    pub const COMPOSER_MIN_HEIGHT: f32 = 108.0;
    pub const BUTTON_RADIUS: f32 = 12.0;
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
    pub const MESSAGE: f32 = 16.0;
    pub const LH_MESSAGE: f32 = 26.4;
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
        bg: 0x10141c,
        sunk: 0x0c1017,
        s1: 0x19212d,
        s2: 0x202938,
        s3: 0x253042,
        fg: 0xf1f5fc,
        fg2: 0xd6dfed,
        fg3: 0xadbbcf,
        fg4: 0x96a6bd,
        hl: 0xeceef21a,
        hl2: 0xeceef22e,
        line: 0x394557ff,
        line2: 0x60718bff,
        ember: 0xe2e5ea,
        ember_ink: 0x12151a,
        action_bg: 0x91b7ff,
        action_fg: 0x091b3b,
        ring: 0x95bdff,
        brand_tile_bg: 0x21385d,
        brand_amber: 0xbed6ff,
        running: 0xbed6ff,
        needs: 0xffc579,
        done: 0x6fe1c5,
        failed: 0xffabb9,
        idle: 0x9aa2ae,
        refusal: 0xffabb9,
        sealed: 0x9dbaff,
        human: 0x5cd6cc,
        merged: 0x7ce7cf,
        taint: 0xf290a6,
        diff_add: 0x5cd9a3,
        diff_del: 0xff909d,
        agents: [
            0x79a2ff, 0x56dbca, 0xff9cc3, 0xba9cfb, 0xffa381, 0x79dfb3, 0xffce6a,
        ],
        ansi: [
            0x23272e, 0xff8a7a, 0x5cd9a3, 0xf6bf7a, 0x9dbaff, 0xf290a6, 0x70cfe8, 0xb0b8c5,
            0x767e8d, 0xffb3a6, 0x7ee6b7, 0xfad29e, 0xbfd2ff, 0xf7aebf, 0x98e3f4, 0xf2f4fa,
        ],
    };

    pub const LIGHT: GeneratedPaletteColors = GeneratedPaletteColors {
        bg: 0xf6f8fb,
        sunk: 0xeef2f7,
        s1: 0xffffff,
        s2: 0xeef2f7,
        s3: 0xe9eef5,
        fg: 0x132039,
        fg2: 0x34435b,
        fg3: 0x526078,
        fg4: 0x606d80,
        hl: 0x21252b14,
        hl2: 0x21252b24,
        line: 0xd6dee9ff,
        line2: 0xadbacdff,
        ember: 0x292e36,
        ember_ink: 0xffffff,
        action_bg: 0x2757d9,
        action_fg: 0xffffff,
        ring: 0x2757d9,
        brand_tile_bg: 0xe3ecff,
        brand_amber: 0x1f4ab4,
        running: 0x1f4ab4,
        needs: 0x95500b,
        done: 0x086d5a,
        failed: 0xad3048,
        idle: 0x5d6573,
        refusal: 0xad3048,
        sealed: 0x2f55a8,
        human: 0x0d6873,
        merged: 0x08685b,
        taint: 0xad344e,
        diff_add: 0x147c57,
        diff_del: 0xad344e,
        agents: [
            0x4477e9, 0x1db6ad, 0xe971a5, 0x9472e1, 0xef8662, 0x4abf8e, 0xf3bc44,
        ],
        ansi: [
            0x000000, 0xb3261e, 0x0f6a4a, 0x96540a, 0x2f55a8, 0xa8455e, 0x0d6873, 0x6f7682,
            0x4b525e, 0xc4382f, 0x168660, 0xa86214, 0x3d68c0, 0xb85470, 0x147999, 0x181c23,
        ],
    };
}
