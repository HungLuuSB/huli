//! One box that finds chats, sessions, files and commands by their name.

use super::commands::Command;
use super::view::line;
use super::{App, Mode};
use crate::theme::t;
use crate::ui::{input, panel};
use eframe::egui::{self, Id, Key, Label, Margin, Modifiers, RichText, ScrollArea, Ui, pos2};
use std::path::PathBuf;

#[derive(Default)]
pub struct Jump {
    words: String,
    /// The marked line.
    at: usize,
    /// The box has been drawn before, and has the cursor.
    shown: bool,
}

enum Target {
    Chat(String),
    Folder(PathBuf),
    File(String),
    Command(Command),
}

struct Place {
    name: String,
    about: String,
    kind: &'static str,
    target: Target,
}

/// More are not listed.
const MOST: usize = 50;
/// Chats that are listed before anything is typed.
const RECENT: usize = 9;

/// How well a place fits the words, where less is better. All of them have to be in it.
fn rank(words: &str, name: &str, about: &str) -> Option<u8> {
    let (name, about) = (name.to_lowercase(), about.to_lowercase());
    if !words.split_whitespace().all(|w| name.contains(w) || about.contains(w)) {
        return None;
    }
    let starts = |i: usize| !name[..i].ends_with(char::is_alphanumeric);
    Some(match () {
        _ if name.trim_start_matches('/').starts_with(words) => 0,
        // The name of a file counts more than its folder.
        _ if name.rsplit('/').next().is_some_and(|n| n.starts_with(words)) => 0,
        _ if name.match_indices(words).any(|(i, _)| starts(i)) => 1,
        _ if name.contains(words) => 2,
        _ if words.split_whitespace().all(|w| name.contains(w)) => 3,
        _ => 4,
    })
}

impl App {
    fn places(&self, words: &str) -> Vec<Place> {
        let words = words.trim().to_lowercase();
        let chats = self.chats.iter().filter(|c| Some(&c.id) != self.current.as_ref()).map(|c| Place {
            name: c.title.clone(),
            about: c.folder.as_deref().map(super::view::short).unwrap_or_default(),
            kind: if c.folder.is_some() { "session" } else { "chat" },
            target: Target::Chat(c.id.clone()),
        });
        if words.is_empty() {
            return chats.take(RECENT).collect();
        }
        let projects = self.projects().into_iter().map(|p| Place {
            name: p.file_name().map_or_else(|| super::view::short(&p), |n| n.to_string_lossy().into_owned()),
            about: "start a session in this project".into(),
            kind: "project",
            target: Target::Folder(p),
        });
        let files = self.listed.iter().filter(|(f, _)| self.project() == Some(f)).flat_map(|(_, files)| files);
        // A project can have very many of them.
        let files = files.filter(|f| rank(&words, f, "").is_some());
        let files = files.map(|f| Place { name: f.clone(), about: String::new(), kind: "file", target: Target::File(f.clone()) });
        // A command that goes on in the message box would replace what is written there.
        let blank = self.drafts.get(&self.current).is_none_or(|d| d.trim().is_empty());
        let commands = self.all_commands().into_iter().filter(|c| c.ready && !["/clear", "/go"].contains(&c.name.as_str()) && (blank || !self.goes_on(c)));
        let commands = commands.map(|c| Place { name: c.name.clone(), about: c.about.clone(), kind: "command", target: Target::Command(c) });
        let all = chats.chain(projects).chain(files).chain(commands);
        let mut all: Vec<(u8, Place)> = all.filter_map(|p| Some((rank(&words, &p.name, &p.about)?, p))).collect();
        all.sort_by_key(|(rank, p)| (*rank, if matches!(p.target, Target::File(_)) { p.name.len() } else { 0 }));
        all.truncate(MOST);
        all.into_iter().map(|(_, p)| p).collect()
    }

    fn go(&mut self, ctx: &egui::Context, target: Target) {
        self.view.focus_input = true;
        match target {
            Target::Chat(id) => {
                let Some(chat) = self.chats.iter().find(|c| c.id == id) else { return };
                self.set_mode(if chat.folder.is_some() { Mode::Code } else { Mode::Chat });
                self.open(Some(id));
            }
            Target::Folder(folder) => self.open_folder(folder),
            Target::File(path) => self.show_file(path),
            Target::Command(c) => {
                // Running a command takes its name out of the message box. Here it was never in it.
                let chat = self.current.clone();
                let draft = self.drafts.get(&chat).cloned().filter(|d| !d.trim().is_empty());
                self.run(ctx, &c);
                if let Some(d) = draft {
                    self.drafts.entry(chat).or_insert(d);
                }
            }
        }
    }

    pub fn jump_box(&mut self, ui: &mut Ui) {
        let t = t();
        let Some(mut j) = self.view.jumping.take() else { return };
        let places = self.places(&j.words);
        let (up, down, enter) = ui.input_mut(|i| {
            // Tab would take the cursor out of the box.
            i.consume_key(Modifiers::NONE, Key::Tab);
            (i.consume_key(Modifiers::NONE, Key::ArrowUp), i.consume_key(Modifiers::NONE, Key::ArrowDown), i.consume_key(Modifiers::NONE, Key::Enter))
        });
        let count = places.len().max(1);
        j.at = match (up, down) {
            (true, _) => (j.at.min(count - 1) + count - 1) % count,
            (_, true) => (j.at + 1) % count,
            _ => j.at.min(count - 1),
        };
        let mut picked = enter.then_some(j.at);
        let screen = ui.ctx().content_rect();
        let width = 620f32.min(screen.width() - 40.0);
        let at = pos2(screen.center().x - width / 2.0, screen.top() + screen.height() * 0.14);
        let area = egui::Area::new(Id::unique("jump")).order(egui::Order::Foreground).fixed_pos(at).show(ui.ctx(), |ui| {
            panel(t.raised, t.muted, Margin::same(6)).show(ui, |ui| {
                ui.set_width(width - 14.0);
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.spacing_mut().scroll.fade.strength = 0.0;
                let r = input(ui, &mut j.words, "go to a chat, a file or a command", width - 14.0);
                if !std::mem::replace(&mut j.shown, true) {
                    r.request_focus();
                }
                if r.changed() {
                    j.at = 0;
                }
                let width = ui.available_width();
                ScrollArea::vertical().id_salt("places").max_height(27.0 * 10.0).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (i, p) in places.iter().enumerate() {
                        let names = width * if p.about.is_empty() { 0.8 } else { 0.5 };
                        let r = line(ui, [&p.name, &p.about, p.kind], names, width, i == j.at, true);
                        if i == j.at && (up || down) {
                            r.scroll_to_me(None);
                        }
                        if r.clicked() {
                            picked = Some(i);
                        }
                    }
                });
                let note = match () {
                    _ if !places.is_empty() => "up and down to move, enter to open, esc to close",
                    _ if j.words.trim().is_empty() => "type a part of a name",
                    _ => "nothing found",
                };
                ui.horizontal(|ui| {
                    ui.add_space(10.0);
                    ui.add(Label::new(RichText::new(note).size(t.label).color(t.muted)).selectable(false));
                });
            });
        });
        let away = ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !area.response.rect.contains(p)));
        match picked.and_then(|i| places.into_iter().nth(i)) {
            Some(p) => self.go(&ui.ctx().clone(), p.target),
            None if away => {}
            None => self.view.jumping = Some(j),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::rank;

    #[test]
    fn closer_names_come_first() {
        let r = |name| rank("den", name, "a wet place");
        assert_eq!([r("Den walls"), r("src/den.rs"), r("/den")], [Some(0); 3]);
        assert_eq!([r("the den"), r("golden"), r("fox")], [Some(1), Some(2), None]);
        assert_eq!([rank("wall den", "den wall", ""), rank("den wet", "den", "a wet place")], [Some(3), Some(4)]);
        assert_eq!(rank("đường", "ĐƯỜNG về", ""), Some(0));
    }
}
