//! Colores y fuentes.

use std::fs::File;
use std::path::PathBuf;
use std::sync::Arc;

use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor};
use eframe::egui::epaint::text::VariationCoords;
use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId};

pub const CHROME: Color32 = Color32::from_rgb(0x10, 0x11, 0x14);
pub const SURFACE: Color32 = Color32::from_rgb(0x19, 0x1a, 0x1d);
pub const HOVER: Color32 = Color32::from_rgb(0x1c, 0x1d, 0x21);
pub const SELECTED: Color32 = Color32::from_rgb(0x28, 0x29, 0x2d);
pub const TEXT: Color32 = Color32::from_rgb(0xec, 0xed, 0xef);
pub const TEXT_MID: Color32 = Color32::from_rgb(0xae, 0xb0, 0xb6);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x83, 0x86, 0x8e);
pub const ACCENT: Color32 = Color32::from_rgb(0x8a, 0xc0, 0xc4);
/// Un agente espera respuesta.
pub const WAITING: Color32 = Color32::from_rgb(0xe8, 0xa8, 0x5c);
pub const SELECTION: Color32 = Color32::from_rgb(0x37, 0x46, 0x55);

const FG: Color32 = Color32::from_rgb(0xd8, 0xda, 0xde);

pub const SESSION_COLORS: [(&str, Color32); 6] = [
    ("Turquesa", Color32::from_rgb(0x8a, 0xc0, 0xc4)),
    ("Arena", Color32::from_rgb(0xdc, 0xc0, 0x80)),
    ("Azul", Color32::from_rgb(0x93, 0xb0, 0xdf)),
    ("Lila", Color32::from_rgb(0xb8, 0xa2, 0xd8)),
    ("Verde", Color32::from_rgb(0xa6, 0xc0, 0x8b)),
    ("Rosa", Color32::from_rgb(0xdf, 0x8c, 0x96)),
];

const ANSI: [u32; 16] = [
    0x2b2d31, 0xe5727b, 0x9ec48a, 0xe2c07a, 0x7fa9e6, 0xc094dc, 0x74bfc5, 0xc9ccd2, //
    0x6b6f78, 0xf08c94, 0xb5d6a3, 0xf0d295, 0x9dc0f2, 0xd3aeea, 0x92d3d8, 0xf2f3f5,
];

fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Color por defecto de una entrada de la paleta (ver `term::color::Colors`).
pub fn indexed(i: usize) -> Color32 {
    match i {
        0..=15 => hex(ANSI[i]),
        16..=231 => {
            let i = i - 16;
            let level = |v: usize| if v == 0 { 0 } else { (v * 40 + 55) as u8 };
            Color32::from_rgb(level(i / 36), level(i / 6 % 6), level(i % 6))
        },
        232..=255 => Color32::from_gray((i - 232) as u8 * 10 + 8),
        257 | 268 => SURFACE,
        259..=266 => dim(hex(ANSI[i - 259])),
        267 => TEXT,
        _ => FG,
    }
}

pub fn dim(c: Color32) -> Color32 {
    let mix = |a: u8, b: u8| ((a as u16 * 62 + b as u16 * 38) / 100) as u8;
    Color32::from_rgb(mix(c.r(), SURFACE.r()), mix(c.g(), SURFACE.g()), mix(c.b(), SURFACE.b()))
}

pub fn resolve(color: Color, overrides: &Colors) -> Color32 {
    let index = match color {
        Color::Spec(c) => return Color32::from_rgb(c.r, c.g, c.b),
        Color::Indexed(i) => i as usize,
        Color::Named(NamedColor::DimForeground) => return dim(FG),
        Color::Named(n) => n as usize,
    };
    match overrides[index] {
        Some(c) => Color32::from_rgb(c.r, c.g, c.b),
        None => indexed(index),
    }
}

/// Familias de la terminal: normal, negrita, cursiva y negrita cursiva.
pub fn mono(size: f32, bold: bool, italic: bool) -> FontId {
    let name = match (bold, italic) {
        (false, false) => return FontId::monospace(size),
        (true, false) => "mono-bold",
        (false, true) => "mono-italic",
        (true, true) => "mono-bold-italic",
    };
    FontId::new(size, FontFamily::Name(name.into()))
}

pub fn ui(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn ui_medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("ui-medium".into()))
}

/// Mapea la fuente en memoria: solo se cargan las páginas que se usan.
fn map(path: &PathBuf) -> Option<&'static [u8]> {
    let file = File::open(path).ok()?;
    let data = unsafe { memmap2::Mmap::map(&file) }.ok()?;
    Some(Box::leak(Box::new(data)))
}

/// Busca JetBrains Mono instalada; si no, usa Menlo, que viene con macOS.
fn terminal_faces() -> Vec<(&'static [u8], u32)> {
    let dirs = [
        dirs::home_dir().unwrap_or_default().join("Library/Fonts"),
        PathBuf::from("/Library/Fonts"),
    ];
    for dir in &dirs {
        for prefix in ["JetBrainsMonoNerdFontMono", "JetBrainsMono"] {
            let faces: Vec<_> = ["Regular", "Bold", "Italic", "BoldItalic"]
                .iter()
                .filter_map(|style| map(&dir.join(format!("{prefix}-{style}.ttf"))).map(|d| (d, 0)))
                .collect();
            if faces.len() == 4 {
                return faces;
            }
        }
    }
    let menlo = map(&PathBuf::from("/System/Library/Fonts/Menlo.ttc"));
    menlo.map(|d| (0..4).map(|i| (d, i)).collect()).unwrap_or_default()
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let mut fallback = fonts.families[&FontFamily::Monospace].clone();
    let base_ui = fonts.families[&FontFamily::Proportional].clone();

    for (name, path) in [
        ("symbols", "/System/Library/Fonts/Apple Symbols.ttf"),
        ("dingbats", "/System/Library/Fonts/ZapfDingbats.ttf"),
        ("unicode", "/System/Library/Fonts/Supplemental/Arial Unicode.ttf"),
    ] {
        if let Some(data) = map(&path.into()) {
            fonts.font_data.insert(name.into(), Arc::new(FontData::from_static(data)));
            fallback.push(name.into());
        }
    }

    let faces = terminal_faces();
    for (i, key) in ["mono", "mono-bold", "mono-italic", "mono-bold-italic"].iter().enumerate() {
        let mut family = fallback.clone();
        if let Some(&(data, index)) = faces.get(i) {
            let mut font = FontData::from_static(data);
            font.index = index;
            fonts.font_data.insert((*key).into(), Arc::new(font));
            family.insert(0, (*key).into());
        }
        let id = if i == 0 { FontFamily::Monospace } else { FontFamily::Name((*key).into()) };
        fonts.families.insert(id, family);
    }

    let system = map(&"/System/Library/Fonts/SFNS.ttf".into());
    for (key, weight, id) in [
        ("ui", 420.0, FontFamily::Proportional),
        ("ui-medium", 560.0, FontFamily::Name("ui-medium".into())),
    ] {
        let mut family = base_ui.clone();
        if let Some(data) = system {
            let mut font = FontData::from_static(data);
            font.tweak.coords = VariationCoords::new([(b"wght", weight), (b"opsz", 17.0)]);
            fonts.font_data.insert(key.into(), Arc::new(font));
            family.insert(0, key.into());
        }
        fonts.families.insert(id, family);
    }
    ctx.set_fonts(fonts);
}
