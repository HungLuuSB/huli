//! The window's look. All values come from `assets/theme.toml`, with overrides
//! from `~/.config/huli/theme.toml`.

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Stroke};
use crate::store::Look;
use serde::Deserialize;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

const DEFAULTS: &str = include_str!("../assets/theme.toml");

/// What a theme replaces in the defaults.
fn colors(look: Look) -> &'static str {
    match look {
        Look::Night => "",
        Look::Paper => include_str!("../assets/themes/paper.toml"),
        Look::Mono => include_str!("../assets/themes/mono.toml"),
    }
}

#[derive(Deserialize)]
struct Raw {
    bg: String,
    surface: String,
    raised: String,
    ink: String,
    muted: String,
    line: String,
    accent: String,
    accent_ink: String,
    error: String,
    added: String,
    fox: String,
    fox_cheek: String,
    fox_eye: String,
    code_keyword: String,
    code_string: String,
    code_number: String,
    code_function: String,
    font: String,
    text: f32,
    small: f32,
    label: f32,
    line_height: f32,
    sidebar: f32,
    column: f32,
    empty: f32,
}

#[derive(Clone, Debug)]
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
    pub added: Color32,
    pub fox: Color32,
    pub fox_cheek: Color32,
    pub fox_eye: Color32,
    pub code_keyword: Color32,
    pub code_string: Color32,
    pub code_number: Color32,
    pub code_function: Color32,
    pub font: String,
    pub text: f32,
    pub small: f32,
    pub label: f32,
    pub line_height: f32,
    pub sidebar: f32,
    pub column: f32,
    pub empty: f32,
}

/// All themes, in the order of [`Look::ALL`].
static THEMES: OnceLock<Vec<Theme>> = OnceLock::new();
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

/// The active theme.
pub fn t() -> &'static Theme {
    &THEMES.get_or_init(|| all(None).expect("the built-in themes are valid"))[ACTIVE.load(Ordering::Relaxed)]
}

fn all(user: Option<&str>) -> Result<Vec<Theme>, String> {
    Look::ALL.iter().map(|l| parse(*l, user)).collect()
}

fn color(name: &str, s: &str) -> Result<Color32, String> {
    Color32::from_hex(s).map_err(|_| format!("theme.toml: {name} = \"{s}\" is not a #rrggbb color"))
}

fn parse(look: Look, user: Option<&str>) -> Result<Theme, String> {
    let mut table: toml::Table = DEFAULTS.parse().map_err(|e| format!("built-in theme: {e}"))?;
    table.extend(colors(look).parse::<toml::Table>().map_err(|e| format!("built-in theme: {e}"))?);
    if let Some(user) = user {
        let over: toml::Table = user.parse().map_err(|e| format!("theme.toml: {e}"))?;
        table.extend(over);
    }
    let r: Raw = table.try_into().map_err(|e| format!("theme.toml: {e}"))?;
    Ok(Theme {
        bg: color("bg", &r.bg)?,
        surface: color("surface", &r.surface)?,
        raised: color("raised", &r.raised)?,
        ink: color("ink", &r.ink)?,
        muted: color("muted", &r.muted)?,
        line: color("line", &r.line)?,
        accent: color("accent", &r.accent)?,
        accent_ink: color("accent_ink", &r.accent_ink)?,
        error: color("error", &r.error)?,
        added: color("added", &r.added)?,
        fox: color("fox", &r.fox)?,
        fox_cheek: color("fox_cheek", &r.fox_cheek)?,
        fox_eye: color("fox_eye", &r.fox_eye)?,
        code_keyword: color("code_keyword", &r.code_keyword)?,
        code_string: color("code_string", &r.code_string)?,
        code_number: color("code_number", &r.code_number)?,
        code_function: color("code_function", &r.code_function)?,
        font: r.font,
        text: r.text.clamp(8.0, 40.0),
        small: r.small.clamp(8.0, 40.0),
        label: r.label.clamp(8.0, 40.0),
        line_height: r.line_height.clamp(1.0, 3.0),
        sidebar: r.sidebar.clamp(160.0, 600.0),
        column: r.column.clamp(300.0, 4000.0),
        empty: r.empty.clamp(300.0, 4000.0),
    })
}

/// Loads the themes. A broken user file gives the built-in ones and a message.
pub fn init(user: Option<&str>) -> Option<String> {
    let (themes, problem) = match all(user) {
        Ok(themes) => (themes, None),
        Err(e) => (all(None).expect("the built-in themes are valid"), Some(e)),
    };
    let _ = THEMES.set(themes);
    problem
}

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

/// The font file for one style, as fontconfig resolves it.
fn font_file(family: &str, style: &str) -> Option<Vec<u8>> {
    let out = std::process::Command::new("fc-match")
        .args(["-f", "%{file}", &format!("{family}:style={style}")])
        .output()
        .ok()?;
    std::fs::read(String::from_utf8(out.stdout).ok()?).ok()
}

/// Loads the fonts and applies the active theme.
pub fn apply(ctx: &egui::Context) {
    let t = t();
    let mut fonts = egui::FontDefinitions::default();
    let fallback = fonts.families.get(&FontFamily::Monospace).cloned().unwrap_or_default();
    let mut add = |key: &str, style: &str| -> Vec<String> {
        let mut names = Vec::new();
        if let Some(bytes) = font_file(&t.font, style) {
            fonts.font_data.insert(key.into(), Arc::new(egui::FontData::from_owned(bytes)));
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
    style(ctx);
}

/// Changes the colors of a running window.
pub fn select(ctx: &egui::Context, look: Look) {
    ACTIVE.store(look as usize, Ordering::Relaxed);
    style(ctx);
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
        v.dark_mode = t.bg.intensity() < 0.5;
        v.panel_fill = t.bg;
        v.window_fill = t.surface;
        v.extreme_bg_color = t.bg;
        v.faint_bg_color = t.raised;
        v.window_stroke = Stroke::new(1.0, t.line);
        v.window_corner_radius = CornerRadius::ZERO;
        v.menu_corner_radius = CornerRadius::ZERO;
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
            w.corner_radius = CornerRadius::ZERO;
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

    #[test]
    fn user_file_replaces_only_its_keys() {
        let t = parse(Look::Night, Some("accent = \"#112233\"")).unwrap();
        assert_eq!(t.accent, Color32::from_rgb(0x11, 0x22, 0x33));
        assert_eq!(t.bg, Color32::from_rgb(0x0b, 0x0d, 0x0c));
    }

    #[test]
    fn bad_values_are_reported() {
        assert!(parse(Look::Night, Some("accent = \"purple\"")).unwrap_err().contains("accent"));
        assert!(parse(Look::Night, Some("text = \"big\"")).is_err());
    }

    /// The usual contrast formula for text on a background.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let light = |c: Color32| {
            let [r, g, b, _] = egui::Rgba::from(c).to_array();
            0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
        };
        light(a).max(light(b)) / light(a).min(light(b))
    }

    #[test]
    fn every_theme_is_readable() {
        for (look, t) in Look::ALL.iter().zip(all(None).unwrap()) {
            for bg in [t.bg, t.surface, t.raised] {
                for ink in [t.ink, t.muted, t.accent, t.error, t.code_keyword, t.code_string, t.code_number, t.code_function] {
                    assert!(contrast(ink, bg) >= 4.5, "{look:?}: {ink:?} on {bg:?} is {:.1}", contrast(ink, bg));
                }
            }
            assert!(contrast(t.accent_ink, t.accent) >= 4.5);
        }
    }
}
