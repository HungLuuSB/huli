//! Saving the work in git: which files, and what the message says. Nothing is ever pushed.

use super::{App, Event};
use crate::git::{self, Change};
use crate::server::{Options, Request, Update};
use crate::store::{Message, Role, Sampling, Thinking};
use crate::theme::{regular, t};
use crate::ui::{Icon, Kind, button, elided, icon_button, panel, text};
use eframe::egui::{
    self, Align, CursorIcon, Frame, Id, Key, Label, Layout, Margin, Modifiers, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2,
    vec2,
};
use std::path::PathBuf;
use std::time::Instant;

const ASK: &str = "Write the message for a git commit of the changes below. The first line says what the change does, in at most \
    60 characters. Only when the reason is not obvious, add an empty line and one or two short sentences about it. Do not list \
    files. Write only the message, without quotes.";
/// A message is not longer.
const LONGEST: u32 = 300;

/// A commit that is being made ready.
pub struct Commit {
    folder: PathBuf,
    /// A closed one keeps its message.
    pub open: bool,
    /// Each with whether it is chosen. Nothing before git was asked.
    files: Option<Vec<(Change, bool)>>,
    message: String,
    writing: Option<Writing>,
    running: bool,
    problem: Option<String>,
    /// The box for the message has to get the cursor.
    begin: bool,
}

/// The model writes the message.
enum Writing {
    /// Git collects the changes for it.
    Reading,
    /// Dropping the request ends it.
    Asked(u64, #[allow(dead_code)] Request),
}

impl Commit {
    fn chosen(&self) -> Vec<Change> {
        self.files.iter().flatten().filter(|f| f.1).map(|f| f.0.clone()).collect()
    }
}

/// The message without what some models put around it.
fn clean(message: &str) -> String {
    let m = message.trim();
    let m = m.strip_prefix("```").and_then(|m| m.split_once('\n')).map_or(m, |(_, m)| m.trim_end().trim_end_matches("```"));
    m.trim().trim_matches(['"', '`']).trim().to_owned()
}

impl App {
    pub fn can_commit(&self) -> bool {
        self.project().is_some() && self.current_chat().is_none_or(|c| c.errand.is_none()) && !self.changes.is_empty()
    }

    /// Opens the box for a commit, or closes it.
    pub fn toggle_commit(&mut self) {
        let Some(folder) = self.project().cloned() else { return };
        match self.commit.as_mut().filter(|c| c.folder == folder) {
            Some(c) => (c.open, c.begin, c.problem) = (!c.open, true, None),
            None => {
                let (files, message) = (None, String::new());
                self.commit = Some(Commit { folder, open: true, files, message, writing: None, running: false, problem: None, begin: true });
            }
        }
        self.view.usage = false;
        self.leave_settings();
        // Only one of the two boxes may ask for the cursor.
        self.view.focus_input = !self.close_commit(false);
        self.check_git();
    }

    /// Whether the box is open for the open project. Closes it when that is wanted.
    pub fn close_commit(&mut self, close: bool) -> bool {
        let project = self.project().cloned();
        let Some(c) = self.commit.as_mut().filter(|c| c.open && Some(&c.folder) == project.as_ref()) else { return false };
        if close {
            (c.open, c.writing) = (false, None);
        }
        true
    }

    /// Git has looked again. What the user has chosen stays.
    pub fn uncommitted(&mut self, folder: &PathBuf, all: Vec<Change>) {
        let Some(c) = self.commit.as_mut().filter(|c| c.folder == *folder) else { return };
        let old = c.files.take().unwrap_or_default();
        let on = |f: &Change| old.iter().find(|(o, _)| o.path == f.path).map_or(!f.is_secret(), |o| o.1);
        c.files = Some(all.into_iter().map(|f| (f.clone(), on(&f))).collect());
    }

    /// Lets the model write the message.
    fn describe(&mut self) {
        let Some(c) = &mut self.commit else { return };
        (c.writing, c.problem) = (Some(Writing::Reading), None);
        let (folder, files, events) = (c.folder.clone(), c.chosen(), self.events.clone());
        std::thread::spawn(move || {
            let about = git::describe(&folder, &files);
            events.send(Event::Described(folder, about));
        });
    }

    pub fn described(&mut self, folder: &PathBuf, about: &str) {
        let Some(c) = self.commit.as_mut().filter(|c| c.folder == *folder && matches!(c.writing, Some(Writing::Reading))) else { return };
        self.next_id += 1;
        let options = Options {
            port: self.config.port,
            model: self.snapshot.model.clone(),
            system: String::new(),
            temperature: 0.3,
            thinking: Thinking::Off,
            thinking_budget: 0,
            sampling: Sampling { max_tokens: LONGEST, ..Default::default() },
            tools: Vec::new(),
            files: self.paths.files(),
        };
        let question = Message::new(Role::User, format!("{ASK}\n\n{about}"));
        c.message.clear();
        c.writing = Some(Writing::Asked(self.next_id, Request::start(self.next_id, options, vec![question], self.events.clone())));
    }

    /// Whether this request writes the message of a commit.
    pub fn is_commit(&self, id: u64) -> bool {
        self.commit.as_ref().is_some_and(|c| matches!(c.writing, Some(Writing::Asked(i, _)) if i == id))
    }

    pub fn commit_reply(&mut self, u: Update) {
        let Some(c) = &mut self.commit else { return };
        match u {
            Update::Text(s) => c.message += &s,
            Update::Done(_) => {
                c.message = clean(&c.message);
                (c.writing, c.begin) = (None, true);
            }
            Update::Failed(e) => (c.writing, c.problem) = (None, Some(e)),
            Update::Thinking(_) | Update::Calling(_) | Update::Tools(_) => {}
        }
    }

    fn save_commit(&mut self) {
        let Some(c) = &mut self.commit else { return };
        (c.running, c.problem) = (true, None);
        let (folder, files, message, events) = (c.folder.clone(), c.chosen(), c.message.trim().to_owned(), self.events.clone());
        std::thread::spawn(move || {
            let done = git::commit(&folder, &message, &files);
            events.send(Event::Committed(folder, done));
        });
    }

    pub fn committed(&mut self, folder: &PathBuf, result: Result<(), String>) {
        let Some(c) = self.commit.as_mut().filter(|c| c.folder == *folder) else { return };
        c.running = false;
        match result {
            Ok(()) => {
                self.commit = None;
                self.said = Some(("committed".into(), Instant::now()));
                self.view.focus_input = true;
            }
            Err(e) => c.problem = Some(e),
        }
        self.check_git();
    }

    /// The box for a commit, above the message box.
    pub fn commit_box(&mut self, ui: &mut Ui) {
        if self.view.usage || self.question().is_some() || !self.close_commit(false) {
            return;
        }
        let t = t();
        let free = self.snapshot.online() && self.active.is_none() && self.waiting.is_empty();
        let busy = self.is_busy();
        let shown = self.view.tabs.shown().map(|p| p.path.clone());
        let branch = self.branch.clone();
        let (mut close, mut commit, mut write, mut stop, mut look) = (false, false, false, false, None);
        let Some(c) = &mut self.commit else { return };
        let chosen = c.files.iter().flatten().filter(|f| f.1).count();
        let ready = chosen > 0 && !busy && !c.running && c.writing.is_none();
        panel(t.raised, t.line, Margin::symmetric(14, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.horizontal(|ui| {
                let (to, color) = match &branch {
                    Some(b) if b.name.is_empty() => (" to no branch".to_owned(), t.warning),
                    Some(b) => (format!(" to {}", b.name), t.ink),
                    None => (String::new(), t.ink),
                };
                let title = match &c.files {
                    None => format!("commit{to}"),
                    Some(f) if f.is_empty() => "everything is committed".into(),
                    Some(f) if f.len() == 1 => format!("commit{to}: 1 file"),
                    Some(f) => format!("commit{to}: {chosen} of {} files", f.len()),
                };
                let galley = elided(ui, &title, regular(t.small), color, ui.available_width() - 90.0);
                let (r, response) = ui.allocate_exact_size(galley.size(), Sense::hover());
                response.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, &title));
                ui.painter().galley(r.min, galley, color);
                if let Some(b) = &branch {
                    response.on_hover_text(b.about());
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    close = icon_button(Icon::Close, "close the commit").show(ui).clicked();
                    let Some(files) = c.files.as_mut().filter(|f| f.len() > 1) else { return };
                    let all = chosen == files.len();
                    if button(if all { "none" } else { "all" }).kind(Kind::Quiet).show(ui).clicked() {
                        files.iter_mut().for_each(|f| f.1 = !all);
                    }
                });
            });
            let Some(files) = c.files.as_mut().filter(|f| !f.is_empty()) else { return };
            let height = 22.0;
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.spacing_mut().scroll.fade.strength = 0.0;
                ScrollArea::vertical().id_salt("commit").max_height(height * 6.0).show_rows(ui, height, files.len(), |ui, range| {
                    for (f, on) in &mut files[range] {
                        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                        let tick = ui.interact(r.with_max_x(r.left() + 26.0), ui.scope_id().with(("tick", &f.path)), Sense::click());
                        tick.widget_info(|| WidgetInfo::selected(egui::Role::CheckBox, true, *on, format!("commit {}", f.path)));
                        let name = ui.interact(r.with_min_x(r.left() + 26.0), ui.scope_id().with(("name", &f.path)), Sense::click());
                        name.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, format!("see {}", f.path)));
                        let hot = ui.rect_contains_pointer(r);
                        if hot || shown.as_ref() == Some(&f.path) {
                            ui.painter().rect_filled(r, t.radius * 0.6, t.surface);
                        }
                        let square = Rect::from_center_size(pos2(r.left() + 12.0, r.center().y), vec2(13.0, 13.0));
                        ui.painter().rect(square, 2.0, if *on { t.accent } else { t.bg }, Stroke::new(1.0, if *on { t.accent } else { t.muted }), StrokeKind::Inside);
                        if *on {
                            Icon::Check.paint(ui.painter(), square.shrink(1.0), t.accent_ink);
                        }
                        let (note, color) = match &*f {
                            f if !*on && f.is_secret() => ("may hold a secret", t.warning),
                            f if f.gone => ("deleted", t.error),
                            f if f.new => ("new", t.added),
                            _ => ("changed", t.muted),
                        };
                        let end = note.chars().count() as f32 * t.small * 0.62 + 10.0;
                        for (text, color, x, room) in [(f.path.as_str(), if *on { t.ink } else { t.muted }, 28.0, r.width() - 40.0 - end), (note, color, r.width() - end, end)] {
                            let galley = elided(ui, text, regular(t.small), color, room);
                            ui.painter().galley(pos2(r.left() + x, r.center().y - galley.size().y / 2.0).round(), galley, color);
                        }
                        // There is nothing to see of a deleted file.
                        let toggles = tick.on_hover_cursor(CursorIcon::PointingHand).clicked();
                        let (clicked, twice) = (name.clicked(), name.double_clicked());
                        name.on_hover_cursor(CursorIcon::PointingHand);
                        *on ^= toggles || clicked && f.gone;
                        if clicked && !f.gone {
                            look = Some((f.path.clone(), twice));
                        }
                    }
                });
            });
            let key = Id::unique("commit message");
            let focused = ui.memory(|m| m.has_focus(key));
            commit = focused && ready && ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Enter));
            panel(t.surface, if focused { t.muted } else { t.line }, Margin::symmetric(9, 6)).show(ui, |ui| {
                ScrollArea::vertical().id_salt("commit text").max_height(110.0).show(ui, |ui| {
                    let hint = if c.writing.is_some() { "the model reads the changes…" } else { "what does this change do?" };
                    let edit = egui::TextEdit::multiline(&mut c.message).id(key).hint_text(RichText::new(hint).color(t.muted)).desired_rows(2);
                    let r = ui.add_enabled_ui(c.writing.is_none() && !c.running, |ui| ui.add(edit.desired_width(f32::INFINITY).frame(Frame::NONE).margin(Margin::ZERO))).inner;
                    if std::mem::take(&mut c.begin) {
                        r.request_focus();
                    }
                });
            });
            if let Some(p) = &c.problem {
                ScrollArea::vertical().id_salt("commit problem").max_height(90.0).show(ui, |ui| text(ui, p, t.small, t.error));
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let b = button(if c.running { "committing…" } else { "commit" }).kind(Kind::Small).enabled(ready && !c.message.trim().is_empty());
                commit |= b.show(ui).on_hover_text("ctrl+enter. it stays on this computer: nothing is pushed").clicked() && ready;
                if c.writing.is_some() {
                    stop = button("stop writing").kind(Kind::Small).show(ui).clicked();
                } else {
                    let b = button("let the model write it").kind(Kind::Small).enabled(free && ready).show(ui);
                    write = b.on_hover_text("from the changes in the chosen files").clicked();
                }
                let note = match () {
                    _ if busy => "possible when the work is done",
                    _ if c.writing.is_none() && !free => "the model is busy or off",
                    _ => "",
                };
                ui.add_space(4.0);
                ui.add(Label::new(RichText::new(note).size(t.small).color(t.muted)).selectable(false).truncate());
            });
        });
        ui.add_space(4.0);
        if stop {
            c.writing = None;
        }
        if commit && !c.message.trim().is_empty() {
            self.save_commit();
        } else if write {
            self.describe();
        } else if close {
            self.close_commit(true);
            self.view.focus_input = true;
        } else if let Some((path, twice)) = look {
            self.show_file(path.clone(), None);
            if twice {
                self.view.tabs.keep(&path);
            }
            if let Some(tab) = self.view.tabs.shown_mut() {
                tab.compared = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::clean;

    #[test]
    fn a_message_loses_what_is_around_it() {
        assert_eq!(clean("\"Fix the den\"\n"), "Fix the den");
        assert_eq!(clean("```text\nFix it\n\nIt was wet.\n```"), "Fix it\n\nIt was wet.");
        assert_eq!(clean("Use `den` here"), "Use `den` here");
    }
}
