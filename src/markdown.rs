//! Markdown for replies: parsed into blocks, drawn as selectable text.

use crate::diff;
use crate::highlight::{self, Token};
use crate::theme::{bold, regular, t};
use crate::ui::{Button, Icon, Kind, button, icon_button, panel};
use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{self, Align, Label, Layout, Margin, Pos2, Rect, ScrollArea, Sense, Stroke, Ui, UiBuilder, pos2, vec2};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<String>,
}

type Line = Vec<Span>;

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Text(Line),
    Heading(u8, Line),
    Code { lang: String, text: String },
    Quote(Vec<Block>),
    List { start: Option<u64>, items: Vec<Vec<Block>> },
    /// With the side on which the text of each column stands.
    Table { head: Vec<Line>, rows: Vec<Vec<Line>>, sides: Vec<Align> },
    Rule,
}

pub fn parse(source: &str) -> Vec<Block> {
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    Builder { events: Parser::new_ext(source, options).collect::<Vec<_>>().into_iter(), style: Span::default() }.blocks()
}

struct Builder<'a> {
    events: std::vec::IntoIter<Event<'a>>,
    style: Span,
}

impl Builder<'_> {
    /// Blocks up to the end of the enclosing block.
    fn blocks(&mut self) -> Vec<Block> {
        let mut out = Vec::new();
        let mut loose = Line::new(); // text of tight list items, which has no paragraph
        while let Some(e) = self.events.next() {
            if self.inline(&e, &mut loose) {
                continue;
            }
            if !loose.is_empty() {
                out.push(Block::Text(std::mem::take(&mut loose)));
            }
            match e {
                Event::Start(Tag::Paragraph) => out.push(Block::Text(self.line())),
                Event::Start(Tag::Heading { level, .. }) => out.push(Block::Heading(depth(level), self.line())),
                Event::Start(Tag::CodeBlock(kind)) => {
                    let lang = match kind {
                        CodeBlockKind::Fenced(l) => l.split([' ', ',']).next().unwrap_or("").to_owned(),
                        CodeBlockKind::Indented => String::new(),
                    };
                    let mut text = String::new();
                    for e in self.events.by_ref() {
                        match e {
                            Event::Text(s) => text += &s,
                            Event::End(TagEnd::CodeBlock) => break,
                            _ => {}
                        }
                    }
                    text.truncate(text.trim_end_matches('\n').len());
                    out.push(Block::Code { lang, text });
                }
                Event::Start(Tag::BlockQuote(_)) => out.push(Block::Quote(self.blocks())),
                Event::Start(Tag::List(start)) => {
                    let mut items = Vec::new();
                    while let Some(Event::Start(Tag::Item)) = self.events.next() {
                        items.push(self.blocks());
                    }
                    out.push(Block::List { start, items });
                }
                Event::Start(Tag::Table(sides)) => {
                    let side = |a| match a {
                        Alignment::Right => Align::Max,
                        Alignment::Center => Align::Center,
                        _ => Align::Min,
                    };
                    let sides = sides.into_iter().map(side).collect();
                    let (mut head, mut rows) = (Vec::new(), Vec::new());
                    while let Some(e) = self.events.next() {
                        match e {
                            Event::Start(Tag::TableHead) => head = self.cells(),
                            Event::Start(Tag::TableRow) => rows.push(self.cells()),
                            Event::End(TagEnd::Table) => break,
                            _ => {}
                        }
                    }
                    out.push(Block::Table { head, rows, sides });
                }
                Event::Start(_) => out.extend(self.blocks()),
                Event::Rule => out.push(Block::Rule),
                Event::End(_) => break,
                _ => {}
            }
        }
        if !loose.is_empty() {
            out.push(Block::Text(loose));
        }
        out
    }

    fn cells(&mut self) -> Vec<Line> {
        let mut out = Vec::new();
        while let Some(Event::Start(Tag::TableCell)) = self.events.next() {
            out.push(self.line());
        }
        out
    }

    /// Inline content up to the end of the enclosing block.
    fn line(&mut self) -> Line {
        let mut line = Line::new();
        while let Some(e) = self.events.next() {
            if !self.inline(&e, &mut line) {
                break;
            }
        }
        line
    }

    /// Handles an inline event. Returns false for anything else.
    fn inline(&mut self, e: &Event, line: &mut Line) -> bool {
        let mut push = |text: &str, code: bool| line.push(Span { text: text.to_owned(), code, ..self.style.clone() });
        match e {
            Event::Text(s) | Event::Html(s) | Event::InlineHtml(s) => push(s, false),
            Event::Code(s) => push(s, true),
            Event::SoftBreak => push(" ", false),
            Event::HardBreak => push("\n", false),
            Event::TaskListMarker(done) => push(if *done { "[x] " } else { "[ ] " }, false),
            Event::Start(Tag::Strong) => self.style.bold = true,
            Event::End(TagEnd::Strong) => self.style.bold = false,
            Event::Start(Tag::Emphasis) => self.style.italic = true,
            Event::End(TagEnd::Emphasis) => self.style.italic = false,
            Event::Start(Tag::Strikethrough) => self.style.strike = true,
            Event::End(TagEnd::Strikethrough) => self.style.strike = false,
            Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                self.style.link = Some(dest_url.to_string());
            }
            Event::End(TagEnd::Link | TagEnd::Image) => self.style.link = None,
            _ => return false,
        }
        true
    }
}

fn depth(level: HeadingLevel) -> u8 {
    level as u8
}

/// Draws blocks below each other.
pub fn show(ui: &mut Ui, blocks: &[Block]) {
    let t = t();
    ui.spacing_mut().item_spacing.y = 10.0;
    for (i, block) in blocks.iter().enumerate() {
        match block {
            Block::Text(line) => inline(ui, line, t.text, t.ink, false),
            Block::Heading(level, line) => {
                if i > 0 {
                    ui.add_space(4.0);
                }
                let size = if *level <= 2 { t.text + 2.0 } else { t.text };
                inline(ui, line, size, t.accent, true);
            }
            Block::Code { lang, text } => code(ui, i, lang, text),
            Block::Quote(inner) => {
                let r = ui.horizontal_top(|ui| {
                    ui.add_space(8.0);
                    ui.vertical(|ui| show(ui, inner));
                });
                let r = r.response.rect;
                ui.painter().vline(r.left() + 1.0, r.y_range(), Stroke::new(2.0, t.line));
            }
            Block::List { start, items } => list(ui, *start, items),
            Block::Table { head, rows, sides } => table(ui, i, head, rows, sides),
            Block::Rule => {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 5.0), Sense::hover());
                ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0, t.line));
            }
        }
    }
}

fn job(line: &[Span], size: f32, color: egui::Color32, strong: bool) -> LayoutJob {
    let t = t();
    let mut job = LayoutJob::default();
    for s in line {
        job.append(
            &s.text,
            0.0,
            TextFormat {
                font_id: if strong || s.bold { bold(size) } else { regular(size) },
                color,
                line_height: Some((size * t.line_height).round()),
                background: if s.code { t.surface } else { egui::Color32::TRANSPARENT },
                italics: s.italic,
                underline: if s.link.is_some() { Stroke::new(1.0, t.muted) } else { Stroke::NONE },
                strikethrough: if s.strike { Stroke::new(1.0, color) } else { Stroke::NONE },
                valign: Align::Center,
                ..Default::default()
            },
        );
    }
    job
}

/// One line of text where only `code` looks different.
pub fn line(ui: &mut Ui, text: &str, size: f32, color: egui::Color32) -> egui::Response {
    ui.add(Label::new(job(&codes(text), size, color, false)).wrap())
}

/// Takes the text between two backticks as code. One that is alone stays as it is.
fn codes(text: &str) -> Line {
    let parts: Vec<&str> = text.split('`').collect();
    let span = |text: String, code| Span { text, code, ..Default::default() };
    if parts.len().is_multiple_of(2) {
        return vec![span(text.to_owned(), false)];
    }
    parts.iter().enumerate().filter(|(_, p)| !p.is_empty()).map(|(i, p)| span((*p).to_owned(), i % 2 == 1)).collect()
}

fn inline(ui: &mut Ui, line: &[Span], size: f32, color: egui::Color32, strong: bool) {
    let job = job(line, size, color, strong);
    if line.iter().all(|s| s.link.is_none()) {
        ui.add(Label::new(job).wrap());
        return;
    }
    let mut laid = job.clone();
    laid.wrap.max_width = ui.available_width();
    let galley = ui.fonts_mut(|f| f.layout_job(laid));
    let r = ui.add(Label::new(job).wrap().sense(Sense::click()));
    let Some(pos) = r.hover_pos() else { return };
    let mut at = galley.cursor_from_pos(pos - r.rect.min).index.0;
    let hit = line.iter().find(|s| {
        let n = s.text.chars().count();
        let here = at < n;
        at = at.saturating_sub(n);
        here
    });
    if let Some(url) = hit.and_then(|s| s.link.as_deref()) {
        ui.set_cursor_icon(egui::CursorIcon::PointingHand);
        let r = r.on_hover_text(url);
        if r.clicked() && (url.starts_with("https://") || url.starts_with("http://")) {
            open(url.to_owned());
        }
    }
}

/// Opens a link the user clicked in their own browser.
fn open(url: String) {
    std::thread::spawn(move || {
        let _ = std::process::Command::new("xdg-open").arg(url).status();
    });
}

/// A block of code with its name, and a button that copies it.
pub fn code(ui: &mut Ui, i: usize, lang: &str, text: &str) {
    let t = t();
    panel(t.surface, t.line, Margin::same(1)).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.set_width(ui.available_width());
        let head = ui
            .horizontal(|ui| {
                ui.add_space(9.0);
                let name = if lang.is_empty() { "text" } else { lang };
                ui.add(Label::new(egui::RichText::new(name).size(t.small).color(t.muted)).selectable(false));
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    copy_button(ui, text);
                    open_button(ui, lang, text);
                });
            })
            .response
            .rect;
        ui.painter().hline(head.x_range(), head.bottom(), Stroke::new(1.0, t.line));
        ScrollArea::horizontal().id_salt(("code", i)).show(ui, |ui| {
            egui::Frame::new().inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
                ui.add(Label::new(code_job(lang, text)).extend());
            });
        });
    });
}

/// The extensions that can show code, by its language: the folder and the name of each.
pub type Openers = std::sync::Arc<Vec<(String, String, String)>>;

/// The code that the user wants to see in an extension.
#[derive(Clone, Default)]
pub struct Opened {
    pub of: String,
    pub lang: String,
    pub text: String,
}

/// A button for an extension that can show this code.
fn open_button(ui: &mut Ui, lang: &str, text: &str) {
    let all = ui.data(|d| d.get_temp::<Openers>(egui::Id::NULL)).unwrap_or_default();
    let Some((_, of, name)) = all.iter().find(|(l, ..)| l.eq_ignore_ascii_case(lang)) else { return };
    if button(name).named(&format!("show in {name}")).icon(Icon::Play).kind(Kind::Quiet).show(ui).clicked() {
        ui.data_mut(|d| d.insert_temp(egui::Id::NULL, Opened { of: of.clone(), lang: lang.to_lowercase(), text: text.to_owned() }));
    }
}

/// Code or other text that keeps its lines, in a box of at most this height.
/// It stays at the end while more text comes. Without a limit, long lines are broken. Returns
/// its place, and whether a part of the text is out of sight.
pub fn code_box(ui: &mut Ui, lang: &str, text: &str, height: f32, live: bool) -> (Rect, bool) {
    let t = t();
    let shown = panel(t.surface, t.line, Margin::same(1)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let inside = egui::Frame::new().inner_margin(Margin::symmetric(12, 8));
        if height.is_infinite() {
            inside.show(ui, |ui| ui.add(Label::new(code_job(lang, text)).wrap()));
            return false;
        }
        // The window may end above the end of the box, which makes it no smaller.
        let area = ScrollArea::both().id_salt("box").max_height(height).min_scrolled_height(height).stick_to_bottom(live).show(ui, |ui| {
            inside.show(ui, |ui| ui.add(Label::new(code_job(lang, text)).extend()));
        });
        hides(&area)
    });
    (shown.response.rect, shown.inner)
}

/// The first two lines of some code, in a box to click on. `name` is for screen readers.
pub fn first_lines(ui: &mut Ui, lang: &str, text: &str, name: &str) -> egui::Response {
    let t = t();
    let mut job = code_job(lang, text);
    job.wrap = egui::text::TextWrapping { max_width: ui.available_width() - 26.0, max_rows: 2, break_anywhere: false, overflow_character: None };
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let more = match text.lines().count().saturating_sub(2) {
        0 => "…".to_owned(),
        1 => "… 1 more line".to_owned(),
        n => format!("… {n} more lines"),
    };
    let under = if galley.elided { (t.small * t.line_height).round() } else { 0.0 };
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), galley.size().y + under + 18.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let line = if response.hovered() { t.muted } else { t.line };
    ui.painter().rect(r, t.radius, t.surface, Stroke::new(1.0, line), egui::StrokeKind::Inside);
    let at = (r.min + vec2(13.0, 9.0)).round();
    if galley.elided {
        ui.painter().text(at + vec2(0.0, galley.size().y + under / 2.0), egui::Align2::LEFT_CENTER, more, regular(t.small), t.muted);
    }
    ui.painter().galley(at, galley, t.ink);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn hides(area: &egui::scroll_area::ScrollAreaOutput<()>) -> bool {
    let (all, seen) = (area.content_size, area.inner_rect.size());
    all.y > seen.y + 1.0 || all.x > seen.x + 1.0
}

/// Exactly what would change or run, with signs that could hide something made visible.
pub fn diff_box(ui: &mut Ui, lines: &[diff::Line], height: f32) -> (Rect, bool) {
    diff_lines(ui, lines, height, None).0
}

/// The same with lines that take a note. Some have one already. Returns the line that was clicked
/// too, and the place below it.
pub fn diff_with_notes(ui: &mut Ui, lines: &[diff::Line], height: f32, noted: &[usize]) -> ((Rect, bool), Option<(usize, Pos2)>) {
    diff_lines(ui, lines, height, Some(noted))
}

fn diff_lines(ui: &mut Ui, lines: &[diff::Line], height: f32, noted: Option<&[usize]>) -> ((Rect, bool), Option<(usize, Pos2)>) {
    let t = t();
    let mut job = LayoutJob::default();
    let line_height = Some((t.text * t.line_height).round());
    let mut add = |text: &str, color| {
        job.append(text, 0.0, TextFormat { font_id: regular(t.text), color, line_height, ..Default::default() });
    };
    // A command has no changes, and no numbers.
    let plain = lines.iter().all(|(kind, _)| *kind == ' ');
    let known = lines.iter().filter(|l| l.0 == '…').filter_map(|l| l.1.parse::<usize>().ok()).max();
    let digits = known.map_or(0, |n| (n + lines.len()).to_string().len());
    let mut number = None;
    let mut kinds = Vec::new();
    for (i, (kind, line)) in lines.iter().enumerate() {
        if *kind == '…' {
            number = line.parse::<usize>().ok();
            if i == 0 {
                continue;
            }
        }
        if !kinds.is_empty() {
            add("\n", t.muted);
        }
        kinds.push((*kind, i));
        if *kind == '…' {
            add(&format!("{:>digits$}", "…"), t.muted);
            continue;
        }
        if digits > 0 {
            // A line that goes has no place in the new text.
            let n = number.filter(|_| *kind != '-').map(|n| n.to_string()).unwrap_or_default();
            add(&format!("{n:>digits$} "), t.muted);
        }
        if *kind != '-' {
            number = number.map(|n| n + 1);
        }
        let color = match kind {
            '+' => t.added,
            '-' => t.error,
            _ if plain => t.ink,
            _ => t.muted,
        };
        let sign = if plain { String::new() } else { format!("{kind} ") };
        add(&format!("{sign}{}", visible(line)), color);
    }
    let mut clicked = None;
    let shown = panel(t.bg, t.line, Margin::same(1)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        // Without a limit it is as high as its text.
        let least = if height.is_infinite() { 1e6 } else { height };
        // Long lines are broken, so that no part of them is out of sight.
        let area = ScrollArea::vertical().id_salt("diff").max_height(height).min_scrolled_height(least).show(ui, |ui| {
            let sides = ui.available_rect_before_wrap().x_range();
            egui::Frame::new().inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                job.wrap.max_width = ui.available_width();
                let galley = ui.fonts_mut(|f| f.layout_job(job));
                let below = ui.painter().add(egui::Shape::Noop);
                let whole = Rect::from_x_y_ranges(sides, ui.cursor().top()..=ui.cursor().top() + galley.size().y);
                // The text lies above this, and can still be marked.
                let back = noted.map(|_| ui.interact(whole, ui.scope_id().with("lines"), Sense::click()));
                let label = ui.add(Label::new(galley.clone()));
                let place = label.rect.min;
                let pointer = back.as_ref().filter(|_| ui.rect_contains_pointer(whole)).and_then(|_| ui.input(|i| i.pointer.latest_pos()));
                let click = back.is_some_and(|b| b.clicked()) || noted.is_some() && label.clicked();
                let mut kind = kinds.iter();
                let mut now = kind.next();
                let mut rows = Vec::new();
                // From the top to the end of the line that is being gone through.
                let mut top = place.y;
                for row in &galley.rows {
                    let color = match now {
                        Some(('+', _)) => Some(t.added),
                        Some(('-', _)) => Some(t.error),
                        _ => None,
                    };
                    if let Some(color) = color {
                        let y = place.y + row.pos.y;
                        let r = egui::Rect::from_x_y_ranges(sides, y..=y + row.row.size.y);
                        rows.push(egui::Shape::rect_filled(r, 0.0, color.gamma_multiply(0.1)));
                    }
                    if row.ends_with_newline || std::ptr::eq(row, galley.rows.last().unwrap_or(row)) {
                        let line = Rect::from_x_y_ranges(sides, top..=place.y + row.pos.y + row.row.size.y);
                        top = line.bottom();
                        if let Some((_, i)) = now.filter(|(k, _)| *k != '…') {
                            let has = noted.is_some_and(|n| n.contains(i));
                            let hot = pointer.is_some_and(|p| line.y_range().contains(p.y) && p.y < line.bottom());
                            if has || hot {
                                let color = if has { t.accent } else { t.muted };
                                rows.push(egui::Shape::rect_filled(line, 0.0, color.gamma_multiply(0.14)));
                                rows.push(egui::Shape::rect_filled(line.with_max_x(line.left() + 2.0), 0.0, color));
                            }
                            if hot {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                clicked = click.then_some((*i, line.left_bottom()));
                            }
                        }
                        now = kind.next();
                    }
                }
                ui.painter().set(below, egui::Shape::Vec(rows));
            });
        });
        hides(&area)
    });
    ((shown.response.rect, shown.inner), clicked)
}

/// Writes out characters that do not show, or that change the order of others.
pub fn visible(line: &str) -> String {
    let hidden = |c: char| {
        c.is_control() && c != '\t'
            || matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}'..='\u{1160}' | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{e0000}'..='\u{e0fff}')
    };
    line.chars().map(|c| if hidden(c) { format!("\\u{{{:x}}}", c as u32) } else { c.to_string() }).collect()
}

pub fn color(token: Token) -> egui::Color32 {
    let t = t();
    match token {
        Token::Plain => t.ink,
        Token::Keyword => t.code_keyword,
        Token::String => t.code_string,
        Token::Number => t.code_number,
        Token::Function => t.code_function,
        Token::Comment => t.muted,
        Token::Added => t.added,
        Token::Removed => t.error,
    }
}

fn code_job(lang: &str, text: &str) -> LayoutJob {
    let t = t();
    let mut job = LayoutJob::default();
    for (range, token) in highlight::tokens(lang, text) {
        let color = color(token);
        let line_height = Some((t.text * t.line_height).round());
        job.append(&text[range], 0.0, TextFormat { font_id: regular(t.text), color, line_height, ..Default::default() });
    }
    job
}

/// A copy button that says so for a moment after a click.
pub fn copy_button(ui: &mut Ui, text: &str) {
    copy(ui, text, |copied| if copied { button("copied").icon(Icon::Check) } else { button("copy").icon(Icon::Copy) }.kind(Kind::Quiet));
}

/// Small buttons in the corner of a box that is already drawn: to copy its text, and to show all
/// of it or less, if `tall` says which one it is now. Returns whether that was clicked.
pub fn corner(ui: &mut Ui, place: Rect, text: &str, tall: Option<bool>) -> bool {
    // They stay in sight while a long text goes by.
    let top = (place.top().max(ui.clip_rect().top()) + 6.0).min(place.bottom() - 30.0).max(place.top() + 1.0);
    let mut at = Rect::from_min_size(egui::pos2(place.right() - 36.0, top), vec2(24.0, 24.0));
    let clip = ui.clip_rect().intersect(place);
    let mut clicked = false;
    if !text.trim().is_empty() {
        let mut ui = ui.new_child(UiBuilder::new().id_salt("copy").max_rect(at));
        ui.set_clip_rect(clip);
        ui.painter().rect_filled(at, t().radius * 0.6, t().surface);
        copy(&mut ui, text, |copied| if copied { icon_button(Icon::Check, "copied") } else { icon_button(Icon::Copy, "copy output") });
        at = at.translate(vec2(-26.0, 0.0));
    }
    if let Some(tall) = tall {
        let mut ui = ui.new_child(UiBuilder::new().id_salt("tall").max_rect(at));
        ui.set_clip_rect(clip);
        ui.painter().rect_filled(at, t().radius * 0.6, t().surface);
        let look = if tall { icon_button(Icon::Shrink, "show less") } else { icon_button(Icon::Expand, "show all") };
        clicked = look.show(&mut ui).clicked();
        if clicked {
            ui.memory_mut(|m| m.request_focus(egui::Id::unique("message")));
        }
    }
    clicked
}

fn copy(ui: &mut Ui, text: &str, look: fn(bool) -> Button<'static>) {
    let id = ui.next_auto_id().with("copied");
    let now = ui.input(|i| i.time);
    let copied = ui.data(|d| d.get_temp::<f64>(id)).is_some_and(|at| now - at < 1.5);
    if look(copied).show(ui).clicked() {
        ui.copy_text(text.to_owned());
        ui.data_mut(|d| d.insert_temp(id, now));
        // The next text goes to the message box, as before.
        ui.memory_mut(|m| m.request_focus(egui::Id::unique("message")));
        ui.request_repaint_after(std::time::Duration::from_millis(1600));
    }
}

fn list(ui: &mut Ui, start: Option<u64>, items: &[Vec<Block>]) {
    let t = t();
    let digits = start.map_or(1, |s| (s + items.len() as u64).to_string().len() + 1);
    let width = t.text * 0.6 * (digits as f32 + 1.0);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 4.0);
        for (n, item) in items.iter().enumerate() {
            ui.push_id(n, |ui| {
                ui.horizontal_top(|ui| {
                    ui.add_space(t.text * 0.6);
                    let marker = start.map_or_else(|| "•".to_owned(), |s| format!("{}.", s + n as u64));
                    let height = (t.text * t.line_height).round();
                    let (r, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
                    ui.painter().text(r.left_center(), egui::Align2::LEFT_CENTER, marker, regular(t.text), t.muted);
                    ui.vertical(|ui| show(ui, item));
                });
            });
        }
    });
}

fn table(ui: &mut Ui, i: usize, head: &[Line], rows: &[Vec<Line>], sides: &[Align]) {
    let t = t();
    let pad = vec2(12.0, 4.0);
    let columns = head.len().max(1);
    let all: Vec<(bool, &[Line])> =
        std::iter::once((true, head)).chain(rows.iter().map(|r| (false, r.as_slice()))).filter(|(is_head, row)| !is_head || row.iter().any(|c| !c.is_empty())).collect();
    let titled = all.first().is_some_and(|(is_head, _)| *is_head);
    let empty = Line::new();
    let jobs: Vec<Vec<LayoutJob>> = all
        .iter()
        .map(|(is_head, row)| {
            (0..columns)
                .map(|c| {
                    let color = if *is_head { t.muted } else { t.ink };
                    job(row.get(c).unwrap_or(&empty), t.text, color, *is_head)
                })
                .collect()
        })
        .collect();
    let mut widths = vec![0f32; columns];
    for row in &jobs {
        for (c, j) in row.iter().enumerate() {
            let mut j = j.clone();
            j.wrap.max_width = f32::INFINITY;
            widths[c] = widths[c].max(ui.fonts_mut(|f| f.layout_job(j)).size().x.ceil() + pad.x * 2.0);
        }
    }
    let (total, room) = (widths.iter().sum::<f32>(), ui.available_width() - 2.0);
    if total > room {
        // Narrow columns keep their width, the wide ones share the rest.
        let fair = room / columns as f32;
        let kept: f32 = widths.iter().filter(|w| **w <= fair).sum();
        let wide: f32 = widths.iter().filter(|w| **w > fair).sum();
        for w in widths.iter_mut().filter(|w| **w > fair) {
            *w = (*w / wide * (room - kept)).max(60.0);
        }
    }
    let line = Stroke::new(1.0, t.line);
    ScrollArea::horizontal().id_salt(("table", i)).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let origin = ui.cursor().min;
        let mut y = origin.y;
        let width: f32 = widths.iter().sum();
        for (n, row) in jobs.into_iter().enumerate() {
            let heights = row.iter().zip(&widths).map(|(j, w)| {
                let mut j = j.clone();
                j.wrap.max_width = w - pad.x * 2.0;
                ui.fonts_mut(|f| f.layout_job(j)).size().y
            });
            let height = heights.fold(0.0, f32::max) + pad.y * 2.0;
            let whole = Rect::from_min_size(pos2(origin.x, y), vec2(width, height));
            if n == 0 && titled {
                ui.painter().rect_filled(whole, t.radius, t.surface);
            } else if n > 0 {
                ui.painter().hline(whole.x_range(), y, line);
            }
            let mut x = origin.x;
            for (c, (j, w)) in row.into_iter().zip(&widths).enumerate() {
                let cell = Rect::from_min_size(pos2(x, y), vec2(*w, height));
                if c > 0 {
                    ui.painter().vline(x, cell.y_range(), line);
                }
                let mut inner = ui.new_child(UiBuilder::new().id_salt((n, c)).max_rect(cell.shrink2(pad)).layout(Layout::top_down(sides.get(c).copied().unwrap_or(Align::Min))));
                inner.add(Label::new(j).wrap());
                x += w;
            }
            y += height;
        }
        let whole = Rect::from_min_max(origin, pos2(origin.x + width, y));
        ui.painter().rect_stroke(whole, t.radius, line, egui::StrokeKind::Inside);
        ui.allocate_rect(whole, Sense::hover());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_hides_in_a_command() {
        assert_eq!(visible("ls\t-l ä"), "ls\t-l ä");
        assert_eq!(visible("ls\r\u{202e}x\u{200b}"), "ls\\u{d}\\u{202e}x\\u{200b}");
    }

    fn plain(line: &[Span]) -> String {
        line.iter().map(|s| s.text.as_str()).collect()
    }

    #[test]
    fn parses_the_common_blocks() {
        let b = parse("# Title\n\nSome **bold** `code`.\n\n```rust\nfn a() {}\n```\n\n- one\n- two\n  1. deep\n\n| a | b |\n|---|--:|\n| 1 | 2 |\n\n> quote\n\n---\n");
        assert!(matches!(&b[0], Block::Heading(1, l) if plain(l) == "Title"));
        assert!(matches!(&b[1], Block::Text(l) if l[1].bold && l[3].code));
        assert_eq!(b[2], Block::Code { lang: "rust".into(), text: "fn a() {}".into() });
        let Block::List { start: None, items } = &b[3] else { panic!("{:?}", b[3]) };
        assert_eq!(items.len(), 2);
        assert!(matches!(&items[1][1], Block::List { start: Some(1), .. }));
        let Block::Table { head, rows, sides } = &b[4] else { panic!("{:?}", b[4]) };
        assert_eq!((plain(&head[1]), plain(&rows[0][1])), ("b".into(), "2".into()));
        assert_eq!(sides, &[Align::Min, Align::Max]);
        assert!(matches!(&b[5], Block::Quote(_)));
        assert_eq!(b[6], Block::Rule);
    }

    #[test]
    fn unfinished_markdown_while_streaming_is_fine() {
        let full = "Text **bold\n\n```py\nprint(1)\n\n| a |\n|--\n- [x] [l](http://x";
        for (i, _) in full.char_indices() {
            parse(&full[..i]);
        }
        assert_eq!(parse("```py\nprint(1)"), [Block::Code { lang: "py".into(), text: "print(1)".into() }]);
    }

    #[test]
    fn only_pairs_of_backticks_are_code() {
        let all = |s: &str| codes(s).into_iter().map(|s| (s.text, s.code)).collect::<Vec<_>>();
        assert_eq!(all("run `make test` now"), [("run ".to_owned(), false), ("make test".into(), true), (" now".into(), false)]);
        assert_eq!(all("a ` alone"), [("a ` alone".to_owned(), false)]);
    }
}
