//! The window's look. The "night" theme, the font and the sizes come from `assets/theme.toml`,
//! the other themes from `assets/palettes.toml`. `~/.config/huli/theme.toml` replaces keys in
//! every theme, and the settings can change the colors of a single one.

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Stroke};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock, RwLock};
use toml::Table;

use crate::store::Letters;

const DEFAULTS: &str = include_str!("../assets/theme.toml");
const PALETTES: &str = include_str!("../assets/palettes.toml");

/// The first one is the default.
pub const NAMES: [&str; 17] = [
    "ethereal",
    "night",
    "paper",
    "mono",
    "tokyo-night",
    "catppuccin",
    "catppuccin-latte",
    "gruvbox",
    "nord",
    "everforest",
    "kanagawa",
    "rose-pine",
    "rose-pine-dawn",
    "dracula",
    "one-dark",
    "solarized",
    "matte-black",
];

/// The colors that can be changed in the settings: key and label.
pub const COLORS: [(&str, &str); 12] = [
    ("bg", "background"),
    ("surface", "panels"),
    ("line", "lines"),
    ("ink", "text"),
    ("muted", "dim text"),
    ("accent", "accent"),
    ("error", "errors"),
    ("added", "added lines"),
    ("code_keyword", "code: keyword"),
    ("code_string", "code: string"),
    ("code_number", "code: number"),
    ("code_function", "code: function"),
];

/// Changed colors of one theme, by key.
pub type Changes = BTreeMap<String, String>;

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct Sizes {
    font: String,
    text: f32,
    small: f32,
    label: f32,
    line_height: f32,
    sidebar: f32,
    column: f32,
    empty: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub bg: Color32,
    pub surface: Color32,
    pub raised: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub line: Color32,
    pub accent: Color32,
    pub accent_ink: Color32,
    pub error: Color32,
    pub warning: Color32,
    pub added: Color32,
    pub fox: Color32,
    pub fox_cheek: Color32,
    pub fox_eye: Color32,
    pub code_keyword: Color32,
    pub code_string: Color32,
    pub code_number: Color32,
    pub code_function: Color32,
    /// How round corners are. This comes from the layout.
    pub radius: f32,
    pub font: String,
    pub text: f32,
    pub small: f32,
    pub label: f32,
    pub line_height: f32,
    pub sidebar: f32,
    pub column: f32,
    pub empty: f32,
}

static ACTIVE: RwLock<Option<Arc<Theme>>> = RwLock::new(None);
/// The user's own theme.toml.
static USER: OnceLock<Table> = OnceLock::new();

/// The active theme.
pub fn t() -> Arc<Theme> {
    if let Some(t) = &*ACTIVE.read().unwrap() {
        return t.clone();
    }
    ACTIVE.write().unwrap().get_or_insert_with(|| Arc::new(named(NAMES[0], &Changes::new()).0)).clone()
}

/// Reads the user's theme.toml. A broken one is left out, with a message.
pub fn init(user: Option<&str>) -> Option<String> {
    let table = user?.parse::<Table>().map_err(|e| format!("theme.toml: {}", e.message()));
    match table.and_then(|t| build(NAMES[0], &t, &Changes::new()).map(|_| t)) {
        Ok(t) => {
            let _ = USER.set(t);
            None
        }
        Err(e) => Some(e),
    }
}

/// A theme with the user's changes. When that fails, the plain default and a message.
pub fn named(name: &str, changes: &Changes) -> (Theme, Option<String>) {
    let none = Table::new();
    match build(name, USER.get().unwrap_or(&none), changes) {
        Ok(t) => (t, None),
        Err(e) => (build(NAMES[0], &none, &Changes::new()).expect("the built-in theme is valid"), Some(e)),
    }
}

/// Changes the colors, the corners and the text of a running window.
pub fn select(ctx: &egui::Context, name: &str, changes: &Changes, round: bool, letters: &Letters) -> Option<String> {
    let (mut theme, problem) = named(name, changes);
    theme.radius = if round { 8.0 } else { 0.0 };
    theme.write(letters);
    let before = ACTIVE.write().unwrap().replace(Arc::new(theme));
    if before.is_some_and(|b| b.font != t().font) {
        let ctx = ctx.clone();
        // Reads files, so the window does not wait for it.
        std::thread::spawn(move || load_fonts(&ctx));
    }
    style(ctx);
    problem
}

pub fn hex(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

pub fn parse_color(s: &str) -> Option<Color32> {
    let digits = s.trim().trim_start_matches('#');
    let full = matches!(digits.len(), 3 | 6);
    full.then(|| Color32::from_hex(&format!("#{digits}")).ok()).flatten()
}

fn build(name: &str, user: &Table, changes: &Changes) -> Result<Theme, String> {
    static BUILT_IN: OnceLock<(Table, Table)> = OnceLock::new();
    let (night, palettes) = BUILT_IN.get_or_init(|| {
        (DEFAULTS.parse().expect("the built-in theme is valid"), PALETTES.parse().expect("the built-in palettes are valid"))
    });
    let palette = match name {
        "night" => night,
        _ => palettes.get(name).and_then(|p| p.as_table()).ok_or_else(|| format!("there is no theme named {name}"))?,
    };
    let mut sizes = night.clone();
    sizes.extend(user.clone());
    let s: Sizes = sizes.try_into().map_err(|e: toml::de::Error| format!("theme.toml: {}", e.message()))?;

    // What the user chose is used exactly as it is.
    let own = |key: &str| -> Result<Option<Color32>, String> {
        let Some(v) = changes.get(key).map(String::as_str).or(user.get(key).map(|v| v.as_str().unwrap_or("?"))) else {
            return Ok(None);
        };
        parse_color(v).map(Some).ok_or_else(|| format!("the theme's {key} = \"{v}\" is not a #rrggbb color"))
    };
    let given = |key: &str| palette.get(key).and_then(|v| parse_color(v.as_str()?));
    let needed = |key: &str| given(key).ok_or_else(|| format!("the theme {name} has no {key}"));

    let (own_bg, own_ink) = (own("bg")?, own("ink")?);
    let bg = own_bg.map_or_else(|| needed("bg"), Ok)?;
    let ink = own_ink.map_or_else(|| needed("ink"), Ok)?;
    // Panels and lines follow a changed background.
    let made = |key: &str, changed: bool, share: f32| -> Result<Color32, String> {
        let given = if changed { None } else { given(key) };
        Ok(own(key)?.or(given).unwrap_or_else(|| bg.lerp_to_gamma(ink, share)))
    };
    let surface = made("surface", own_bg.is_some(), 0.06)?;
    let line = made("line", own_bg.is_some(), 0.16)?;
    let raised = own("raised")?
        .or(given("raised").filter(|_| own_bg.is_none() && own("surface").is_ok_and(|s| s.is_none())))
        .unwrap_or_else(|| bg.lerp_to_gamma(surface, 0.5));
    let text = |key: &str| -> Result<Color32, String> {
        match own(key)? {
            Some(c) => Ok(c),
            None => Ok(readable(needed(key)?, ink, &[bg, surface, raised])),
        }
    };
    let accent = text("accent")?;
    let (light, dark) = if brightness(bg) > brightness(ink) { (bg, ink) } else { (ink, bg) };
    let on_accent = [light, dark, Color32::WHITE, Color32::BLACK];
    let best = |a: &Color32, b: &Color32| contrast(*a, accent).total_cmp(&contrast(*b, accent));
    let accent_ink = on_accent.iter().copied().find(|c| contrast(*c, accent) >= READABLE).or(on_accent.iter().copied().max_by(best));
    let icon = |key: &str| night.get(key).and_then(|v| parse_color(v.as_str()?)).unwrap_or(ink);
    let (fox, eye) = if brightness(bg) > brightness(ink) { ("fox_eye", "fox") } else { ("fox", "fox_eye") };
    let (fox, fox_eye) = (own("fox")?.unwrap_or(icon(fox)), own("fox_eye")?.unwrap_or(icon(eye)));
    Ok(Theme {
        bg,
        surface,
        raised,
        ink,
        muted: text("muted")?,
        line,
        accent,
        accent_ink: own("accent_ink")?.or(accent_ink).unwrap_or(bg),
        error: text("error")?,
        warning: readable(ORANGE, ink, &[bg, surface, raised]),
        added: text("added")?,
        fox,
        fox_cheek: own("fox_cheek")?.unwrap_or_else(|| fox.lerp_to_gamma(fox_eye, 0.28)),
        fox_eye,
        code_keyword: text("code_keyword")?,
        code_string: text("code_string")?,
        code_number: text("code_number")?,
        code_function: text("code_function")?,
        radius: 0.0,
        font: s.font,
        text: s.text.clamp(8.0, 40.0),
        small: s.small.clamp(8.0, 40.0),
        label: s.label.clamp(8.0, 40.0),
        line_height: s.line_height.clamp(1.0, 3.0),
        sidebar: s.sidebar.clamp(160.0, 600.0),
        column: s.column.clamp(300.0, 4000.0),
        empty: s.empty.clamp(300.0, 4000.0),
    })
}

impl Theme {
    /// Takes over what the user chose for the text. The small text keeps its share of the size.
    fn write(&mut self, l: &Letters) {
        if !l.font.trim().is_empty() {
            self.font = l.font.trim().to_owned();
        }
        if l.size > 0.0 {
            let share = l.size.clamp(8.0, 40.0) / self.text;
            for size in [&mut self.small, &mut self.label] {
                *size = (*size * share * 2.0).round() / 2.0;
            }
            self.text *= share;
        }
        if l.line_height > 0.0 {
            self.line_height = l.line_height.clamp(1.0, 3.0);
        }
    }

    /// The color with this key of [`COLORS`].
    pub fn color(&self, key: &str) -> Color32 {
        match key {
            "bg" => self.bg,
            "surface" => self.surface,
            "line" => self.line,
            "muted" => self.muted,
            "accent" => self.accent,
            "error" => self.error,
            "added" => self.added,
            "code_keyword" => self.code_keyword,
            "code_string" => self.code_string,
            "code_number" => self.code_number,
            "code_function" => self.code_function,
            _ => self.ink,
        }
    }

    /// The color of an icon that is on: that of the theme, or that of text where it looks like an icon that is off.
    pub fn lit(&self) -> Color32 {
        let far = |a: u8, b: u8| f32::from(a.abs_diff(b)).powi(2);
        let (a, m) = (self.accent, self.muted);
        if far(a.r(), m.r()) + far(a.g(), m.g()) + far(a.b(), m.b()) < 50.0_f32.powi(2) { self.ink } else { a }
    }

    pub fn is_light(&self) -> bool {
        brightness(self.bg) > brightness(self.ink)
    }
}

/// The contrast that normal text needs, by the usual formula (WCAG AA).
const READABLE: f32 = 4.5;

fn brightness(c: Color32) -> f32 {
    let [r, g, b, _] = egui::Rgba::from(c).to_array();
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn contrast(a: Color32, b: Color32) -> f32 {
    let (a, b) = (brightness(a) + 0.05, brightness(b) + 0.05);
    a.max(b) / a.min(b)
}

/// Warnings have the same color in every theme.
const ORANGE: Color32 = Color32::from_rgb(0xff, 0x9e, 0x3d);

/// Makes a color lighter or darker, just until it can be read on all these backgrounds.
fn readable(c: Color32, ink: Color32, on: &[Color32]) -> Color32 {
    let end = if brightness(ink) > brightness(on[0]) { Color32::WHITE } else { Color32::BLACK };
    let mut steps = (0..=40).map(|i| c.lerp_to_gamma(end, i as f32 / 40.0));
    steps.find(|c| on.iter().all(|b| contrast(*c, *b) >= READABLE)).unwrap_or(ink)
}

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

/// The fonts with letters of one width, which the window can draw.
pub fn fonts() -> Vec<String> {
    let args = [":lang=en", "-f", "%{family[0]}\t%{fontformat}\t%{spacing}\n"];
    let out = std::process::Command::new("fc-list").args(args).output().map(|o| o.stdout).unwrap_or_default();
    families(&String::from_utf8_lossy(&out))
}

fn families(list: &str) -> Vec<String> {
    let mut all: Vec<String> = list
        .lines()
        .filter_map(|l| {
            let mut parts = l.split('\t');
            let (name, format, spacing) = (parts.next()?, parts.next()?, parts.next()?);
            let fixed = !spacing.is_empty() && spacing != "0" || ["mono", "code"].iter().any(|w| name.to_lowercase().contains(w));
            (fixed && ["TrueType", "CFF"].contains(&format)).then(|| name.to_owned())
        })
        .collect();
    all.sort_by_key(|n| n.to_lowercase());
    all.dedup();
    all
}

/// The font file for one style, as fontconfig resolves it, and the place of the font in it.
fn font_file(family: &str, style: &str) -> Option<(Vec<u8>, u32)> {
    // These mean something in its patterns.
    let mut name = String::new();
    for c in family.chars() {
        if "\\:,-".contains(c) {
            name.push('\\');
        }
        name.push(c);
    }
    let out = std::process::Command::new("fc-match")
        .args(["-f", "%{file}\t%{index}", &format!("{name}:style={style}")])
        .output()
        .ok()?;
    let out = String::from_utf8(out.stdout).ok()?;
    let (file, index) = out.split_once('\t')?;
    // The upper half names a variant of a variable font.
    Some((std::fs::read(file).ok()?, index.parse::<u32>().unwrap_or(0) & 0xffff))
}

/// Loads the fonts and applies the active theme.
pub fn apply(ctx: &egui::Context) {
    load_fonts(ctx);
    style(ctx);
}

fn load_fonts(ctx: &egui::Context) {
    let t = t();
    let mut fonts = egui::FontDefinitions::default();
    let fallback = fonts.families.get(&FontFamily::Monospace).cloned().unwrap_or_default();
    let mut add = |key: &str, style: &str| -> Vec<String> {
        let mut names = Vec::new();
        if let Some((bytes, index)) = font_file(&t.font, style) {
            fonts.font_data.insert(key.into(), Arc::new(egui::FontData { index, ..egui::FontData::from_owned(bytes) }));
            names.push(key.to_owned());
        }
        names.extend(fallback.iter().cloned());
        names
    };
    let normal = add("regular", "Regular");
    let strong = add("bold", "Bold");
    fonts.families.insert(FontFamily::Proportional, normal.clone());
    fonts.families.insert(FontFamily::Monospace, normal);
    fonts.families.insert(FontFamily::Name("bold".into()), strong);
    ctx.set_fonts(fonts);
}

fn style(ctx: &egui::Context) {
    let t = t();
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        for font in s.text_styles.values_mut() {
            *font = regular(t.text);
        }
        s.animation_time = 0.0;
        s.spacing.item_spacing = egui::vec2(6.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 4.0);
        s.spacing.scroll = egui::style::ScrollStyle::thin();
        s.spacing.scroll.floating_allocated_width = 0.0;
        s.interaction.tooltip_delay = 0.4;
        let v = &mut s.visuals;
        v.dark_mode = !t.is_light();
        v.panel_fill = t.bg;
        v.window_fill = t.surface;
        v.extreme_bg_color = t.bg;
        v.faint_bg_color = t.raised;
        v.window_stroke = Stroke::new(1.0, t.line);
        let corners = CornerRadius::from(t.radius);
        v.window_corner_radius = corners;
        v.menu_corner_radius = corners;
        v.window_shadow = egui::Shadow::NONE;
        v.popup_shadow = egui::Shadow::NONE;
        v.selection.bg_fill = t.accent.gamma_multiply(0.35);
        v.selection.stroke = Stroke::new(1.0, t.ink);
        v.hyperlink_color = t.ink;
        v.error_fg_color = t.error;
        v.warn_fg_color = t.error;
        // A blinking cursor would redraw the window forever.
        v.text_cursor.blink = false;
        v.text_cursor.stroke = Stroke::new(2.0, t.accent);
        for w in [
            &mut v.widgets.noninteractive,
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            w.corner_radius = CornerRadius::from(t.radius * 0.6);
            w.expansion = 0.0;
            w.bg_stroke = Stroke::new(1.0, t.line);
            w.fg_stroke = Stroke::new(1.0, t.ink);
            w.bg_fill = t.surface;
            w.weak_bg_fill = t.surface;
        }
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, t.muted);
        v.widgets.active.bg_stroke = Stroke::new(1.0, t.muted);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changes(pairs: &[(&str, &str)]) -> Changes {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn letters_of_the_settings_win() {
        let mut t = build("nord", &Table::new(), &Changes::new()).unwrap();
        let plain = t.clone();
        t.write(&Letters::default());
        assert_eq!(t, plain);
        t.write(&Letters { font: " Fox Mono ".into(), size: 26.0, line_height: 9.0 });
        assert_eq!((t.font.as_str(), t.text, t.small, t.label, t.line_height), ("Fox Mono", 26.0, 24.0, 22.0, 3.0));
    }

    #[test]
    fn only_fonts_that_fit_are_offered() {
        let list = "Owl Mono\tTrueType\t100\nDen Code\tCFF\t\nSerif\tTrueType\t\nOld\tPCF\t110\nbear\tCFF\t90\nOwl Mono\tTrueType\t100\n";
        assert_eq!(families(list), ["bear", "Den Code", "Owl Mono"]);
    }

    #[test]
    fn user_file_replaces_only_its_keys() {
        let user: Table = "accent = \"#112233\"\ntext = 15.0".parse().unwrap();
        for name in ["night", "nord"] {
            let (plain, t) = (build(name, &Table::new(), &Changes::new()).unwrap(), build(name, &user, &Changes::new()).unwrap());
            assert_eq!((t.accent, t.text), (Color32::from_rgb(0x11, 0x22, 0x33), 15.0));
            assert_eq!((t.bg, t.ink, t.surface), (plain.bg, plain.ink, plain.surface));
        }
    }

    #[test]
    fn changed_colors_are_exact_and_panels_follow_the_background() {
        let none = Table::new();
        let t = build("night", &none, &changes(&[("bg", "#ffffff"), ("ink", "#000000"), ("muted", "#eee")])).unwrap();
        assert_eq!((t.bg, t.muted), (Color32::WHITE, Color32::from_rgb(0xee, 0xee, 0xee)));
        assert!(brightness(t.surface) > 0.8 && brightness(t.raised) > 0.8 && t.is_light());
        for (key, _) in COLORS {
            let t = build("dracula", &none, &changes(&[(key, "#123456")])).unwrap();
            assert_eq!(hex(t.color(key)), "#123456", "{key}");
        }
    }

    #[test]
    fn bad_values_are_reported() {
        let error = |user: &str, c: &[(&str, &str)]| build("night", &user.parse().unwrap(), &changes(c)).unwrap_err();
        assert!(error("accent = \"purple\"", &[]).contains("accent"));
        assert!(error("text = \"big\"", &[]).contains("theme.toml"));
        assert!(error("", &[("bg", "#12")]).contains("bg"));
        assert!(build("nope", &Table::new(), &Changes::new()).unwrap_err().contains("nope"));
        assert_eq!(parse_color("7aa2f7"), parse_color(" #7AA2F7 "));
    }

    #[test]
    fn every_theme_is_complete_and_readable() {
        assert_eq!(PALETTES.parse::<Table>().unwrap().len() + 1, NAMES.len());
        for name in NAMES {
            let t = build(name, &Table::new(), &Changes::new()).unwrap();
            for bg in [t.bg, t.surface, t.raised] {
                for (key, _) in &COLORS[3..] {
                    let c = contrast(t.color(key), bg);
                    assert!(c >= READABLE, "{name}: {key} on {bg:?} has a contrast of {c:.1}");
                }
            }
            assert!(contrast(t.accent_ink, t.accent) >= READABLE, "{name}");
        }
    }
}
