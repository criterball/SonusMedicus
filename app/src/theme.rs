//! Look and feel, shared with the sister projects, plus the colours of the sound picture.
//! Six colour themes, three kinds of letters, text size and interface size.

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle};
use std::cell::Cell;
use std::sync::Arc;

#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    /// Window background (behind panels).
    pub bg: Color32,
    /// Side panels and bars.
    pub panel: Color32,
    /// Cards and table headers.
    pub card: Color32,
    /// Hovered rows / inputs.
    pub raised: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text: Color32,
    pub text_muted: Color32,
    pub text_faint: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    /// Text on an accent-filled button.
    pub on_accent: Color32,
    pub good: Color32,
    pub caution: Color32,
    pub bad: Color32,
    #[allow(dead_code)]
    pub unknown: Color32,
}

pub const DARK: Palette = Palette {
    dark: true,
    bg: Color32::from_rgb(0x11, 0x14, 0x19),
    panel: Color32::from_rgb(0x17, 0x1B, 0x22),
    card: Color32::from_rgb(0x1D, 0x22, 0x2B),
    raised: Color32::from_rgb(0x25, 0x2B, 0x36),
    border: Color32::from_rgb(0x2A, 0x31, 0x3D),
    border_strong: Color32::from_rgb(0x3A, 0x43, 0x52),
    text: Color32::from_rgb(0xE3, 0xE7, 0xEE),
    text_muted: Color32::from_rgb(0x9A, 0xA4, 0xB2),
    text_faint: Color32::from_rgb(0x67, 0x71, 0x80),
    accent: Color32::from_rgb(0x4C, 0x8D, 0xFF),
    accent_soft: Color32::from_rgb(0x1E, 0x33, 0x55),
    on_accent: Color32::WHITE,
    good: Color32::from_rgb(0x3F, 0xC2, 0x8A),
    caution: Color32::from_rgb(0xF0, 0xB2, 0x3E),
    bad: Color32::from_rgb(0xF0, 0x5A, 0x5A),
    unknown: Color32::from_rgb(0x7A, 0x84, 0x93),
};

pub const LIGHT: Palette = Palette {
    dark: false,
    bg: Color32::from_rgb(0xE9, 0xEC, 0xF1),
    panel: Color32::from_rgb(0xF5, 0xF6, 0xF9),
    card: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    raised: Color32::from_rgb(0xEC, 0xEF, 0xF4),
    border: Color32::from_rgb(0xD6, 0xDB, 0xE3),
    border_strong: Color32::from_rgb(0xBC, 0xC4, 0xD0),
    text: Color32::from_rgb(0x1A, 0x1F, 0x29),
    text_muted: Color32::from_rgb(0x55, 0x60, 0x70),
    text_faint: Color32::from_rgb(0x8A, 0x94, 0xA3),
    accent: Color32::from_rgb(0x1F, 0x6F, 0xEB),
    accent_soft: Color32::from_rgb(0xDC, 0xE8, 0xFC),
    on_accent: Color32::WHITE,
    good: Color32::from_rgb(0x16, 0x9B, 0x62),
    caution: Color32::from_rgb(0xC7, 0x84, 0x0A),
    bad: Color32::from_rgb(0xD6, 0x3A, 0x3A),
    unknown: Color32::from_rgb(0x8A, 0x94, 0xA3),
};

pub const DARK_BLUE: Palette = Palette {
    dark: true,
    bg: Color32::from_rgb(0x0A, 0x12, 0x24),
    panel: Color32::from_rgb(0x0F, 0x1A, 0x33),
    card: Color32::from_rgb(0x14, 0x22, 0x40),
    raised: Color32::from_rgb(0x1C, 0x2D, 0x52),
    border: Color32::from_rgb(0x22, 0x36, 0x5E),
    border_strong: Color32::from_rgb(0x33, 0x4C, 0x7E),
    text: Color32::from_rgb(0xE2, 0xEA, 0xF8),
    text_muted: Color32::from_rgb(0x9C, 0xAE, 0xCC),
    text_faint: Color32::from_rgb(0x66, 0x7A, 0x9E),
    accent: Color32::from_rgb(0x4F, 0xB3, 0xFF),
    accent_soft: Color32::from_rgb(0x17, 0x3A, 0x66),
    on_accent: Color32::WHITE,
    good: Color32::from_rgb(0x3F, 0xC2, 0x8A),
    caution: Color32::from_rgb(0xF0, 0xB2, 0x3E),
    bad: Color32::from_rgb(0xF0, 0x5A, 0x5A),
    unknown: Color32::from_rgb(0x7A, 0x8C, 0xA8),
};

/// Black background, white text, yellow highlights, strong borders.
pub const HIGH_CONTRAST: Palette = Palette {
    dark: true,
    bg: Color32::from_rgb(0x00, 0x00, 0x00),
    panel: Color32::from_rgb(0x00, 0x00, 0x00),
    card: Color32::from_rgb(0x0A, 0x0A, 0x0A),
    raised: Color32::from_rgb(0x26, 0x26, 0x26),
    border: Color32::from_rgb(0xB0, 0xB0, 0xB0),
    border_strong: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    text: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    text_muted: Color32::from_rgb(0xE6, 0xE6, 0xE6),
    text_faint: Color32::from_rgb(0xC8, 0xC8, 0xC8),
    accent: Color32::from_rgb(0xFF, 0xD6, 0x00),
    accent_soft: Color32::from_rgb(0x4D, 0x40, 0x00),
    on_accent: Color32::BLACK,
    good: Color32::from_rgb(0x00, 0xFF, 0x7F),
    caution: Color32::from_rgb(0xFF, 0xA5, 0x00),
    bad: Color32::from_rgb(0xFF, 0x4D, 0x4D),
    unknown: Color32::from_rgb(0xC8, 0xC8, 0xC8),
};

/// Green on black, terminal style.
pub const MATRIX: Palette = Palette {
    dark: true,
    bg: Color32::from_rgb(0x00, 0x05, 0x02),
    panel: Color32::from_rgb(0x02, 0x0C, 0x05),
    card: Color32::from_rgb(0x04, 0x14, 0x09),
    raised: Color32::from_rgb(0x0A, 0x24, 0x12),
    border: Color32::from_rgb(0x0F, 0x3A, 0x1C),
    border_strong: Color32::from_rgb(0x1A, 0x5C, 0x2D),
    text: Color32::from_rgb(0x5C, 0xFF, 0x8A),
    text_muted: Color32::from_rgb(0x33, 0xC2, 0x5E),
    text_faint: Color32::from_rgb(0x1F, 0x85, 0x3E),
    accent: Color32::from_rgb(0x00, 0xFF, 0x46),
    accent_soft: Color32::from_rgb(0x08, 0x40, 0x1A),
    on_accent: Color32::BLACK,
    good: Color32::from_rgb(0x00, 0xFF, 0x46),
    caution: Color32::from_rgb(0xD4, 0xFF, 0x2A),
    bad: Color32::from_rgb(0xFF, 0x3B, 0x3B),
    unknown: Color32::from_rgb(0x2E, 0x8C, 0x4A),
};

/// Deep blue-black with bright blue: the standard look.
pub const COBALT: Palette = Palette {
    dark: true,
    bg: Color32::from_rgb(0x03, 0x06, 0x0C),
    panel: Color32::from_rgb(0x0A, 0x12, 0x20),
    card: Color32::from_rgb(0x10, 0x1C, 0x30),
    raised: Color32::from_rgb(0x18, 0x2A, 0x47),
    border: Color32::from_rgb(0x1C, 0x31, 0x52),
    border_strong: Color32::from_rgb(0x2F, 0x4F, 0x80),
    text: Color32::from_rgb(0xE6, 0xEE, 0xFA),
    text_muted: Color32::from_rgb(0xA3, 0xB6, 0xD2),
    text_faint: Color32::from_rgb(0x6B, 0x80, 0xA2),
    accent: Color32::from_rgb(0x2F, 0x8C, 0xFF),
    accent_soft: Color32::from_rgb(0x12, 0x30, 0x5C),
    on_accent: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    good: Color32::from_rgb(0x1F, 0xD6, 0x55),
    caution: Color32::from_rgb(0xFF, 0xC2, 0x1A),
    bad: Color32::from_rgb(0xFF, 0x3B, 0x3B),
    unknown: Color32::from_rgb(0x7A, 0x8C, 0xA8),
};

/// Black and grey, like studio equipment.
pub const JET: Palette = Palette {
    dark: true,
    bg: Color32::from_rgb(0x00, 0x00, 0x00),
    panel: Color32::from_rgb(0x16, 0x16, 0x16),
    card: Color32::from_rgb(0x20, 0x20, 0x20),
    raised: Color32::from_rgb(0x2E, 0x2E, 0x2E),
    border: Color32::from_rgb(0x36, 0x36, 0x36),
    border_strong: Color32::from_rgb(0x55, 0x55, 0x55),
    text: Color32::from_rgb(0xEE, 0xEE, 0xEE),
    text_muted: Color32::from_rgb(0xB2, 0xB2, 0xB2),
    text_faint: Color32::from_rgb(0x7E, 0x7E, 0x7E),
    accent: Color32::from_rgb(0x3D, 0x9B, 0xFF),
    accent_soft: Color32::from_rgb(0x1B, 0x37, 0x57),
    on_accent: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    good: Color32::from_rgb(0x1F, 0xD6, 0x55),
    caution: Color32::from_rgb(0xFF, 0xC2, 0x1A),
    bad: Color32::from_rgb(0xFF, 0x3B, 0x3B),
    unknown: Color32::from_rgb(0x8C, 0x8C, 0x8C),
};

/// Theme ids saved in the settings, with their names.
pub const THEMES: [(&str, &str); 7] = [
    ("cobalt", "Cobalt"), ("jet", "Jet"), ("dark", "Dark"), ("light", "Light"), ("dark_blue", "Dark blue"), ("high_contrast", "High contrast"), ("matrix", "Matrix"),
];

pub fn palette(id: &str) -> Palette {
    match id {
        "light" => LIGHT,
        "dark_blue" => DARK_BLUE,
        "jet" => JET,
        "dark" => DARK,
        "high_contrast" => HIGH_CONTRAST,
        "matrix" => MATRIX,
        _ => COBALT,
    }
}

/// Kinds of letters: id, name, what it is good for.
pub const FACES: [(&str, &str, &str); 3] = [
    ("clean", "Clean", "Inter: the standard letters"),
    ("easy", "Easy reading", "Atkinson Hyperlegible: made for people with low vision, letters are hard to mix up"),
    ("mono", "Monospace", "JetBrains Mono: every letter equally wide"),
];

thread_local! { static LETTERS: Cell<f32> = const { Cell::new(1.0) }; }

/// Text size factor. Rows and buttons grow with it.
pub fn letters() -> f32 {
    LETTERS.get()
}
/// Numbers and technical text.
pub fn mono(size: f32) -> FontId {
    FontId::new(size * letters(), FontFamily::Monospace)
}
pub fn semibold(size: f32) -> FontId {
    FontId::new(size * letters(), FontFamily::Name("semibold".into()))
}
pub fn reg(size: f32) -> FontId {
    FontId::new(size * letters(), FontFamily::Proportional)
}
/// The letters of one face, whatever is chosen: for the samples in Settings.
pub fn sample(face: &str, size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(format!("sample-{face}").into()))
}

pub fn install_fonts(ctx: &egui::Context, face: &str) {
    let mut f = FontDefinitions::default();
    let files: [(&str, &'static [u8]); 6] = [
        ("ui", include_bytes!("../fonts/SoundUI-Regular.ttf")),
        ("ui-bold", include_bytes!("../fonts/SoundUI-SemiBold.ttf")),
        ("easy", include_bytes!("../fonts/AtkinsonHyperlegible-Regular.ttf")),
        ("easy-bold", include_bytes!("../fonts/AtkinsonHyperlegible-Bold.ttf")),
        ("mono", include_bytes!("../fonts/SoundMono-Regular.ttf")),
        ("mono-bold", include_bytes!("../fonts/SoundMono-SemiBold.ttf")),
    ];
    for (n, b) in files {
        f.font_data.insert(n.into(), Arc::new(FontData::from_static(b)));
    }
    let rest = f.families[&FontFamily::Proportional].clone();
    let list = |names: &[&str]| -> Vec<String> { names.iter().map(|n| n.to_string()).chain(rest.iter().cloned()).collect() };
    // Icons are only in "ui": it is always behind the chosen letters.
    let (r, b): (&[&str], &[&str]) = match face {
        "easy" => (&["easy", "ui"], &["easy-bold", "ui-bold"]),
        "mono" => (&["mono", "ui"], &["mono-bold", "ui-bold"]),
        _ => (&["ui"], &["ui-bold"]),
    };
    f.families.insert(FontFamily::Proportional, list(r));
    f.families.insert(FontFamily::Name("semibold".into()), list(b));
    f.families.insert(FontFamily::Monospace, list(&["mono", "ui"]));
    for (id, first) in [("clean", "ui"), ("easy", "easy"), ("mono", "mono")] {
        f.families.insert(FontFamily::Name(format!("sample-{id}").into()), list(&[first, "ui"]));
    }
    ctx.set_fonts(f);
}

pub fn apply(ctx: &egui::Context, p: &Palette, scale: f32, text: f32) {
    LETTERS.set(text);
    let mut v = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = p.panel;
    v.window_fill = p.card;
    v.extreme_bg_color = p.bg;
    v.faint_bg_color = p.raised;
    v.code_bg_color = p.raised;
    v.window_stroke = Stroke::new(1.0_f32, p.border);
    v.override_text_color = Some(p.text);
    v.hyperlink_color = p.accent;
    v.selection.bg_fill = p.accent_soft;
    v.selection.stroke = Stroke::new(1.0_f32, p.accent);
    v.window_corner_radius = 8.into();
    v.menu_corner_radius = 6.into();
    v.striped = true;
    let r: egui::CornerRadius = 5.into();
    for (w, fill, stroke) in [
        (&mut v.widgets.noninteractive, p.panel, p.border),
        (&mut v.widgets.inactive, p.raised, p.border),
        (&mut v.widgets.hovered, p.border, p.border_strong),
        (&mut v.widgets.active, p.border_strong, p.accent),
        (&mut v.widgets.open, p.raised, p.border_strong),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1.0_f32, stroke);
        w.corner_radius = r;
    }
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text_muted);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.text);
    // Our own themes, whether Windows is set to light or dark.
    ctx.set_theme(if p.dark { egui::Theme::Dark } else { egui::Theme::Light });
    ctx.all_styles_mut(|s| s.visuals = v.clone());

    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Small, reg(11.0)),
            (TextStyle::Body, reg(13.0)),
            (TextStyle::Button, reg(13.0)),
            (TextStyle::Heading, semibold(18.0)),
            (TextStyle::Monospace, mono(12.5)),
        ]
        .into();
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 4.0);
        s.spacing.interact_size.y = 26.0 * text.max(1.0);
        s.spacing.window_margin = egui::Margin::same(12);
        s.spacing.menu_margin = egui::Margin::same(6);
        s.interaction.tooltip_delay = 0.35;
    });
    ctx.set_zoom_factor(scale);
}

/// Colours of the sound picture.
#[derive(Clone, Copy)]
pub struct WaveColors {
    pub bg: Color32,
    pub grid: Color32,
    pub select: Color32,
    pub left: Color32,
    pub right: Color32,
    pub mono: Color32,
    pub left_dim: Color32,
    pub right_dim: Color32,
    pub handle: Color32,
    pub play: Color32,
    pub text: Color32,
}

pub fn wave(id: &str) -> WaveColors {
    let c = Color32::from_rgb;
    let base = WaveColors {
        bg: c(0, 0, 0), grid: c(52, 56, 64), select: c(0, 0, 138), left: c(255, 255, 255), right: c(255, 24, 24), mono: c(40, 214, 70),
        left_dim: c(112, 112, 112), right_dim: c(128, 10, 10), handle: c(0, 160, 220), play: c(110, 255, 120), text: c(214, 218, 226),
    };
    match id {
        "light" => WaveColors { bg: c(252, 253, 255), grid: c(214, 220, 230), select: c(196, 218, 255), left: c(16, 70, 170), right: c(200, 30, 40), mono: c(0, 128, 60),
            left_dim: c(130, 150, 185), right_dim: c(216, 140, 146), handle: c(0, 120, 190), play: c(0, 130, 50), text: c(60, 70, 86) },
        "matrix" => WaveColors { grid: c(8, 50, 22), select: c(0, 62, 24), left: c(140, 255, 170), right: c(0, 235, 80), left_dim: c(34, 110, 56), right_dim: c(0, 88, 34),
            handle: c(0, 255, 70), play: c(230, 255, 120), text: c(92, 255, 138), ..base },
        "high_contrast" => WaveColors { grid: c(90, 90, 90), select: c(0, 0, 190), right: c(255, 214, 0), left_dim: c(170, 170, 170), right_dim: c(170, 142, 0),
            handle: c(0, 255, 255), text: c(255, 255, 255), ..base },
        "dark_blue" => WaveColors { bg: c(4, 9, 20), grid: c(30, 48, 82), select: c(14, 56, 120), left: c(130, 210, 255), right: c(255, 160, 80), left_dim: c(52, 88, 120), right_dim: c(116, 70, 34), ..base },
        _ => base,
    }
}
