//! Changing a file of the project in the window: a text box with colors and line numbers.

use super::view::Shown;
use super::{App, Event};
use crate::edit::{self, LARGEST, Unsaved};
use crate::highlight;
use crate::markdown;
use crate::theme::{regular, t};
use crate::ui::{Icon, Kind, button, panel, text};
use eframe::egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat};
use eframe::egui::text_edit::TextEditState;
use eframe::egui::{self, Align, Color32, Id, Key, Layout, Margin, Modifiers, Rect, Response, TextBuffer, Ui, Vec2, pos2};
use std::ops::Range;
use std::path::PathBuf;
use std::time::Instant;

/// All states for undo together take about this much at most.
const UNDO: usize = 24 << 20;

/// A text with its colors, and what they were made for.
pub type Colored = Option<(u64, LayoutJob)>;

/// A text box that fills its place.
pub struct Writing<'a> {
    pub id: Id,
    /// The name of the file, for the colors and for what Tab does.
    pub file: &'a str,
    /// With line numbers, and without breaking the lines.
    pub code: bool,
    /// False shows the text, and lets the user mark it.
    pub on: bool,
    /// It gets the cursor.
    pub begin: bool,
    /// Places that were found, and the chosen one.
    pub found: &'a [(usize, Range<usize>)],
    pub chosen: usize,
}

impl Writing<'_> {
    /// Draws it in a scroll area. Returns the text box.
    pub fn show(self, ui: &mut Ui, value: &mut String, colored: &mut Colored) -> Response {
        let t = t();
        let height = (t.text * t.line_height).round();
        let letter = t.text * 0.6;
        let lines = value.bytes().filter(|b| *b == b'\n').count() + 1;
        let digits = lines.to_string().len();
        let left = if self.code { (digits + 2) as f32 * letter + 12.0 } else { 0.0 };
        if self.on && ui.memory(|m| m.has_focus(self.id)) {
            self.keys(ui, value);
        }
        if TextEditState::load(ui.ctx(), self.id).is_none() {
            let mut state = TextEditState::default();
            let most = (UNDO / value.len().max(1)).clamp(20, 200);
            state.set_undoer(egui::util::undoer::Undoer::with_settings(egui::util::undoer::Settings { max_undos: most, ..Default::default() }));
            state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(0))));
            state.store(ui.ctx(), self.id);
        }
        let clip = ui.clip_rect();
        let language = self.file.rsplit('/').next().and_then(|n| n.rsplit_once('.')).map_or("", |(_, e)| e);
        let look = (language, self.found, self.chosen, t.ink, t.bg, markdown::color(highlight::Token::Keyword), t.text.to_bits(), height.to_bits());
        let look = egui::util::hash(look);
        let (code, found, chosen) = (self.code, self.found, self.chosen);
        let mut layouter = |ui: &Ui, buffer: &dyn TextBuffer, width: f32| {
            let s = buffer.as_str();
            let key = egui::util::hash((s, look));
            if colored.as_ref().is_none_or(|(k, _)| *k != key) {
                *colored = Some((key, job(s, &language.to_lowercase(), height, found, chosen)));
            }
            let mut job = colored.as_ref().map(|(_, j)| j.clone()).unwrap_or_default();
            job.wrap.max_width = if code { f32::INFINITY } else { width };
            ui.fonts_mut(|f| f.layout_job(job))
        };
        let r = egui::TextEdit::multiline(value)
            .id(self.id)
            .layouter(&mut layouter)
            .interactive(self.on)
            .lock_focus(true)
            .frame(egui::Frame::NONE)
            .margin(Margin { left: left as i8, right: 12, top: 0, bottom: 0 })
            .desired_width(ui.available_width() - left - 12.0)
            .desired_rows(((ui.available_height() / height) as usize).max(3))
            .show(ui);
        let (response, origin) = (r.response.response, r.galley_pos);
        if self.code {
            // The numbers stay in sight when the text moves to the side.
            let strip = Rect::from_min_max(pos2(clip.left(), clip.top()), pos2(clip.left() + left - letter, clip.bottom()));
            ui.painter().rect_filled(strip, 0.0, t.surface);
            let row = |y: f32| ((y - origin.y) / height).max(0.0) as usize;
            for i in row(clip.top())..(row(clip.bottom()) + 1).min(lines) {
                let at = pos2(clip.left() + 12.0, origin.y + i as f32 * height);
                ui.painter().text(at, egui::Align2::LEFT_TOP, format!("{:>digits$}", i + 1), regular(t.text), t.muted);
            }
        }
        if self.begin {
            response.request_focus();
        }
        response
    }

    /// Tab, Shift+Tab and Enter do more than in a message.
    fn keys(&self, ui: &Ui, value: &mut String) {
        let Some(mut state) = TextEditState::load(ui.ctx(), self.id) else { return };
        let Some(range) = state.cursor.char_range() else { return };
        let marked = range.as_sorted_char_range();
        let marked = (marked.start.0, marked.end.0);
        let (back, step, enter) = ui.input_mut(|i| {
            let back = i.consume_key(Modifiers::SHIFT, Key::Tab);
            (back, i.consume_key(Modifiers::NONE, Key::Tab), i.consume_key(Modifiers::NONE, Key::Enter))
        });
        let new = match () {
            _ if back || step => edit::tab(value, marked, back, &edit::step(value, self.file)),
            _ if enter => {
                let at = edit::enter(value, marked);
                (at, at)
            }
            _ => return,
        };
        state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(new.0), CCursor::new(new.1))));
        state.store(ui.ctx(), self.id);
    }
}

/// The text with colors, and a background for what was found.
fn job(s: &str, language: &str, height: f32, found: &[(usize, Range<usize>)], chosen: usize) -> LayoutJob {
    let t = t();
    let mut job = LayoutJob { text: s.to_owned(), ..Default::default() };
    let mut add = |range: Range<usize>, color, background| {
        // The cursor in an empty text is as high as a letter.
        if range.is_empty() && !s.is_empty() {
            return;
        }
        let format = TextFormat { font_id: regular(t.text), color, background, line_height: Some(height), ..Default::default() };
        if let Some(last) = job.sections.last_mut().filter(|l: &&mut egui::text::LayoutSection| l.format == format) {
            last.byte_range.end = range.end.into();
        } else {
            job.sections.push(egui::text::LayoutSection { leading_space: 0.0, wrap_indent: 0.0, byte_range: range.start.into()..range.end.into(), format });
        }
    };
    if s.is_empty() {
        add(0..0, t.ink, Color32::TRANSPARENT);
    }
    let mut next = 0;
    for (range, token) in highlight::tokens(language, s) {
        let (mut from, color) = (range.start, markdown::color(token));
        while let Some((_, f)) = found.get(next).filter(|(_, f)| f.start < range.end) {
            let (start, end) = (f.start.max(from), f.end.min(range.end));
            add(from..start, color, Color32::TRANSPARENT);
            match next == chosen {
                true => add(start..end, t.accent_ink, t.accent),
                false => add(start..end, color, t.accent.gamma_multiply(0.35)),
            }
            from = end.max(from);
            if f.end > range.end {
                break;
            }
            next += 1;
        }
        add(from..range.end, color, Color32::TRANSPARENT);
    }
    job
}

/// A file that the user changes.
pub struct Edit {
    pub text: String,
    /// What the file has, as far as Huli knows.
    saved: String,
    crlf: bool,
    /// What another program wrote into it since then.
    theirs: Option<String>,
    /// The pencil is chosen, and not the lock.
    pub on: bool,
    saving: bool,
    /// When it was saved. What was read before that is old.
    wrote: Option<Instant>,
    pub begin: bool,
    colored: Colored,
    /// For the search: the text it was last done in.
    pub searched: Option<u64>,
}

impl Edit {
    pub fn is_unsaved(&self) -> bool {
        self.text != self.saved
    }
}

enum Do {
    Save,
    Mine,
    Theirs,
    Away,
}

impl App {
    /// The open file with its place on the disk, when it can be changed. Results of tasks stay as they are.
    fn place(&self, path: &str) -> Option<PathBuf> {
        let copy = self.current_chat().is_some_and(|c| c.errand.is_some());
        self.project().filter(|_| !copy).map(|p| p.join(path))
    }

    pub fn edit_of(&self, path: &str) -> Option<&Edit> {
        self.edits.get(&self.place(path)?)
    }

    pub fn is_unsaved(&self, path: &str) -> bool {
        self.edit_of(path).is_some_and(Edit::is_unsaved)
    }

    /// Why the shown file cannot be changed here. Nothing when it can.
    pub fn no_edit(&self, path: &str, raw: &str) -> Option<&'static str> {
        match () {
            _ if self.place(path).is_none() => Some("this belongs to a task. keep its result first"),
            _ if raw.len() > LARGEST => Some("this file is too large to change here"),
            _ => None,
        }
    }

    /// Changes between the lock and the pencil.
    pub fn set_edit(&mut self, path: &str, raw: &str, on: bool) {
        let Some(file) = self.place(path) else { return };
        if on {
            let new = || {
                let (text, crlf) = edit::normal(raw.to_owned());
                Edit { saved: text.clone(), text, crlf, theirs: None, on, saving: false, wrote: None, begin: true, colored: None, searched: None }
            };
            let e = self.edits.entry(file).or_insert_with(new);
            (e.on, e.begin) = (true, true);
            self.view.focus_input = false;
            self.view.tabs.keep(path);
        } else if let Some(e) = self.edits.get_mut(&file) {
            e.on = false;
            if !e.is_unsaved() && !e.saving {
                self.edits.remove(&file);
            }
            self.view.focus_input = true;
        }
    }

    /// The cursor goes into a file that is being changed.
    pub fn focus_edit(&mut self, path: &str) {
        let Some(file) = self.place(path) else { return };
        if let Some(e) = self.edits.get_mut(&file).filter(|e| e.on) {
            e.begin = true;
            self.view.focus_input = false;
        }
    }

    /// What was searched for was looked for in this text.
    pub fn searched(&mut self, path: &str, text: Option<u64>) {
        if let Some(e) = self.place(path).and_then(|f| self.edits.get_mut(&f)) {
            e.searched = text;
        }
    }

    /// Escape: from the pencil back to the lock. Returns whether that was possible.
    pub fn leave_edit(&mut self) -> bool {
        let Some(path) = self.view.tabs.shown().map(|o| o.path.clone()) else { return false };
        if self.edit_of(&path).is_none_or(|e| !e.on) {
            return false;
        }
        self.view.tabs.stay();
        self.set_edit(&path, "", false);
        true
    }

    /// A file without changes is not being changed any more.
    pub fn forget_edit(&mut self, path: &str) {
        if let Some(file) = self.place(path).filter(|f| self.edits.get(f).is_some_and(|e| !e.is_unsaved())) {
            self.edits.remove(&file);
        }
    }

    /// Writes the changes of a file to the disk.
    pub fn save_edit(&mut self, path: &str) {
        let Some(file) = self.place(path) else { return };
        let Some(e) = self.edits.get_mut(&file).filter(|e| !e.saving && e.is_unsaved()) else { return };
        e.saving = true;
        let (text, base, crlf, events) = (e.text.clone(), e.saved.clone(), e.crlf, self.events.clone());
        std::thread::spawn(move || {
            let result = edit::save(&file, &base, &text, crlf).map_err(|e| e.to_string());
            events.send(Event::Saved(file, text, result));
        });
    }

    pub fn save_open_edit(&mut self) {
        if let Some(path) = self.view.tabs.shown().map(|t| t.path.clone()) {
            self.save_edit(&path);
        }
    }

    pub fn saved_edit(&mut self, file: PathBuf, text: String, result: Result<Option<String>, String>) {
        let Some(e) = self.edits.get_mut(&file) else { return };
        e.saving = false;
        match result {
            Ok(None) => {
                (e.saved, e.theirs, e.wrote) = (text, None, Some(Instant::now()));
                let gone = !e.on && !e.is_unsaved();
                if gone {
                    self.edits.remove(&file);
                }
                let closing = self.project().cloned().and_then(|p| self.view.tabs.close_asked(&p, &file));
                if let Some(path) = closing.filter(|p| !self.is_unsaved(p)) {
                    self.edits.remove(&file);
                    self.close_path(&path);
                }
                self.check_git();
            }
            Ok(Some(theirs)) => e.theirs = Some(theirs),
            Err(why) => self.problem = Some(format!("{} can't be saved: {why}", super::view::short(&file))),
        }
        self.view.typed = true;
    }

    /// The file was read again, at this time.
    pub fn compare_edit(&mut self, file: &PathBuf, raw: &str, read: Instant) {
        let Some(e) = self.edits.get_mut(file) else { return };
        if e.saving || e.wrote.is_some_and(|w| w > read) {
            return;
        }
        let (now, crlf) = edit::normal(raw.to_owned());
        match () {
            _ if now == e.saved => e.theirs = None,
            _ if now == e.text || !e.is_unsaved() => (e.saved, e.text, e.theirs, e.crlf) = (now.clone(), now, None, crlf),
            _ => e.theirs = Some(now),
        }
    }

    /// The box of the open file, with a bar above it when there is something to decide.
    pub fn edit_page(&mut self, ui: &mut Ui, path: &str, found: &[(usize, Range<usize>)], chosen: usize, jump: bool) {
        let t = t();
        let closing = self.view.tabs.shown().is_some_and(|t| t.closing);
        let Some(file) = self.place(path) else { return };
        let Some(e) = self.edits.get_mut(&file) else { return };
        let mut wish = None;
        let mut bar = |ui: &mut Ui, what: &str, all: [(&str, Kind, Do); 2]| {
            panel(t.raised, t.warning, Margin::symmetric(12, 7)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        for (name, kind, does) in all {
                            if button(name).kind(kind).show(ui).clicked() {
                                wish = Some(does);
                            }
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| text(ui, what, t.small, t.ink));
                    });
                });
            });
        };
        if e.theirs.is_some() {
            let what = "this file has changed on the disk, and you have changed it here";
            bar(ui, what, [("take the new one", Kind::Small, Do::Theirs), ("keep mine", Kind::Small, Do::Mine)]);
        } else if closing && e.is_unsaved() {
            bar(ui, "your changes are not saved", [("throw away", Kind::Small, Do::Away), ("save", Kind::Small, Do::Save)]);
        }
        panel(t.surface, if e.on { t.muted } else { t.line }, Margin::same(1)).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            super::view::show_scroll_bars(ui);
            let mut area = egui::ScrollArea::both().id_salt(("edit", path)).auto_shrink(false);
            if let Some((line, place)) = found.get(chosen).filter(|_| jump) {
                let (height, letter, room) = ((t.text * t.line_height).round(), t.text * 0.6, ui.available_size());
                area = area.vertical_scroll_offset((*line as f32 * height - room.y / 2.0).max(0.0));
                let start = e.text[..place.start.min(e.text.len())].rfind('\n').map_or(0, |i| i + 1);
                let x = (e.text.get(start..place.end).map_or(0, |s| s.chars().count()) + 7) as f32 * letter;
                area = area.horizontal_scroll_offset(if x > room.x - 40.0 { x - room.x / 2.0 } else { 0.0 });
            }
            area.show(ui, |ui| {
                let id = Id::unique(("edit", &file));
                let begin = std::mem::take(&mut e.begin);
                let w = Writing { id, file: path, code: true, on: e.on, begin, found, chosen };
                if w.show(ui, &mut e.text, &mut e.colored).changed() {
                    self.view.typed = true;
                }
            });
        });
        match wish {
            None => {}
            Some(Do::Save) => self.save_edit(path),
            Some(Do::Mine) => {
                e.saved = e.theirs.take().unwrap_or_default();
                self.save_edit(path);
            }
            Some(Do::Theirs) => {
                e.saved = e.theirs.take().unwrap_or_default();
                e.text = e.saved.clone();
                self.view.typed = true;
            }
            Some(Do::Away) => {
                self.edits.remove(&file);
                self.view.typed = true;
                self.close_path(path);
            }
        }
    }

    /// All changes that are not saved, for the next start.
    pub fn unsaved_edits(&self) -> Vec<Unsaved> {
        let unsaved = self.edits.iter().filter(|(_, e)| e.is_unsaved());
        let mut all: Vec<_> = unsaved.map(|(file, e)| Unsaved { file: file.clone(), text: e.text.clone(), base: e.saved.clone(), crlf: e.crlf }).collect();
        all.sort_by(|a, b| a.file.cmp(&b.file));
        all
    }

    pub fn restore_edits(&mut self, all: Vec<Unsaved>) {
        for u in &all {
            let e = Edit { text: u.text.clone(), saved: u.base.clone(), crlf: u.crlf, theirs: None, on: true, saving: false, wrote: None, begin: false, colored: None, searched: None };
            self.edits.entry(u.file.clone()).or_insert(e);
        }
        self.kept_edits = Some(all);
        self.open_edits();
    }

    /// Files with changes that are not saved always have a tab.
    pub fn open_edits(&mut self) {
        let Some(project) = self.project().cloned() else { return };
        let all = self.edits.iter().filter(|(_, e)| e.is_unsaved());
        let mut mine: Vec<String> = all.filter_map(|(f, _)| Some(f.strip_prefix(&project).ok()?.to_string_lossy().into_owned())).collect();
        mine.sort();
        for path in mine {
            self.view.tabs.add(path);
        }
    }
}

/// The text of a file that is shown, as it is on the disk.
pub fn raw(page: &Option<Result<Shown, String>>) -> Option<&str> {
    match page {
        Some(Ok(Shown::Text(p))) => Some(&p.raw),
        _ => None,
    }
}

/// The lock and the pencil, next to each other. Returns what was clicked.
pub fn lock_or_pencil(ui: &mut Ui, on: bool, why_not: Option<&str>) -> Option<bool> {
    let all = [(Icon::Lock, "read"), (Icon::Edit, "edit")];
    let chosen = crate::ui::pair(ui, &all, usize::from(on), why_not)?;
    Some(chosen == 1)
}
