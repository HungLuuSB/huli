//! The open files as tabs next to the conversation, and the files that a turn has changed.

use super::App;
use super::view::Shown;
use crate::store::Changed;
use crate::theme::{bold, regular, t};
use crate::ui::{Icon, elided, icon_button, panel, slanted};
use eframe::egui::{Align, Align2, CursorIcon, Layout, Margin, Rect, Sense, Stroke, Ui, UiBuilder, WidgetInfo, pos2, vec2};
use eframe::egui;
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Instant;

/// More files are not open at once. The one that was not looked at for the longest time goes.
const MOST: usize = 8;
/// Changed files below a reply that are shown at first.
const FEW: usize = 5;

pub struct Tab {
    pub path: String,
    /// The folder with the copies of a turn, when the file is compared with how it was before it.
    pub since: Option<PathBuf>,
    /// Nothing before it was read.
    pub page: Option<Result<Shown, String>>,
    /// Whether only what has changed is shown.
    pub compared: bool,
    /// The user wants to close it, and its changes are not saved.
    pub closing: bool,
    /// The user changes it, so nothing else closes it.
    pub held: bool,
    /// The next file that is opened takes its place.
    passing: bool,
    used: Instant,
}

/// The open files of one project.
#[derive(Default)]
pub struct Tabs {
    folder: Option<PathBuf>,
    pub all: Vec<Tab>,
    /// The file that is shown instead of the conversation.
    pub at: Option<usize>,
}

impl Tabs {
    pub fn shown(&self) -> Option<&Tab> {
        self.all.get(self.at?)
    }

    pub fn shown_mut(&mut self) -> Option<&mut Tab> {
        self.all.get_mut(self.at?)
    }

    fn close(&mut self, i: usize) {
        self.all.remove(i);
        self.at = self.at.filter(|at| *at != i).map(|at| at - usize::from(at > i));
    }

    /// Opens a file in the place of the last one that was not kept, or shows the tab that has it already.
    fn open(&mut self, path: String, since: Option<PathBuf>) {
        let i = self.all.iter().position(|o| o.path == path).unwrap_or_else(|| {
            let tab = Tab { path, since: None, page: None, compared: false, closing: false, held: false, passing: true, used: Instant::now() };
            if let Some(i) = self.all.iter().position(|o| o.passing) {
                self.all[i] = tab;
                return i;
            }
            if self.all.len() >= MOST {
                let oldest = (0..self.all.len()).filter(|i| !self.all[*i].held).min_by_key(|i| self.all[*i].used);
                if let Some(i) = oldest {
                    self.close(i);
                }
            }
            self.all.push(tab);
            self.all.len() - 1
        });
        let tab = &mut self.all[i];
        tab.compared = since.is_some();
        if tab.since != since {
            (tab.since, tab.page) = (since, None);
        }
        self.at = Some(i);
    }

    /// Adds a tab that stays, without showing it.
    pub fn add(&mut self, path: String) {
        if self.all.iter().all(|o| o.path != path) {
            self.all.push(Tab { path, since: None, page: None, compared: false, closing: false, held: true, passing: false, used: Instant::now() });
        }
    }

    /// The path of this file, when it waits for being saved to close.
    pub fn close_asked(&self, project: &std::path::Path, file: &std::path::Path) -> Option<String> {
        self.all.iter().find(|o| o.closing && project.join(&o.path) == file).map(|o| o.path.clone())
    }

    /// Nothing is closed any more.
    pub fn stay(&mut self) {
        self.all.iter_mut().for_each(|o| o.closing = false);
    }

    /// No other file takes the place of this one.
    pub fn keep(&mut self, path: &str) {
        if let Some(tab) = self.all.iter_mut().find(|o| o.path == path) {
            tab.passing = false;
        }
    }

    /// The name of a file, with its folder when another one has the same name.
    fn name(&self, i: usize) -> &str {
        let path = &self.all[i].path;
        let name = |p: &str| p.rsplit('/').next().unwrap_or_default().to_owned();
        let same = self.all.iter().enumerate().any(|(o, other)| o != i && name(&other.path) == name(path));
        let start = path.rmatch_indices('/').nth(usize::from(same)).map_or(0, |(i, _)| i + 1);
        &path[start..]
    }
}

impl App {
    /// Shows a file of the project instead of the conversation. With the copies of a turn, it shows
    /// what has changed since then.
    pub fn show_file(&mut self, path: String, since: Option<PathBuf>) {
        self.check_tabs();
        if self.tasks_open() {
            self.leave_tasks();
        }
        let held: Vec<bool> = self.view.tabs.all.iter().map(|o| self.edit_of(&o.path).is_some()).collect();
        self.view.tabs.all.iter_mut().zip(held).for_each(|(o, held)| o.held = held);
        self.view.tabs.open(path, since);
        self.show_tab(self.view.tabs.at);
    }

    /// Nothing is the conversation.
    fn show_tab(&mut self, at: Option<usize>) {
        self.view.tabs.at = at;
        self.view.full = false;
        self.view.find = None;
        self.view.noting = None;
        self.leave_settings();
        self.view.focus_input = true;
        self.view.tabs.stay();
        if let Some(path) = self.view.tabs.shown().map(|o| o.path.clone()) {
            self.focus_edit(&path);
        }
        if let Some(tab) = self.view.tabs.shown_mut() {
            tab.used = Instant::now();
            self.read_page();
        }
    }

    /// Goes back to the conversation.
    pub fn close_file(&mut self) -> bool {
        let Some(at) = self.view.tabs.at else { return false };
        // A second Escape leaves it open.
        if std::mem::take(&mut self.view.tabs.all[at].closing) {
            return true;
        }
        self.close_tab(at);
        true
    }

    /// Closes a file. When its changes are not saved, it asks first.
    fn close_tab(&mut self, i: usize) {
        let path = self.view.tabs.all[i].path.clone();
        if self.is_unsaved(&path) {
            self.show_tab(Some(i));
            self.view.tabs.all[i].closing = true;
            self.view.focus_input = true;
            return;
        }
        self.forget_edit(&path);
        let here = self.view.tabs.at == Some(i);
        self.view.tabs.close(i);
        if here {
            self.show_tab(None);
        } else {
            self.view.focus_input = true;
        }
    }

    pub fn close_path(&mut self, path: &str) {
        if let Some(i) = self.view.tabs.all.iter().position(|o| o.path == path) {
            self.close_tab(i);
        }
    }

    /// The conversation, then every file, then the conversation again.
    pub fn next_tab(&mut self) {
        let next = self.view.tabs.at.map_or(0, |at| at + 1);
        self.show_tab(Some(next).filter(|n| *n < self.view.tabs.all.len()));
    }

    /// Another project has other files. They stay while chats are shown.
    pub fn check_tabs(&mut self) {
        if self.project().is_some_and(|p| self.view.tabs.folder.as_ref() != Some(p)) {
            self.view.tabs = Tabs { folder: self.project().cloned(), ..Default::default() };
            self.open_edits();
        }
    }

    pub fn has_tabs(&self) -> bool {
        self.project().is_some() && !self.view.tabs.all.is_empty()
    }

    pub fn file_tabs(&mut self, ui: &mut Ui) {
        let t = t();
        let tabs = &self.view.tabs;
        let edge = ui.max_rect();
        ui.painter().hline(edge.x_range(), edge.bottom() - 0.5, Stroke::new(1.0, t.line));
        let (mut show, mut close, mut keep) = (None, None, None);
        let unsaved: Vec<bool> = tabs.all.iter().map(|o| self.is_unsaved(&o.path)).collect();
        let most = ((edge.width() - 40.0) / (tabs.all.len() + 1) as f32).min(200.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(20.0);
            for i in std::iter::once(None).chain((0..tabs.all.len()).map(Some)) {
                let on = tabs.at == i;
                let name = i.map_or("conversation", |i| tabs.name(i));
                // Room for the cross.
                let end = if i.is_some() { 28.0 } else { 12.0 };
                let passing = i.is_some_and(|i| tabs.all[i].passing);
                let galley = (if passing { slanted } else { elided })(ui, name, regular(t.small), egui::Color32::PLACEHOLDER, most - 12.0 - end);
                let (r, _) = ui.allocate_exact_size(vec2(galley.size().x + 12.0 + end, edge.height()), Sense::hover());
                let response = ui.interact(r, ui.scope_id().with(("tab", i.map(|i| &tabs.all[i].path))), Sense::click());
                response.widget_info(|| WidgetInfo::selected(egui::Role::Tab, true, on, name));
                let hot = ui.rect_contains_pointer(r);
                let color = if on || hot { t.ink } else { t.muted };
                if on {
                    ui.painter().rect_filled(r, 0.0, t.surface);
                    ui.painter().hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, t.accent));
                }
                ui.painter().galley(pos2(r.left() + 12.0, r.center().y - galley.size().y / 2.0).round(), galley, color);
                let new = i.is_some_and(|i| unsaved[i]);
                if new && !hot {
                    let at = Rect::from_center_size(pos2(r.right() - 14.0, r.center().y), vec2(7.0, 7.0));
                    let mark = ui.interact(at, ui.scope_id().with(("unsaved", i)), Sense::hover());
                    mark.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, format!("not saved: {name}")));
                    ui.painter().circle_filled(at.center(), 3.5, t.accent);
                }
                if let Some(i) = i.filter(|_| on && !new || hot) {
                    let at = Rect::from_center_size(pos2(r.right() - 14.0, r.center().y), vec2(23.0, 23.0));
                    let mut side = ui.new_child(UiBuilder::new().id_salt(("close", &tabs.all[i].path)).max_rect(at));
                    let label = if on { "close file".to_owned() } else { format!("close {name}") };
                    if icon_button(Icon::Close, &label).show(&mut side).clicked() {
                        close = Some(i);
                    }
                }
                if response.middle_clicked() {
                    close = i;
                }
                let response = response.on_hover_cursor(CursorIcon::PointingHand);
                let response = match i {
                    Some(i) if passing => response.on_hover_text(format!("{}\nthe next file replaces it. double click to keep it", tabs.all[i].path)),
                    Some(i) => response.on_hover_text(&tabs.all[i].path),
                    None => response,
                };
                if response.clicked() {
                    show = Some(i);
                }
                if response.double_clicked() {
                    keep = i.map(|i| tabs.all[i].path.clone());
                }
            }
        });
        if let Some(path) = keep {
            self.view.tabs.keep(&path);
        }
        if let Some(i) = close {
            self.close_tab(i);
        } else if let Some(i) = show {
            self.show_tab(i);
        }
    }
}

/// The files a turn has changed, one in each line. Returns the one that was clicked.
pub fn changed_files(ui: &mut Ui, c: &Changed, open: &mut HashSet<String>) -> Option<String> {
    let t = t();
    let mut clicked = None;
    let key = format!("changed {}", c.turn);
    let all = open.contains(&key) || c.files.len() <= FEW + 1;
    let line = |ui: &mut Ui, label: &str| {
        let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, label));
        if response.hovered() {
            ui.painter().rect_filled(r, t.radius * 0.6, t.surface);
        }
        (r, response.on_hover_cursor(CursorIcon::PointingHand))
    };
    panel(t.bg, t.line, Margin::same(2)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        for (i, path) in c.files.iter().enumerate().take(if all { usize::MAX } else { FEW }) {
            let counted = c.lines.get(i).copied().flatten();
            let counts = counted.map_or(String::new(), |(more, less)| format!(" +{more} -{less}"));
            let undone = if c.undone { ", undone" } else { "" };
            let (r, response) = line(ui, &format!("changed {path}{counts}{undone}"));
            let p = ui.painter();
            let mut x = r.right() - 10.0;
            let ends = match (c.undone, counted) {
                (true, _) => vec![("undone".to_owned(), t.muted)],
                (_, Some((more, less))) => vec![(format!("−{less}"), t.error), (format!("+{more}"), t.added)],
                _ => vec![],
            };
            for (what, color) in ends {
                x = p.text(pos2(x, r.center().y), Align2::RIGHT_CENTER, what, regular(t.small), color).left() - 8.0;
            }
            Icon::File.paint(p, Rect::from_center_size(pos2(r.left() + 15.0, r.center().y), vec2(13.0, 13.0)), t.muted);
            let (folder, name) = path.rsplit_once('/').map_or(("", path.as_str()), |(f, n)| (f, n));
            let mut start = r.left() + 30.0;
            let ink = if c.undone { t.muted } else { t.ink };
            for (what, font, color) in [(name.to_owned(), bold(t.small), ink), (format!("{folder}/"), regular(t.small), t.muted)] {
                if what != "/" {
                    let galley = elided(ui, &what, font, color, (x - start - 6.0).max(0.0));
                    let next = start + galley.size().x + 10.0;
                    ui.painter().galley(pos2(start, r.center().y - galley.size().y / 2.0).round(), galley, color);
                    start = next;
                }
            }
            if response.clicked() {
                clicked = Some(path.clone());
            }
        }
        if !all {
            let what = format!("{} more files", c.files.len() - FEW);
            let (r, response) = line(ui, &what);
            let place = r.with_min_x(r.left() + 30.0);
            let mut more = ui.new_child(UiBuilder::new().max_rect(place).layout(Layout::left_to_right(Align::Center)));
            more.add(egui::Label::new(egui::RichText::new(what).size(t.small).color(t.muted)).selectable(false));
            if response.clicked() {
                open.insert(key);
            }
        }
    });
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_are_few_and_have_short_names() {
        let mut t = Tabs::default();
        for name in ["a/mod.rs", "b/c/mod.rs", "x.rs"] {
            t.open(name.into(), None);
            t.keep(name);
        }
        assert_eq!([t.name(0), t.name(1), t.name(2)], ["a/mod.rs", "c/mod.rs", "x.rs"]);
        t.close(1);
        assert_eq!((t.at, t.name(0)), (Some(1), "mod.rs"));
        t.open("a/mod.rs".into(), Some("3".into()));
        assert!(t.at == Some(0) && t.all.len() == 2 && t.all[0].compared);
        t.all[0].used = Instant::now();
        for i in 0..MOST {
            t.open(format!("{i}"), None);
            t.keep(&format!("{i}"));
        }
        assert!(t.all.len() == MOST && t.shown().unwrap().path == "7" && t.all[0].path == "0");
        t.close(t.at.unwrap());
        assert!(t.shown().is_none());
        // Files that are not kept share one place.
        for name in ["one", "two", "0", "three"] {
            t.open(name.into(), None);
        }
        assert!(t.all.len() == MOST && t.shown().unwrap().path == "three" && t.all[0].path == "0");
    }
}
