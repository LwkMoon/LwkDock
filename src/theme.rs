//! The two looks of the dock.

pub type Color = [f32; 4];

pub const fn rgb(hex: u32) -> Color {
    [(hex >> 16 & 255) as f32 / 255.0, (hex >> 8 & 255) as f32 / 255.0, (hex & 255) as f32 / 255.0, 1.0]
}

pub const fn fade(c: Color, a: f32) -> Color {
    [c[0], c[1], c[2], c[3] * a]
}

pub const GOLD: Color = rgb(0xE9A23D);
pub const AMBER: Color = rgb(0xF4C877);
pub const CREAM: Color = rgb(0xFFE3B0);

pub struct Theme {
    pub id: &'static str,
    pub name: &'static str,
    // The glass.
    pub tint: Color,
    /// Tint at the two ends of the "Glass" slider.
    pub tint_range: (f32, f32),
    pub rim: Color,
    pub halo: Color,
    pub shadow: f32,
    pub glow: f32,
    // What lies on it.
    pub dot: Color,
    pub rule: Color,
    pub tile: Color,
    pub label: Color,
    pub label_text: Color,
    // The settings window.
    pub dark: bool,
    pub page: Color,
    pub card: Color,
    pub line: Color,
    pub text: Color,
    pub dim: Color,
    pub accent: Color,
    pub on_accent: Color,
}

pub static THEMES: [Theme; 2] = [
    Theme {
        id: "gold-moon",
        name: "Gold Moon",
        tint: rgb(0x0B0A09),
        tint_range: (0.25, 0.95),
        rim: fade(AMBER, 0.85),
        halo: fade(GOLD, 0.20),
        shadow: 0.55,
        glow: 0.9,
        dot: AMBER,
        rule: fade(AMBER, 0.28),
        tile: rgb(0x1B1916),
        label: fade(rgb(0x12100E), 0.96),
        label_text: CREAM,
        dark: true,
        page: rgb(0x0B0A09),
        card: rgb(0x161412),
        line: rgb(0x2C2720),
        text: rgb(0xEDEDEF),
        dim: rgb(0x9C9CA3),
        accent: GOLD,
        on_accent: rgb(0x241A0B),
    },
    Theme {
        id: "clear",
        name: "Clear",
        tint: rgb(0xFFFFFF),
        tint_range: (0.02, 0.45),
        rim: [1.0, 1.0, 1.0, 0.75],
        halo: [1.0, 1.0, 1.0, 0.0],
        shadow: 0.38,
        glow: 0.5,
        dot: [1.0, 1.0, 1.0, 0.95],
        rule: [1.0, 1.0, 1.0, 0.45],
        tile: [1.0, 1.0, 1.0, 0.94],
        label: [0.96, 0.96, 0.97, 0.96],
        label_text: rgb(0x1D1D1F),
        dark: false,
        page: rgb(0xF5F5F7),
        card: rgb(0xFFFFFF),
        line: rgb(0xDCDCE1),
        text: rgb(0x1D1D1F),
        dim: rgb(0x6E6E73),
        accent: rgb(0x0A6CDB),
        on_accent: [1.0; 4],
    },
];

/// Unknown names give the first one.
pub fn get(id: &str) -> &'static Theme {
    THEMES.iter().find(|t| t.id == id).unwrap_or(&THEMES[0])
}
