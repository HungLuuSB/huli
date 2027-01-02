//! Extensions in the window: their icons, panels and commands, and the page that turns them on.

use super::rail::{Side, dot, head, note, rail_button};
use super::view::{divider, heading};
use super::write::Boxes;
use super::{App, Event};
use crate::agent::Question;
use crate::extensions::{Drawing, Entry, Extension, Graph, Item, Offer, Own, Pick, Place, Running, Sound, Style, Timed};
use crate::store::{Access, Chat};
use crate::tasks::Planned;
use crate::theme::{bold, regular, t};
use crate::ui::{Icon, Kind, button, draw, elided, icon_button, input, panel, text};
use eframe::egui::{
    self, Align, CursorIcon, Frame, Id, Label, Layout, Margin, Painter, Panel, Rect, RichText, ScrollArea, Sense, Ui, UiBuilder, WidgetInfo, pos2, vec2,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

pub fn paint(icon: &Drawing, painter: &Painter, rect: Rect, color: egui::Color32) {
    if icon.is_empty() {
        return Icon::Piece.paint(painter, rect, color);
    }
    draw(icon.iter().map(Vec::as_slice), painter, rect, color);
}

/// How long an extension may take for what the model wants.
const PATIENCE: Duration = Duration::from_secs(60);
/// What a button for choosing tells Huli. The extension gets a `submit` with what was chosen.
const PICK: &str = "pick";
/// The keys that a screen gets. Letters come as a text.
const KEYS: [egui::Key; 12] = {
    use egui::Key::*;
    [Enter, Backspace, Delete, Tab, ArrowLeft, ArrowRight, ArrowUp, ArrowDown, Home, End, PageUp, PageDown]
};

/// One use of a tool that an extension works on.
pub struct Call {
    key: String,
    /// The reply that waits for it, and its question.
    active: u64,
    question: String,
    extension: String,
    until: Instant,
}

impl App {
    /// Starts what the user has turned on, and ends the rest.
    pub fn run_extensions(&mut self) {
        let on: Vec<Extension> = self.turned_on().cloned().collect();
        let gone: Vec<String> = self.running.iter().filter(|(_, r)| !on.contains(&r.extension)).map(|(id, _)| id.clone()).collect();
        for id in gone {
            self.end_extension(&id);
        }
        for e in on.into_iter().filter(|e| !self.running.contains_key(&e.id)).collect::<Vec<_>>() {
            let data = self.paths.data.join("extensions").join(&e.id);
            self.running.insert(e.id.clone(), Running::start(&e, data, self.events.ctx.clone()));
        }
    }

    fn end_extension(&mut self, id: &str) {
        self.tell_boxes(true);
        if let Some(r) = self.running.remove(id) {
            r.end();
        }
        // The next one has to hear that its panel is open.
        self.view.panel_told.retain(|open| open != id);
        self.view.pictures.screens.retain(|(of, _), _| of != id);
    }

    pub fn turned_on(&self) -> impl Iterator<Item = &Extension> {
        self.extensions.all.iter().filter(|e| self.config.extensions.contains(&e.id))
    }

    /// The tools of the extensions that the model may use.
    pub fn offered(&self) -> Vec<Offer> {
        let mut all: Vec<Offer> = Vec::new();
        for e in self.turned_on().filter(|e| self.running.get(&e.id).is_some_and(|r| r.shown.lock().unwrap().ended.is_none())) {
            let new = e.offers().filter(|o| self.config.extension_tools.contains(&o.key()));
            all.extend(new.filter(|o| all.iter().all(|other| other.name != o.name)).collect::<Vec<_>>());
        }
        all
    }

    /// Lets an extension do what the model wants.
    pub fn call_tool(&mut self, q: &Question) {
        let Some(offer) = self.offered().into_iter().find(|o| o.name == q.tool) else {
            return self.brought(&q.id, Err("this tool is switched off".into()));
        };
        let (Some(a), Some(r)) = (&self.active, self.running.get(&offer.of)) else { return };
        let (active, input) = (a.id, if q.input.is_object() { q.input.clone() } else { json!({}) });
        self.next_id += 1;
        let key = self.next_id.to_string();
        r.tell(json!({"event": "tool", "id": offer.tool.name, "call": key, "input": input}));
        self.calls.push(Call { key, active, question: q.id.clone(), extension: offer.of, until: Instant::now() + PATIENCE });
        // So that somebody looks when it does not answer.
        self.events.ctx.request_repaint_after(PATIENCE + Duration::from_millis(100));
    }

    /// Gives the model what the extensions have brought.
    fn hear_tools(&mut self) {
        let now = self.active.as_ref().map(|a| a.id);
        let mut done = Vec::new();
        for r in self.running.values() {
            done.append(&mut r.shown.lock().unwrap().answers);
        }
        let mut all = Vec::new();
        self.calls.retain(|c| {
            if now != Some(c.active) {
                return false;
            }
            let here = self.running.get(&c.extension).is_some_and(|r| r.shown.lock().unwrap().ended.is_none());
            let result = match done.iter().position(|(key, _)| *key == c.key) {
                Some(i) => done.swap_remove(i).1,
                None if !here => Err("the extension does not run any more".into()),
                None if Instant::now() >= c.until => Err("the extension did not answer within a minute".into()),
                None => return true,
            };
            all.push((c.question.clone(), result));
            false
        });
        for (question, result) in all {
            self.brought(&question, result);
        }
    }

    /// Tells the extensions that are made for projects which one is open. In a chat, that is the last one.
    fn tell_project(&mut self) {
        let now = self.current_chat().and_then(Chat::project).or(self.folder.as_ref()).cloned();
        for r in self.running.values_mut().filter(|r| r.extension.project && now.is_some() && r.project != now) {
            r.tell(json!({"event": "project", "folder": now}));
            r.project = now.clone();
        }
    }

    /// Takes what the extensions have said to the user.
    pub fn hear_extensions(&mut self) {
        self.hear_tools();
        self.tell_project();
        let (mut insert, mut said) = (String::new(), None);
        let (mut open, mut tasks, mut changed) = (Vec::new(), Vec::new(), false);
        for (id, r) in &self.running {
            let mut s = r.shown.lock().unwrap();
            insert += &std::mem::take(&mut s.insert);
            said = s.say.take().or(said);
            let (new, other) = (std::mem::take(&mut s.tasks), std::mem::take(&mut s.changed));
            if let Some(project) = r.project.as_ref().filter(|_| r.extension.project) {
                tasks.extend(new.into_iter().map(|text| Planned { text, project: project.clone() }));
                changed |= other;
            }
            if let Some(wanted) = s.open.take().filter(|_| r.extension.page) {
                open.push((id.clone(), r.extension.beside, wanted));
            }
        }
        if changed {
            self.check_git();
        }
        if !tasks.is_empty() {
            self.take_tasks(tasks);
        }
        for (id, beside, wanted) in open {
            let place = if beside { &mut self.view.beside_of } else { &mut self.view.page_of };
            if wanted {
                *place = Some(id);
                self.leave_settings();
            } else if place.as_ref() == Some(&id) {
                *place = None;
                self.view.focus_input = true;
            }
        }
        if let Some(what) = said {
            self.said = Some((what.into(), Instant::now()));
        }
        if !insert.is_empty() {
            self.drafts.entry(self.current.clone()).or_default().push_str(&insert);
            self.view.typed = true;
            self.view.cursor_to_end = true;
        }
    }

    /// Tells the extensions whose panel has opened or closed in this frame.
    pub fn tell_panels(&mut self) {
        self.tell_boxes(false);
        let now = std::mem::take(&mut self.view.panel_shown);
        if now == self.view.panel_told {
            return;
        }
        let tell = |all: &[String], without: &[String], event: &str| {
            for r in all.iter().filter(|id| !without.contains(id)).filter_map(|id| self.running.get(id)) {
                r.tell(json!({"event": event}));
            }
        };
        tell(&self.view.panel_told, &now, "close");
        tell(&now, &self.view.panel_told, "open");
        self.view.pictures.next(0);
        self.view.panel_told = now;
    }

    /// The commands of the extensions, without those whose name is taken.
    pub fn extension_commands(&self) -> Vec<(&Extension, &Own)> {
        let mut all: Vec<(&Extension, &Own)> = Vec::new();
        for (e, c) in self.turned_on().flat_map(|e| e.commands.iter().map(move |c| (e, c))) {
            let taken = super::commands::is_own(&c.name) || self.skills.all.iter().any(|s| s.name == c.name);
            if !taken && all.iter().all(|(_, other)| other.name != c.name) {
                all.push((e, c));
            }
        }
        all
    }

    /// Runs the command of an extension that is written in the message box.
    pub fn call_extension(&mut self) -> bool {
        let draft = self.drafts.get(&self.current).map_or("", |d| d.trim());
        let Some(rest) = draft.strip_prefix('/') else { return false };
        let (name, words) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let Some(id) = self.extension_commands().iter().find(|(_, c)| c.name == name).map(|(e, _)| e.id.clone()) else { return false };
        let (name, words) = (name.to_owned(), words.trim().to_owned());
        self.drafts.remove(&self.current);
        self.view.focus_input = true;
        self.command_extension(&id, &name, &words);
        true
    }

    pub fn command_extension(&mut self, id: &str, name: &str, words: &str) {
        let Some(r) = self.running.get(id) else { return };
        match &r.shown.lock().unwrap().ended {
            Some(why) => self.problem = Some(format!("{} does not run: {why}", r.extension.name)),
            None => r.tell(json!({"event": "command", "id": name, "value": words})),
        }
    }

    /// The icons of the extensions, below the others.
    pub fn extension_icons(&mut self, ui: &mut Ui, first: Rect, end: f32) {
        let all: Vec<Extension> = self.turned_on().cloned().collect();
        for (i, e) in all.iter().enumerate() {
            let r = first.translate(vec2(0.0, i as f32 * 40.0));
            if r.bottom() > end {
                break;
            }
            let side = Side::Extension(e.id.clone());
            let on = if e.page { self.is_page_open(&e.id) } else { self.shows(&side) };
            let clicked = rail_button(ui, r, &|p, r, c| paint(&e.icon, p, r, c), &e.name, on).clicked();
            if self.is_marked(&e.id) {
                dot(ui, r);
            }
            if clicked && e.page {
                self.toggle_page(&e.id);
            } else if clicked {
                self.toggle_side(side, on);
            }
        }
    }

    fn is_marked(&self, id: &str) -> bool {
        self.running.get(id).is_some_and(|r| r.shown.lock().unwrap().mark)
    }

    /// The same as menus, for the layout without the icons.
    pub fn extension_menus(&mut self, ui: &mut Ui) {
        let t = t();
        let all: Vec<Extension> = self.turned_on().cloned().collect();
        for e in all {
            let (r, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
            let response = rail_button(ui, r, &|p, r, c| paint(&e.icon, p, r.shrink(2.0), c), &e.name, self.is_page_open(&e.id));
            if self.is_marked(&e.id) {
                dot(ui, r);
            }
            if e.page {
                if response.clicked() {
                    self.toggle_page(&e.id);
                }
                continue;
            }
            egui::Popup::menu(&response)
                .gap(6.0)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .frame(panel(t.surface, t.line, Margin::symmetric(0, 6)))
                .show(|ui| {
                    ui.set_width(t.sidebar + 40.0);
                    ui.set_height(400.0);
                    self.extension_panel(ui, &e.id);
                });
        }
    }

    pub fn extension_side(&mut self, ui: &mut Ui, id: &str) {
        let Some(name) = self.turned_on().find(|e| e.id == id).map(|e| e.name.clone()) else {
            // It was turned off.
            self.view.side = Side::Chats;
            return;
        };
        head(ui, &name, None);
        self.extension_panel(ui, id);
    }

    fn extension_panel(&mut self, ui: &mut Ui, id: &str) {
        self.view.panel_shown.push(id.to_owned());
        ui.spacing_mut().item_spacing.y = 0.0;
        if self.extension_trouble(ui, id) {
            return;
        }
        let Some(r) = self.running.get(id) else { return };
        let (items, count) = {
            let s = r.shown.lock().unwrap();
            (s.items.clone(), s.count)
        };
        let mut pen = Pen { key: Id::unique(("extension", id)), count, events: Vec::new(), boxes: &mut self.view.boxes, of: id, pictures: &mut self.view.pictures, row: false, heard: None };
        ScrollArea::vertical().id_salt(("extension", id)).auto_shrink(false).show(ui, |ui| {
            Frame::new().inner_margin(Margin { left: 19, right: 14, top: 0, bottom: 12 }).show(ui, |ui| pen.items(ui, &items));
        });
        let events = pen.events;
        self.pass(id, events);
    }

    /// Tells an extension what the user did with its parts.
    fn pass(&mut self, id: &str, events: Vec<Value>) {
        for e in events {
            if e["event"] == PICK {
                self.pick_for(id, e["id"].as_str().unwrap_or_default().to_owned());
            } else if let Some(r) = self.running.get(id) {
                r.tell(e);
            }
        }
    }

    /// Lets the user choose a folder for an extension, which only gets to know that one.
    fn pick_for(&mut self, id: &str, button: String) {
        let Some(r) = self.running.get(id) else { return };
        let title = format!("choose a folder for {}", r.extension.name);
        if std::mem::replace(&mut self.choosing, true) {
            return;
        }
        let (events, id) = (self.events.clone(), id.to_owned());
        std::thread::spawn(move || {
            events.send(Event::Picked(id, button, rfd::FileDialog::new().set_title(title).pick_folder()));
        });
    }

    /// Says why there is nothing to show, or what is wrong.
    fn extension_trouble(&mut self, ui: &mut Ui, id: &str) -> bool {
        let Some(r) = self.running.get(id) else { return true };
        let (count, ended, problem) = {
            let s = r.shown.lock().unwrap();
            (s.count, s.ended.clone(), s.problem.clone())
        };
        if let Some(why) = ended {
            note(ui, &why, t().error);
            ui.add_space(8.0);
            let again = ui.horizontal(|ui| {
                ui.add_space(19.0);
                button("start again").icon(Icon::Retry).kind(Kind::Small).show(ui).clicked()
            });
            if again.inner {
                self.end_extension(id);
                self.run_extensions();
            }
            return true;
        }
        if let Some(why) = problem {
            note(ui, &why, t().warning);
        }
        if count == 0 {
            note(ui, "starting…", t().muted);
        }
        count == 0
    }

    /// The extension whose page is open.
    pub fn page_open(&self) -> Option<&str> {
        let full = self.open_as(&self.view.page_of, false);
        full.or_else(|| self.open_as(&self.view.beside_of, true).filter(|_| !self.view.wide))
    }

    /// The one whose page is open next to the conversation. A narrow window has no room for both.
    pub fn beside_open(&self) -> Option<&str> {
        self.open_as(&self.view.beside_of, true).filter(|_| self.view.wide && self.page_open().is_none())
    }

    fn open_as<'a>(&self, id: &'a Option<String>, beside: bool) -> Option<&'a str> {
        let id = id.as_deref().filter(|_| self.view.settings.is_none() && self.view.setup.is_none())?;
        self.turned_on().any(|e| e.page && e.beside == beside && e.id == id).then_some(id)
    }

    fn is_page_open(&self, id: &str) -> bool {
        self.page_open() == Some(id) || self.beside_open() == Some(id)
    }

    /// Closes the page that stands in place of the conversation.
    pub fn close_page(&mut self) {
        if self.view.page_of.take().is_none() {
            self.view.beside_of = None;
        }
    }

    /// Tells the code boxes which extensions can show something, and hands over what the user has chosen there.
    pub fn show_openers(&mut self, ctx: &egui::Context) {
        let all = self.turned_on().flat_map(|e| e.opens.iter().map(|l| (l.clone(), e.id.clone(), e.name.clone())));
        let all: crate::markdown::Openers = Arc::new(all.collect());
        let opened = ctx.data_mut(|d| {
            d.insert_temp(Id::NULL, all);
            d.remove_temp::<crate::markdown::Opened>(Id::NULL)
        });
        if let Some(o) = opened {
            self.hand_over(&o.of, json!({"event": "code", "language": o.lang, "text": o.text}));
        }
    }

    /// The extension that can show this file, and its name.
    pub fn opener_of(&self, path: &str) -> Option<(String, String)> {
        let end = std::path::Path::new(path).extension()?.to_str()?.to_lowercase();
        self.turned_on().find(|e| e.opens.contains(&end)).map(|e| (e.id.clone(), e.name.clone()))
    }

    /// Lets an extension show something of the user, who has clicked on that.
    pub fn hand_over(&mut self, id: &str, what: Value) {
        if let Some(r) = self.running.get(id) {
            r.tell(what);
        }
    }

    /// Opens the page, or closes it when it is open.
    fn toggle_page(&mut self, id: &str) {
        let open = self.is_page_open(id);
        let beside = self.turned_on().any(|e| e.id == id && e.beside);
        let place = if beside { &mut self.view.beside_of } else { &mut self.view.page_of };
        *place = (!open).then(|| id.to_owned());
        if beside {
            // It stands next to the conversation, and not next to a page of another one.
            self.view.page_of = None;
        }
        self.leave_settings();
        self.view.focus_input = open;
    }

    /// An extension in place of the conversation: its parts at the left, in the middle, and below.
    pub fn extension_page(&mut self, ui: &mut Ui, id: &str) {
        self.view.panel_shown.push(id.to_owned());
        ui.add_space(0.0);
        if self.running.get(id).is_none_or(|r| r.shown.lock().unwrap().count == 0 || r.shown.lock().unwrap().ended.is_some()) {
            ui.add_space(20.0);
            self.extension_trouble(ui, id);
            return;
        }
        let Some(r) = self.running.get(id) else { return };
        let (items, top, side, bar, view, backdrop, sound, count, problem) = {
            let s = r.shown.lock().unwrap();
            (s.items.clone(), s.top.clone(), s.side.clone(), s.bar.clone(), s.view.clone(), s.backdrop.clone(), s.sound.clone(), s.count, s.problem.clone())
        };
        let t = t();
        let line = egui::Stroke::new(1.0, t.line);
        let mut pen = Pen { key: Id::unique(("extension", id)), count, events: Vec::new(), boxes: &mut self.view.boxes, of: id, pictures: &mut self.view.pictures, row: false, heard: None };
        pen.heard = pen.pictures.listen(ui, &sound);
        if !backdrop.is_empty() {
            pen.pictures.behind(ui, ui.max_rect(), &backdrop, pen.heard.map_or(0.0, |h| h.beat));
        }
        // A slider at the start of the bar is its upper edge.
        let (edge, bar) = match bar.split_first() {
            Some((Item::Slider { id, value, max, start, from, to, .. }, rest)) if from.is_empty() && to.is_empty() => (Some((id, *value, *max, *start)), rest),
            _ => (None, &bar[..]),
        };
        if edge.is_some() || !bar.is_empty() {
            let fill = if backdrop.is_empty() { egui::Color32::TRANSPARENT } else { t.bg.gamma_multiply(0.6) };
            let frame = Frame::new().inner_margin(Margin::symmetric(20, 12)).fill(fill);
            let r = Panel::bottom("extension_bar").resizable(false).show_separator_line(false).frame(frame).show(ui, |ui| pen.items(ui, bar));
            let r = r.response.rect;
            match edge {
                Some((id, value, max, start)) => {
                    let value = start.map_or(value, |start| moved(ui, start, r.width(), max));
                    let place = Rect::from_center_size(r.center_top(), vec2(r.width(), 14.0));
                    let mut ui = ui.new_child(UiBuilder::new().id_salt("edge").max_rect(place).layer_id(egui::LayerId::new(egui::Order::Middle, Id::unique("edge"))));
                    if let Some(value) = slider(&mut ui, pen.key.with(id), id, r.width(), value, max, count) {
                        pen.events.push(json!({"event": "change", "id": id, "value": value}));
                    }
                }
                None => _ = ui.painter().hline(r.x_range(), r.top(), line),
            }
        }
        if !side.is_empty() && ui.available_width() > 560.0 {
            let frame = Frame::new().inner_margin(Margin { left: 19, right: 14, top: 0, bottom: 0 });
            let r = Panel::left("extension_side").exact_size(t.sidebar).resizable(false).show_separator_line(false).frame(frame).show(ui, |ui| {
                ScrollArea::vertical().id_salt("extension_side").auto_shrink(false).show(ui, |ui| {
                    ui.add_space(14.0);
                    pen.items(ui, &side);
                    ui.add_space(12.0);
                });
            });
            ui.painter().vline(r.response.rect.right(), r.response.rect.y_range(), line);
        }
        egui::CentralPanel::default().frame(Frame::new()).show(ui, |ui| {
            if let Some(why) = problem {
                note(ui, &why, t.warning);
            }
            if !top.is_empty() {
                let frame = Frame::new().inner_margin(Margin::symmetric(24, 9));
                let r = Panel::top("extension_top").resizable(false).show_separator_line(false).frame(frame).show(ui, |ui| pen.items(ui, &top));
                ui.painter().hline(r.response.rect.x_range(), r.response.rect.bottom(), line);
            }
            let frame = Frame::new().inner_margin(Margin { left: 24, right: 24, top: 14, bottom: 20 });
            if let [Item::Screen { id: screen, file }] = &items[..] {
                // It has edges of its own.
                return pen.screen(ui, screen, file);
            }
            if items.last().is_some_and(Item::fills) {
                frame.show(ui, |ui| pen.items(ui, &items));
                return;
            }
            ScrollArea::vertical().id_salt(("extension_page", id, view)).auto_shrink(false).show(ui, |ui| {
                frame.show(ui, |ui| pen.items(ui, &items));
            });
        });
        let events = pen.events;
        self.pass(id, events);
    }

    /// Small controls of the extensions, below the conversation.
    /// The docks below the list at the side, or with a width, below the message box.
    pub fn docks(&mut self, ui: &mut Ui, width: Option<f32>) {
        let mut all = Vec::new();
        for (id, r) in &self.running {
            let (dock, count) = {
                let s = r.shown.lock().unwrap();
                (if s.ended.is_none() { s.dock.clone() } else { Default::default() }, s.count)
            };
            if dock.is_empty() {
                continue;
            }
            let margin = if width.is_some() { Margin { left: 0, right: 0, top: 0, bottom: 8 } } else { Margin { left: 20, right: 14, top: 12, bottom: 12 } };
            let frame = Frame::new().inner_margin(margin);
            let mut pen = Pen { key: Id::unique(("dock", id)), count, events: Vec::new(), boxes: &mut self.view.boxes, of: id, pictures: &mut self.view.pictures, row: false, heard: None };
            Panel::bottom(Id::unique(("dock panel", id))).resizable(false).show_separator_line(false).frame(frame).show(ui, |ui| match width {
                Some(width) => super::view::centered(ui, width, |ui| pen.items(ui, &dock)),
                None => {
                    ui.painter().hline(ui.max_rect().x_range(), ui.max_rect().top() - 12.0, egui::Stroke::new(1.0, t().line));
                    pen.items(ui, &dock);
                }
            });
            all.push((id.clone(), pen.events));
        }
        for (id, events) in all {
            self.pass(&id, events);
        }
    }

    pub fn extension_settings(&mut self, ui: &mut Ui) {
        self.watch_own(ui);
        let t = t();
        heading(ui, "extensions");
        text(ui, "an extension adds an icon with a panel or a page of its own, commands for the message box, and tools for the model", t.small, t.muted);
        text(
            ui,
            "it is a program that can do everything you can do, such as read your files and use the internet. huli tells it \
             nothing about your chats. only a tool that you turn on gets what the model writes to it. turn on only what you trust",
            t.small,
            t.warning,
        );
        ui.add_space(8.0);
        let (mut change, mut switch) = (None, None);
        ui.spacing_mut().item_spacing.y = 0.0;
        for e in &self.extensions.all {
            let on = self.config.extensions.contains(&e.id);
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                paint(&e.icon, ui.painter(), r, if on { t.ink } else { t.muted });
                ui.add_space(4.0);
                ui.add(Label::new(RichText::new(&e.name).font(bold(t.text)).color(t.ink)).selectable(false));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (what, kind) = if on { ("turn off", Kind::On) } else { ("turn on", Kind::Small) };
                    if button(what).named(&format!("{what} {}", e.name)).kind(kind).show(ui).clicked() {
                        change = Some(e.id.clone());
                    }
                });
            });
            let ended = self.running.get(&e.id).and_then(|r| r.shown.lock().unwrap().ended.clone());
            ui.horizontal_top(|ui| {
                ui.add_space(28.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    text(ui, e.about.as_str(), t.small, t.muted);
                    let mut facts: Vec<String> = e.commands.iter().map(|c| format!("/{}", c.name)).collect();
                    facts.push(format!("runs {}", e.run.join(" ")));
                    text(ui, facts.join("  "), t.small, t.muted);
                    if e.project {
                        text(ui, "it is told the folder of the open project, and can add tasks for it to your list", t.small, t.muted);
                    }
                    if let Some(why) = ended {
                        text(ui, why, t.small, t.error);
                    }
                });
            });
            if on && !e.tools.is_empty() {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.add_space(28.0);
                    let asks = self.config.access != Access::Full;
                    text(ui, if asks { "tools for the model, which asks you before it uses one" } else { "tools for the model. in code mode it does not ask, because the access is full" }, t.small, if asks { t.muted } else { t.warning });
                });
            }
            for o in e.offers().filter(|_| on) {
                let used = self.config.extension_tools.contains(&o.key());
                ui.horizontal(|ui| {
                    ui.add_space(28.0);
                    let room = ui.available_width() - 58.0;
                    let (r, hover) = ui.allocate_exact_size(vec2(room, 26.0), Sense::hover());
                    for (x, width, what, color) in [(0.0, 82.0, &o.tool.name, if used { t.ink } else { t.muted }), (90.0, room - 90.0, &o.tool.about, t.muted)] {
                        let g = elided(ui, what, regular(t.small), color, width);
                        ui.painter().galley(pos2(r.left() + x, r.center().y - g.size().y / 2.0).round(), g, color);
                    }
                    hover.on_hover_text(format!("{}\n\nabout {} tokens in every request", o.tool.about, o.tokens()));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (what, kind) = if used { ("on", Kind::On) } else { ("off", Kind::Small) };
                        let name = format!("tool {} of {}: {what}", o.tool.name, e.name);
                        if button(what).named(&name).width(46.0).kind(kind).show(ui).on_hover_text("whether the model may ask to use it").clicked() {
                            switch = Some(o.key());
                        }
                    });
                });
            }
            ui.add_space(12.0);
        }
        ui.spacing_mut().item_spacing.y = 6.0;
        if self.extensions == Default::default() {
            text(ui, "none yet", t.small, t.muted);
        }
        for (name, why) in &self.extensions.broken {
            text(ui, format!("{name} can't be used: {why}"), t.small, t.warning);
        }
        divider(ui);
        text(ui, "they belong here, each in a folder with an extension.json:", t.small, t.muted);
        let folder = self.paths.config.join("extensions");
        text(ui, folder.display().to_string(), t.small, t.ink);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if button("open folder").icon(Icon::Folder).kind(Kind::Small).show(ui).clicked() {
                self.open_own(folder);
            }
            if button("how to make one").icon(Icon::Link).kind(Kind::Small).show(ui).clicked() {
                let address = concat!(env!("CARGO_PKG_REPOSITORY"), "/blob/master/EXTENSIONS.md");
                ui.ctx().open_url(egui::OpenUrl::new_tab(address));
            }
        });
        if let Some(id) = change {
            self.turn_extension(&id);
        }
        if let Some(key) = switch {
            let mut config = self.config.clone();
            match config.extension_tools.iter().position(|k| *k == key) {
                Some(i) => drop(config.extension_tools.remove(i)),
                None => config.extension_tools.push(key),
            }
            self.set_config(config);
        }
    }

    /// Those that run and have something to set.
    pub fn with_settings(&self) -> impl Iterator<Item = &Extension> {
        self.turned_on().filter(|e| self.running.get(&e.id).is_some_and(|r| !r.shown.lock().unwrap().settings.is_empty()))
    }

    /// What can be set in an extension. It keeps that itself, so nothing waits for "save".
    pub fn settings_of(&mut self, ui: &mut Ui, id: &str) {
        let Some(r) = self.running.get(id) else { return };
        heading(ui, &r.extension.name);
        text(ui, r.extension.about.as_str(), t().small, t().muted);
        ui.add_space(6.0);
        let (items, count) = {
            let s = r.shown.lock().unwrap();
            (s.settings.clone(), s.count)
        };
        let mut pen = Pen { key: Id::unique(("extension settings", id)), count, events: Vec::new(), boxes: &mut self.view.boxes, of: id, pictures: &mut self.view.pictures, row: false, heard: None };
        pen.items(ui, &items);
        let events = pen.events;
        self.pass(id, events);
    }

    /// Turns it on or off.
    fn turn_extension(&mut self, id: &str) {
        let mut config = self.config.clone();
        if config.extensions.iter().any(|e| e == id) {
            config.extensions.retain(|e| e != id);
        } else {
            config.extensions.push(id.to_owned());
        }
        self.set_config(config);
        self.run_extensions();
    }
}

/// The pictures that extensions show. Their files are read in another thread.
#[derive(Default)]
pub struct Pictures {
    all: HashMap<String, (Option<egui::TextureHandle>, u64)>,
    wanted: Vec<(String, String, u32)>,
    frame: u64,
    /// The sound of the song that plays, and its file.
    sound: (String, Arc<OnceLock<Vec<u8>>>),
    /// What the extensions draw themselves, by their folders and the parts.
    screens: HashMap<(String, String), Screen>,
}

/// A picture that an extension draws again and again.
#[derive(Default)]
struct Screen {
    /// The file of the picture that is shown, or about to be.
    file: String,
    shown: Option<egui::TextureHandle>,
    /// The next picture, once another thread has read it. Only one is read at a time.
    next: Arc<Mutex<Option<egui::ColorImage>>>,
    reading: Arc<AtomicBool>,
    /// The size it has been told, and the one since when.
    told: [u32; 2],
    size: ([u32; 2], f64),
    /// Where the pointer was, and when that was told.
    pointer: (egui::Vec2, f64),
}

impl Screen {
    /// Takes the newest picture, and reads the next one.
    fn refresh(&mut self, ctx: &egui::Context, file: &str) {
        if let Some(image) = self.next.lock().unwrap().take() {
            match &mut self.shown {
                Some(texture) => texture.set(image, egui::TextureOptions::LINEAR),
                None => self.shown = Some(ctx.load_texture("screen", image, egui::TextureOptions::LINEAR)),
            }
        }
        if file.is_empty() {
            (self.shown, self.file) = (None, String::new());
        } else if self.file != file && !self.reading.swap(true, Ordering::AcqRel) {
            self.file = file.to_owned();
            let (path, next, reading, ctx) = (self.file.clone(), self.next.clone(), self.reading.clone(), ctx.clone());
            std::thread::spawn(move || {
                let image = crate::files::frame(path.as_ref());
                if image.is_some() {
                    *next.lock().unwrap() = image;
                }
                reading.store(false, Ordering::Release);
                ctx.request_repaint();
            });
        }
    }
}

/// What is heard at one moment.
#[derive(Clone, Copy, Debug)]
struct Heard {
    /// How loud each pitch is, from 0 to 1.
    bands: [f32; Heard::BANDS],
    /// How much louder the bass is than it was just before.
    beat: f32,
}

impl Heard {
    const BANDS: usize = 48;
    /// Moments in a second.
    const RATE: f64 = 20.0;

    fn at(all: &[u8], time: f64) -> Option<Self> {
        let at = time.max(0.0) * Self::RATE;
        let moment = |i: usize| all.as_chunks::<{ Self::BANDS }>().0.get(i);
        let (now, part) = (at as usize, at.fract() as f32);
        let a = moment(now)?;
        let b = moment(now + 1).unwrap_or(a);
        let bands = std::array::from_fn(|i| (a[i] as f32 * (1.0 - part) + b[i] as f32 * part) / 255.0);
        // It comes at once and goes slowly.
        let bass = |i: usize| moment(i).map_or(0.0, |m| m[..8].iter().map(|v| *v as f32).sum::<f32>() / 8.0 / 255.0);
        let last = (0..40.min(now + 1)).map(|back| bass(now - back)).collect::<Vec<_>>();
        let usual = last.iter().sum::<f32>() / last.len() as f32;
        let pulse = |from: usize| last.iter().skip(from).take(10).enumerate().map(|(i, v)| (v - usual) * 0.78f32.powi(i as i32)).fold(0.0, f32::max);
        let next = pulse(0).max((bass(now + 1) - usual).max(0.0));
        Some(Self { bands, beat: ((pulse(0) * (1.0 - part) + next * part) * 2.5).min(1.0) })
    }
}

impl Pictures {
    pub fn add(&mut self, ctx: &egui::Context, key: String, image: Option<egui::ColorImage>) {
        let texture = image.map(|i| ctx.load_texture(&key, i, egui::TextureOptions::LINEAR));
        self.all.insert(key, (texture, self.frame));
    }

    /// Lets go of those that are out of sight, when there are many of them, and returns the new ones.
    pub fn next(&mut self, most: usize) -> Vec<(String, String, u32)> {
        if self.all.len() > most {
            let now = self.frame;
            self.all.retain(|_, (_, used)| *used == now);
        }
        self.frame += 1;
        std::mem::take(&mut self.wanted)
    }

    /// What is heard now. The file is read in another thread.
    fn listen(&mut self, ui: &Ui, sound: &Sound) -> Option<Heard> {
        if sound.file.is_empty() {
            self.sound = Default::default();
            return None;
        }
        if self.sound.0 != sound.file {
            self.sound = (sound.file.clone(), Default::default());
            let (file, to, ctx) = (sound.file.clone(), self.sound.1.clone(), ui.ctx().clone());
            std::thread::spawn(move || {
                // An hour of music has 3.5 MB.
                let small = std::fs::metadata(&file).is_ok_and(|m| m.is_file() && m.len() < 16 * 1024 * 1024);
                _ = to.set(if small { std::fs::read(&file).unwrap_or_default() } else { Vec::new() });
                ctx.request_repaint();
            });
        }
        let heard = Heard::at(self.sound.1.get()?, sound.start.map_or(sound.place, since))?;
        if sound.start.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
        Some(heard)
    }

    /// The colors of a picture on all of this place. They stay close to the background, so that everything can be read on it.
    /// They come closer and get brighter with the beat.
    fn behind(&mut self, ui: &Ui, r: Rect, file: &str, beat: f32) {
        let key = format!("0 {file}");
        let Some((texture, used)) = self.all.get_mut(&key) else {
            self.all.insert(key.clone(), (None, self.frame));
            self.wanted.push((key, file.to_owned(), 0));
            return;
        };
        *used = self.frame;
        if let Some(texture) = texture {
            let part = Rect::from_center_size(pos2(0.5, 0.5), vec2((r.width() / r.height()).min(1.0), (r.height() / r.width()).min(1.0)) * (1.0 - 0.12 * beat));
            ui.painter().image(texture.id(), r, part, egui::Color32::WHITE);
            ui.painter().rect_filled(r, 0.0, t().bg.gamma_multiply(0.74 - 0.22 * beat));
        }
    }

    fn paint(&mut self, ui: &Ui, r: Rect, file: &str) {
        self.shaped(ui, r, file, t().radius * 0.6);
    }

    fn shaped(&mut self, ui: &Ui, r: Rect, file: &str, round: f32) {
        let t = t();
        if !ui.is_rect_visible(r) {
            return;
        }
        ui.painter().rect_filled(r, round, t.surface);
        if file.is_empty() {
            return;
        }
        let side = match r.width() {
            w if w > 400.0 => 800,
            w if w > 60.0 => 320,
            _ => 96,
        };
        let key = format!("{side} {file}");
        match self.all.get_mut(&key) {
            Some((texture, used)) => {
                *used = self.frame;
                if let Some(texture) = texture {
                    // The middle of it, as a square.
                    let [w, h] = texture.resolution().map(|n| n as f32);
                    let part = vec2((h / w).min(1.0), (w / h).min(1.0));
                    let shape = egui::epaint::RectShape::filled(r, round, egui::Color32::WHITE);
                    ui.painter().add(shape.with_texture(texture.id(), Rect::from_center_size(pos2(0.5, 0.5), part)));
                }
            }
            None => {
                self.all.insert(key.clone(), (None, self.frame));
                self.wanted.push((key, file.to_owned(), side));
            }
        }
    }
}

/// The seconds since this Unix time.
fn since(start: f64) -> f64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64()) - start
}

/// How far the tracks of a graph are from each other.
const TRACK: f32 = 15.0;

/// Each track has its color, from those of the theme.
fn track(n: u8) -> egui::Color32 {
    let t = t();
    [t.accent, t.code_string, t.code_number, t.code_function, t.code_keyword, t.warning][usize::from(n) % 6]
}

/// The part of a graph that belongs to one line of a list. Its lines meet those of the lines above and below.
fn graph(painter: &Painter, r: Rect, g: &Graph, on: bool) {
    let x = |n: u8| r.left() + (f32::from(n) + 0.5) * TRACK;
    let dot = pos2(x(g.dot), r.center().y);
    let stroke = |n: u8| egui::Stroke::new(1.8, track(n));
    // A single segment would be moved to whole pixels, and stand a bit beside the curves.
    let straight = |n: u8, from: f32, to: f32| _ = painter.add(egui::Shape::line(vec![pos2(x(n), from), pos2(x(n), to)], stroke(n)));
    for &n in &g.past {
        straight(n, r.top(), r.bottom());
    }
    for (all, end) in [(&g.from, r.top()), (&g.to, r.bottom())] {
        for &n in all.iter().filter(|n| **n != g.dot) {
            // Out of the dot to the side, and around a corner onto the track.
            let (side, way) = ((x(n) - dot.x).signum(), (end - dot.y).signum());
            let round = TRACK * 0.55;
            let corner = pos2(x(n), dot.y);
            let (a, b) = (corner - vec2(side * round, 0.0), corner + vec2(0.0, way * round));
            let mut line = vec![dot];
            line.extend((0..=8).map(|i| {
                let k = i as f32 / 8.0;
                a.lerp(corner, k).lerp(corner.lerp(b, k), k)
            }));
            line.push(pos2(x(n), end));
            painter.add(egui::Shape::line(line, stroke(n)));
        }
    }
    for (all, end) in [(&g.from, r.top()), (&g.to, r.bottom())] {
        if all.contains(&g.dot) {
            straight(g.dot, dot.y, end);
        }
    }
    let t = t();
    if on {
        painter.circle(dot, 5.5, t.bg, stroke(g.dot));
        painter.circle_filled(dot, 2.5, t.ink);
    } else {
        painter.circle_filled(dot, 4.0, track(g.dot));
    }
}

/// The bars of what is heard, around a round picture. The bass is at the bottom, and both halves are the same.
fn ring(painter: &Painter, middle: egui::Pos2, from: f32, to: f32, heard: &Heard) {
    let t = t();
    let width = (from * std::f32::consts::PI / Heard::BANDS as f32 * 0.5).max(1.0);
    for (i, loud) in heard.bands.iter().enumerate() {
        let angle = (i as f32 + 0.5) / Heard::BANDS as f32 * std::f32::consts::PI;
        let end = from + 2.0 + (to - from - 2.0) * loud;
        let color = t.accent.lerp_to_gamma(t.ink, *loud);
        for side in [-1.0, 1.0] {
            let way = vec2(angle.sin() * side, angle.cos());
            painter.line_segment([middle + way * from, middle + way * end], egui::Stroke::new(width, color));
        }
    }
}

/// How lines follow the time: whether they do, and how they slide to the one of now.
#[derive(Clone, Copy)]
struct Follow {
    on: bool,
    from: f32,
    to: f32,
    since: f64,
}

impl Follow {
    fn place(&self, time: f64) -> f32 {
        let part = ((time - self.since) / 0.35).clamp(0.0, 1.0) as f32;
        self.from + (self.to - self.from) * part * part * (3.0 - 2.0 * part)
    }

    /// Goes on from this place.
    fn again(&mut self, time: f64, from: f32) {
        *self = Follow { on: true, from, since: time, to: self.to };
    }
}

/// A word of a line, and when it is heard.
struct Word {
    /// Its first letter in the line.
    first: usize,
    text: String,
    at: f64,
    end: f64,
}

impl Word {
    /// How long it takes to light up, and to fade again.
    const UP: f64 = 0.12;
    const DOWN: f64 = 0.7;

    fn light(&self, now: f64) -> f32 {
        let up = ((now - self.at) / Self::UP).clamp(0.0, 1.0);
        let down = ((now - self.end) / Self::DOWN).clamp(0.0, 1.0);
        (up * (1.0 - down).powi(2)) as f32
    }

    /// In the current line, a word gets darker once it is over, but stays brighter than the other lines.
    fn rest(&self, now: f64, since: f64) -> f32 {
        let most = if now < self.at + Self::UP { 0.57 } else { 0.3 };
        most * (since / 0.25).clamp(0.0, 1.0) as f32
    }

    /// Where it is in its line. The first one of a row is not at the end of the row above.
    fn place(&self, line: &egui::Galley) -> egui::Vec2 {
        line.pos_from_cursor(egui::text::CCursor { index: self.first.into(), prefer_next_row: true }).min.to_vec2()
    }

    fn changes(&self, now: f64) -> bool {
        now < self.end + Self::DOWN
    }
}

/// The words of a line whose times are known. Those that are not in it are left out.
fn known(line: &Timed) -> Vec<Word> {
    let mut from = 0;
    let word = |w: &Timed| {
        let text = w.text.trim();
        let start = from + line.text[from..].find(text).filter(|_| !text.is_empty())?;
        from = start + text.len();
        let at = w.at?;
        Some(Word { first: line.text[..start].chars().count(), text: text.to_owned(), at, end: w.end.unwrap_or(at).max(at) })
    };
    line.words.iter().filter_map(word).collect()
}

/// The words of a line. Only the time of the whole line is known, so a longer word gets more of it.
fn words(line: &str, at: f64, end: f64) -> Vec<Word> {
    // Chinese and Japanese have no spaces. Each of their letters is like a word.
    let alone = |c: char| ('\u{2e80}'..'\u{a000}').contains(&c) || ('\u{f900}'..'\u{fb00}').contains(&c);
    let mut all: Vec<(usize, String)> = Vec::new();
    let mut open = false;
    for (i, c) in line.chars().enumerate() {
        match all.last_mut() {
            _ if c.is_whitespace() => open = false,
            Some((_, word)) if open && !alone(c) => word.push(c),
            _ => {
                all.push((i, c.to_string()));
                open = !alone(c);
            }
        }
    }
    let share = |w: &str| w.chars().count() as f64 + 2.0;
    let sum: f64 = all.iter().map(|(_, w)| share(w)).sum();
    // The time of a line can include a pause behind it.
    let each = ((end - at).max(0.0) / sum.max(1.0)).min(0.11);
    let mut next = at;
    let word = |(first, text): (usize, String)| {
        let at = next;
        next += each * share(&text);
        Word { first, text, at, end: next }
    };
    all.into_iter().map(word).collect()
}

/// Draws a word again, as bright as `body`, with some light around it.
fn glow(painter: &Painter, place: egui::Pos2, word: &str, size: f32, light: f32, body: f32) {
    let ink = t().ink;
    let g = painter.layout_no_wrap(word.to_owned(), bold(size), egui::Color32::PLACEHOLDER);
    for (far, strength) in [(3.0, 0.05), (1.5, 0.09)].into_iter().filter(|_| light > 0.0) {
        for i in 0..8 {
            let by = egui::Vec2::angled(i as f32 * std::f32::consts::TAU / 8.0) * far;
            painter.galley(place + by, g.clone(), ink.gamma_multiply(strength * light));
        }
    }
    painter.galley(place, g, ink.gamma_multiply(body));
}

/// Draws the parts of a panel, and keeps what the user does with them.
struct Pen<'a> {
    key: Id,
    /// The extension.
    of: &'a str,
    boxes: &'a mut Boxes,
    count: u64,
    events: Vec<Value>,
    pictures: &'a mut Pictures,
    /// Whether the parts are next to each other.
    row: bool,
    /// What is heard right now, if that is shown.
    heard: Option<Heard>,
}

impl Pen<'_> {
    fn items(&mut self, ui: &mut Ui, items: &[Item]) {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for (i, item) in items.iter().enumerate() {
            if i > 0 && !self.row && matches!(item, Item::Text { style: Style::Title, .. }) {
                ui.add_space(12.0);
            }
            ui.push_id(i, |ui| self.item(ui, item));
        }
    }

    fn click(&mut self, id: &str) {
        self.events.push(json!({"event": "click", "id": id}));
    }

    /// A picture that the extension draws for exactly this place, and what the user does on it.
    fn screen(&mut self, ui: &mut Ui, id: &str, file: &str) {
        let (now, scale) = (ui.input(|i| i.time), ui.ctx().pixels_per_point());
        let (r, _) = ui.allocate_exact_size(ui.available_size().max(vec2(8.0, 8.0)), Sense::hover());
        let key = self.key.with(("screen", id));
        let response = ui.interact(r, key, Sense::click_and_drag());
        response.widget_info(|| WidgetInfo::labeled(egui::Role::Image, true, id));
        let s = self.pictures.screens.entry((self.of.to_owned(), id.to_owned())).or_default();
        s.refresh(ui.ctx(), file);
        if let Some(texture) = &s.shown {
            // While the place changes, the last picture keeps its shape.
            let [w, h] = texture.resolution().map(|n| n as f32);
            let fits = (r.width() * scale / w).min(r.height() * scale / h);
            let fits = if (fits - 1.0).abs() < 0.02 { 1.0 } else { fits };
            let place = Rect::from_min_size(r.min, vec2(w, h) * fits / scale);
            ui.painter().with_clip_rect(r).image(texture.id(), place, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), egui::Color32::WHITE);
        }
        // Its size is told once it stands still.
        let size = [(r.width() * scale).round() as u32, (r.height() * scale).round() as u32];
        if s.size.0 != size {
            s.size = (size, now);
        }
        if s.told != size {
            if s.told == [0, 0] || now - s.size.1 > 0.15 {
                s.told = size;
                self.events.push(json!({"event": "size", "id": id, "width": size[0], "height": size[1], "scale": scale}));
            } else {
                ui.ctx().request_repaint_after(Duration::from_millis(160));
            }
        }
        let mut tell = |what: &str, more: Value| {
            let mut event = json!({"event": "screen", "id": id, "what": what});
            event.as_object_mut().unwrap().extend(more.as_object().cloned().unwrap_or_default());
            self.events.push(event);
        };
        let at = |p: egui::Pos2| (p - r.min) * scale;
        if let Some(p) = response.interact_pointer_pos().or(response.hover_pos()).map(at) {
            let (down, up, by) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released(), i.smooth_scroll_delta()));
            // Many movements in a row are told as one.
            if s.pointer.0 != p && (now - s.pointer.1 > 0.04 || down || up) {
                s.pointer = (p, now);
                tell("move", json!({"x": p.x, "y": p.y}));
            } else if s.pointer.0 != p {
                ui.ctx().request_repaint_after(Duration::from_millis(40));
            }
            if down && response.contains_pointer() {
                response.request_focus();
                tell("down", json!({"x": p.x, "y": p.y}));
            }
            if up {
                tell("up", json!({"x": p.x, "y": p.y}));
            }
            if by != egui::Vec2::ZERO && response.contains_pointer() {
                tell("scroll", json!({"x": p.x, "y": p.y, "dx": -by.x * scale, "dy": -by.y * scale}));
            }
        }
        if response.has_focus() {
            let all = egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: false };
            ui.memory_mut(|m| m.set_focus_lock_filter(key, all));
            for e in ui.input(|i| i.events.clone()) {
                match e {
                    egui::Event::Text(text) | egui::Event::Paste(text) => tell("text", json!({"text": text})),
                    egui::Event::Key { key, pressed: true, modifiers, .. } if !modifiers.command && KEYS.contains(&key) => {
                        tell("key", json!({"key": key.name(), "shift": modifiers.shift}));
                    }
                    _ => {}
                }
            }
        }
    }

    fn item(&mut self, ui: &mut Ui, i: &Item) {
        let t = t();
        match i {
            Item::Text { text: what, style, id } => {
                let (font, color) = match style {
                    Style::Title => (bold(t.text), t.ink),
                    Style::Heading => (bold(t.text * 1.5), t.ink),
                    Style::Normal => (regular(t.text), t.ink),
                    Style::Dim => (regular(t.small), t.muted),
                    Style::Error => (regular(t.small), t.error),
                };
                let label = Label::new(RichText::new(what).font(font).color(color));
                let label = if self.row { label.truncate() } else { label.wrap() };
                if id.is_empty() {
                    ui.add(label);
                } else if ui.add(label.selectable(false).sense(Sense::click())).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    self.click(id);
                }
            }
            Item::Markdown { blocks } => {
                // Long lines are hard to read.
                let width = ui.available_width().min(t.column);
                ui.allocate_ui(vec2(width, 0.0), |ui| {
                    ui.set_width(width);
                    crate::markdown::show(ui, blocks);
                });
            }
            Item::Editor { id, text, file, focus } => {
                let width = ui.available_width().min(t.column);
                ui.allocate_ui(vec2(width, 0.0), |ui| {
                    ui.set_width(width);
                    self.boxes.show(ui, self.key.with(("box", id)), (self.of, id), text, file, *focus);
                });
            }
            Item::Screen { id, file } => self.screen(ui, id, file),
            Item::Choice { id, value, items } => {
                let all: Vec<(Icon, &str)> = items.iter().map(|e| (Icon::named(&e.icon).unwrap_or(Icon::File), e.text.as_str())).collect();
                let now = items.iter().position(|e| e.id == *value).unwrap_or(0);
                if let Some(e) = crate::ui::pair(ui, &all, now, None).and_then(|i| items.get(i)) {
                    self.events.push(json!({"event": "change", "id": id, "value": e.id}));
                }
            }
            Item::Image { file, size, id, title, note, round } => {
                // The sound needs a circle. Without it, the picture stays as large, so that nothing jumps when the ring comes.
                let round = *size <= 1.0 && (*round || self.heard.is_some());
                const PART: f32 = 0.36;
                let sense = if id.is_empty() { Sense::hover() } else { Sense::click() };
                let room = ui.available_size();
                let (r, response) = if *size <= 1.0 {
                    let (all, _) = ui.allocate_exact_size(vec2(room.x, room.y.max(8.0)), Sense::hover());
                    let below = if title.is_empty() && note.is_empty() { 0.0 } else { 62.0 };
                    let side = (all.width().min(all.height() - below).max(8.0) * size.max(0.1)).floor();
                    let r = Rect::from_center_size(all.center() - vec2(0.0, below / 2.0), egui::Vec2::splat(side));
                    let line = |what: &str, font, color, y: f32| {
                        let g = elided(ui, what, font, color, side);
                        // Below the left edge of a square, and below the middle of a circle.
                        let left = if round { (side - g.size().x) / 2.0 } else { 0.0 };
                        ui.painter().galley(pos2(r.left() + left, r.bottom() + y).round(), g, color);
                    };
                    if below > 0.0 {
                        line(title, bold(t.text * 1.5), t.ink, 14.0);
                        line(note, regular(t.text), t.ink.gamma_multiply(0.7), 42.0);
                    }
                    let shadow = egui::epaint::Shadow { offset: [0, 8], blur: 30, spread: 0, color: egui::Color32::from_black_alpha(if t.is_light() { 50 } else { 110 }) };
                    if !round {
                        ui.painter().add(shadow.as_shape(r, t.radius * 0.6));
                    } else if self.heard.is_none() {
                        let radius = r.width() * PART;
                        ui.painter().add(shadow.as_shape(Rect::from_center_size(r.center(), egui::Vec2::splat(radius * 2.0)), radius));
                    }
                    (r, ui.interact(r, ui.scope_id().with("picture"), sense))
                } else {
                    ui.allocate_exact_size(egui::Vec2::splat(size.clamp(8.0, 400.0)), sense)
                };
                match round {
                    true => {
                        let radius = r.width() * PART;
                        if let Some(heard) = &self.heard {
                            ring(ui.painter(), r.center(), radius * 1.06, r.width() / 2.0, heard);
                        }
                        self.pictures.shaped(ui, Rect::from_center_size(r.center(), egui::Vec2::splat(radius * 2.0)), file, radius);
                    }
                    false => self.pictures.paint(ui, r, file),
                }
                if !id.is_empty() {
                    response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, id));
                    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        self.click(id);
                    }
                }
            }
            Item::Button { id, text, icon, enabled, on, dot, main, large, pick } => {
                let icon = Icon::named(icon);
                let b = match icon {
                    Some(icon) if text.is_empty() => icon_button(icon, id),
                    _ => button(if text.is_empty() { id } else { text }).kind(Kind::Small),
                };
                let b = if let Some(icon) = icon { b.icon(icon) } else { b };
                let b = if *on { b.kind(if *dot { Kind::Dot } else { Kind::On }) } else { b };
                // Without a word, only the color tells that it is on.
                let b = if *on && !*dot && !*main && !*large && text.is_empty() && icon.is_some() { b.color(Some(t.ink)) } else { b };
                let b = if *main { b.kind(Kind::Main) } else { b };
                let b = if *large { b.kind(Kind::Large) } else { b };
                if b.enabled(*enabled).show(ui).clicked() {
                    match pick {
                        Some(Pick::Folder) => self.events.push(json!({"event": PICK, "id": id})),
                        None => self.click(id),
                    }
                }
            }
            Item::Row { items, align } => {
                // How wide it was the last time with everything, without its sliders, and also without its texts.
                let key = ui.scope_id().with("row");
                let mut known = ui.data(|d| d.get_temp::<[f32; 3]>(key)).unwrap_or([0.0; 3]);
                let sliders = items.iter().any(|i| matches!(i, Item::Slider { width, .. } if *width > 0.0));
                let without = if sliders { known.iter().position(|w| *w <= ui.available_width() + 0.5).unwrap_or(2) } else { 0 };
                let was = Some(known[without]).filter(|w| *w > 0.0);
                let fewer: Vec<Item>;
                let items = if without > 0 {
                    let stays = |i: &&Item| !matches!(i, Item::Slider { .. }) && (without == 1 || !matches!(i, Item::Text { .. }));
                    fewer = items.iter().filter(stays).cloned().collect();
                    &fewer
                } else {
                    items
                };
                let free = (ui.available_width() - was.unwrap_or(0.0)).max(0.0);
                let before = std::mem::replace(&mut self.row, true);
                // All of them stand in the middle of the highest one.
                let highest = |i: &Item| match i {
                    Item::Button { main: true, .. } => 34.0,
                    Item::Button { large: true, .. } => 28.0,
                    _ => 0.0,
                };
                let height = items.iter().map(highest).fold(ui.spacing().interact_size.y, f32::max);
                let room = vec2(ui.available_width(), height);
                let now = ui.allocate_ui_with_layout(room, Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(match align {
                        Place::Start => 0.0,
                        Place::Center => (free / 2.0).floor(),
                        Place::End => free.floor(),
                    });
                    let start = ui.cursor().left();
                    self.items(ui, items);
                    ui.min_rect().right() - start
                });
                self.row = before;
                if was.is_none_or(|w| (w - now.inner).abs() > 0.5) {
                    known[without] = now.inner;
                    ui.data_mut(|d| d.insert_temp(key, known));
                    ui.ctx().request_repaint();
                }
            }
            Item::Columns { columns, widths } => self.columns(ui, columns, widths),
            Item::Slider { id, value, max, start, from, to, icon, width } => {
                let height = t.label + 2.0;
                let name = |s: &str| elided(ui, s, regular(t.label), t.muted, ui.available_width() / 3.0);
                let (from, to) = (name(from), name(to));
                let room = if *width > 0.0 { *width } else { ui.available_width() };
                ui.allocate_ui_with_layout(vec2(room, height.max(14.0)), Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let end = if to.is_empty() { 0.0 } else { to.size().x + 8.0 };
                    let text = |ui: &mut Ui, g: std::sync::Arc<egui::Galley>| {
                        if g.size().x > 0.0 {
                            let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
                            ui.painter().galley(r.min, g, t.muted);
                        }
                    };
                    if let Some(icon) = Icon::named(icon) {
                        ui.add_space(8.0);
                        let (r, response) = ui.allocate_exact_size(egui::Vec2::splat(14.0), Sense::click());
                        response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, id));
                        let response = response.on_hover_cursor(CursorIcon::PointingHand);
                        icon.paint(ui.painter(), r, if response.hovered() { t.ink } else { t.muted });
                        if response.clicked() {
                            self.events.push(json!({"event": "click", "id": id}));
                        }
                    }
                    text(ui, from);
                    let width = (ui.available_width() - end).max(20.0);
                    if let Some(value) = slider(ui, self.key.with(id), id, width, start.map_or(*value, |start| moved(ui, start, width, *max)), *max, self.count) {
                        self.events.push(json!({"event": "change", "id": id, "value": value}));
                    }
                    text(ui, to);
                });
            }
            Item::Input { id, hint, clear, focus } => {
                let key = self.key.with(id);
                let mut value = ui.data(|d| d.get_temp::<String>(key)).unwrap_or_default();
                let r = input(ui, &mut value, hint, ui.available_width());
                if *focus {
                    let frame = ui.ctx().cumulative_frame_nr();
                    let last = ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or_default::<u64>(key.with("seen")), frame));
                    if last + 1 < frame {
                        r.request_focus();
                    }
                }
                if r.changed() {
                    self.events.push(json!({"event": "change", "id": id, "value": value}));
                }
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    self.events.push(json!({"event": "submit", "id": id, "value": value}));
                    if *clear {
                        value.clear();
                    }
                }
                ui.data_mut(|d| d.insert_temp(key, value));
            }
            Item::List { id, items } => {
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let tall = items.iter().any(|e| !e.image.is_empty());
                    let tracks = items.iter().filter_map(|e| e.graph.as_ref()).map(Graph::tracks).max().unwrap_or(0);
                    for (i, e) in items.iter().enumerate() {
                        ui.push_id(i, |ui| self.entry(ui, id, e, tall, tracks));
                    }
                });
            }
            Item::Grid { id, items, rows } => self.grid(ui, id, items, *rows),
            Item::Lines { id, items, start, place, below } => {
                let now = start.map_or(*place, since);
                self.lines(ui, id, items, below, now, start.is_some());
            }
            Item::Line => {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
                ui.painter().hline(r.x_range(), r.center().y, egui::Stroke::new(1.0, t.line));
            }
        }
    }

    fn columns(&mut self, ui: &mut Ui, columns: &[Vec<Item>], widths: &[f32]) {
        const GAP: f32 = 20.0;
        // One with a picture at its top and the width 0 is as wide as the picture.
        let fixed = |i: usize| match columns[i].first() {
            Some(Item::Image { size, .. }) if *size > 1.0 && widths.get(i) == Some(&0.0) => size.clamp(8.0, 400.0),
            _ => 0.0,
        };
        // Without much room, the others go below each other.
        if ui.available_width() < 260.0 && (0..columns.len()).all(|i| fixed(i) == 0.0) {
            for (i, items) in columns.iter().enumerate() {
                ui.push_id(i, |ui| self.items(ui, items));
            }
            return;
        }
        // Two that want all the room share the height when they are not next to each other.
        if ui.available_width() < 520.0 && columns.iter().all(|c| c.last().is_some_and(Item::fills)) {
            let height = (ui.available_height() - GAP * (columns.len() - 1) as f32) / columns.len() as f32;
            for (i, items) in columns.iter().enumerate() {
                let (place, _) = ui.allocate_exact_size(vec2(ui.available_width(), height.max(1.0)), Sense::hover());
                self.items(&mut ui.new_child(UiBuilder::new().id_salt(i).max_rect(place).layout(Layout::top_down(Align::Min))), items);
                ui.add_space(GAP - ui.spacing().item_spacing.y);
            }
            return;
        }
        let share = |i: usize| match widths.get(i).copied().filter(|w| w.is_finite() && *w > 0.0) {
            _ if fixed(i) > 0.0 => 0.0,
            w => w.unwrap_or(1.0),
        };
        let all = (0..columns.len()).map(share).sum::<f32>().max(0.01);
        let space = ui.available_rect_before_wrap();
        let taken = (0..columns.len()).map(fixed).sum::<f32>() + GAP * columns.len().saturating_sub(1) as f32;
        let room = (space.width() - taken).max(0.0);
        // How high they were in the last frame, to put the lower ones in the middle.
        let key = ui.scope_id().with("columns");
        let was = ui.data(|d| d.get_temp::<Vec<f32>>(key)).filter(|w| w.len() == columns.len());
        let heights = was.clone().unwrap_or_else(|| vec![0.0; columns.len()]);
        let most = heights.iter().copied().fold(0.0, f32::max);
        let (mut x, mut now) = (space.left(), Vec::new());
        for (i, items) in columns.iter().enumerate() {
            let width = fixed(i) + room * share(i) / all;
            let top = space.top() + ((most - heights[i]) / 2.0).round();
            let place = Rect::from_min_size(pos2(x, top), vec2(width, space.height().max(1.0)));
            let mut column = ui.new_child(UiBuilder::new().id_salt(i).max_rect(place).layout(Layout::top_down(Align::Min)));
            self.items(&mut column, items);
            now.push(column.min_rect().height());
            x += width + GAP;
        }
        ui.allocate_rect(Rect::from_min_size(space.min, vec2(space.width(), now.iter().copied().fold(0.0, f32::max))), Sense::hover());
        if was.as_ref() != Some(&now) {
            ui.data_mut(|d| d.insert_temp(key, now));
            ui.ctx().request_repaint();
        }
    }

    /// A line of a list, in which the graph has so many tracks.
    fn entry(&mut self, ui: &mut Ui, list: &str, e: &Entry, tall: bool, tracks: usize) {
        let t = t();
        let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), if tall { 48.0 } else { 26.0 }), Sense::click());
        response.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, e.on, e.tags.iter().chain([&e.text]).map(String::as_str).collect::<Vec<_>>().join(" ")));
        if !ui.is_rect_visible(r) {
            return;
        }
        let hot = ui.rect_contains_pointer(r);
        // A song that plays has another color, so that only the one under the pointer looks chosen.
        if hot || e.on && !tall {
            ui.painter().rect_filled(r.expand2(vec2(6.0, 0.0)), t.radius * 0.6, t.surface);
        }
        let mut left = r.left();
        if tall {
            self.pictures.paint(ui, Rect::from_center_size(pos2(left + 18.0, r.center().y), vec2(36.0, 36.0)), &e.image);
            left += 48.0;
        }
        if tracks > 0 {
            // A wide graph is cut, so that the texts still have room.
            let place = r.with_min_x(left).with_max_x(left + (tracks as f32 * TRACK).min(r.width() * 0.4));
            if let Some(g) = &e.graph {
                graph(&ui.painter().with_clip_rect(place.expand2(vec2(3.0, 0.0)).intersect(ui.clip_rect())), place, g, e.on);
            }
            left = place.right() + 10.0;
        }
        let color = e.graph.as_ref().map_or(t.accent, |g| track(g.dot));
        let most = left + r.width() * 0.35;
        for (i, tag) in e.tags.iter().enumerate() {
            let g = elided(ui, tag, regular(t.label), t.ink, 170.0);
            let more = elided(ui, &format!("+{}", e.tags.len() - i), regular(t.label), t.muted, 40.0);
            let fits = i == 0 || left + g.size().x + 12.0 <= most;
            let g = if fits { g } else { more };
            let place = Rect::from_center_size(pos2(left + g.size().x / 2.0 + 5.0, r.center().y), vec2(g.size().x + 10.0, 18.0)).round();
            if fits {
                ui.painter().rect(place, t.radius * 0.6, color.gamma_multiply(0.14), egui::Stroke::new(1.0, color.gamma_multiply(0.7)), egui::StrokeKind::Inside);
            }
            ui.painter().galley((place.center() - g.size() / 2.0).round(), g, t.ink);
            left = place.right() + if i + 1 == e.tags.len() || !fits { 8.0 } else { 5.0 };
            if !fits {
                break;
            }
        }
        let mut right = r.right();
        let mut put = |ui: &Ui, what: &str, room: f32| {
            let g = elided(ui, what, regular(t.small), t.muted, room);
            right -= g.size().x;
            ui.painter().galley(pos2(right, r.center().y - g.size().y / 2.0).round(), g, t.muted);
            right -= 12.0;
        };
        let middle = r.center().y;
        if !e.end.is_empty() {
            put(ui, &e.end, 90.0);
        }
        let color = if e.on && tall { t.accent } else if hot || tall || e.on { t.ink } else { t.muted };
        let actions: Vec<_> = e.actions.iter().filter(|a| hot || a.on).collect();
        if !tall && !e.note.is_empty() && actions.is_empty() {
            put(ui, &e.note, r.width() * 0.4);
        }
        let end = if e.end.is_empty() { r.right() } else { r.right() - elided(ui, &e.end, regular(t.small), t.muted, 90.0).size().x - 12.0 };
        let notes = if tall || e.note.is_empty() || !actions.is_empty() { 0.0 } else { elided(ui, &e.note, regular(t.small), t.muted, r.width() * 0.4).size().x + 12.0 };
        let mut room = end - left - notes - actions.len() as f32 * 28.0;
        let mut end = end;
        if e.near {
            let wide = |what: &str, size: f32| elided(ui, what, regular(size), color, room).size().x;
            let text = wide(&e.text, if tall { t.text } else { t.small }).max(if tall { wide(&e.note, t.small) } else { 0.0 });
            room = room.min(text.ceil() + 1.0);
            end = end.min(left + room + 12.0 + actions.len() as f32 * 28.0);
        }
        let line = |what: &str, y: f32, size: f32, color| {
            let g = elided(ui, what, regular(size), color, room);
            ui.painter().galley(pos2(left, y - g.size().y / 2.0).round(), g, color);
        };
        let (y, size) = if tall && !e.note.is_empty() { (middle - 9.0, t.text) } else { (middle, if tall { t.text } else { t.small }) };
        if e.slide {
            let place = Rect::from_center_size(pos2(left + room / 2.0, y), vec2(room, 20.0));
            slide(ui, ui.scope_id().with("slide"), &e.text, regular(size), color, place);
        } else {
            line(&e.text, y, size, color);
        }
        if tall && !e.note.is_empty() {
            line(&e.note, middle + 10.0, t.small, t.muted);
        }
        let mut action = None;
        if !actions.is_empty() {
            let place = Rect::from_min_max(pos2(end - actions.len() as f32 * 28.0, r.top()), pos2(end, r.bottom()));
            let mut ui = ui.new_child(UiBuilder::new().id_salt("actions").max_rect(place).layout(Layout::right_to_left(Align::Center)));
            ui.spacing_mut().item_spacing.x = 4.0;
            for a in actions.iter().rev() {
                let name = if a.text.is_empty() { &a.id } else { &a.text };
                if icon_button(Icon::named(&a.icon).unwrap_or(Icon::Piece), name).show(&mut ui).clicked() {
                    action = Some(a.id.as_str());
                }
            }
        }
        let clicked = response.on_hover_cursor(CursorIcon::PointingHand).clicked();
        if let Some(action) = action {
            self.events.push(json!({"event": "click", "id": list, "value": e.id, "action": action}));
        } else if clicked {
            self.events.push(json!({"event": "click", "id": list, "value": e.id}));
        }
    }

    /// Lines that go along with the time. They stay where the user scrolls to, until they shall follow again.
    fn lines(&mut self, ui: &mut Ui, id: &str, items: &[Timed], below: &[Item], now: f64, moves: bool) {
        /// A line is marked a moment before it is heard.
        const SOON: f64 = 0.15;
        let t = t();
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ui.available_height().max(60.0)), Sense::hover());
        let mut ui = ui.new_child(UiBuilder::new().id_salt(id).max_rect(rect).layout(Layout::top_down(Align::Min)));
        // They fade out at the top and at the bottom by themselves, whatever is behind them.
        ui.spacing_mut().scroll.fade.strength = 0.0;
        let fade = |y: f32| {
            let part = ((y - rect.top()).min(rect.bottom() - y) / (rect.height() * 0.3)).clamp(0.0, 1.0);
            part * part * (3.0 - 2.0 * part)
        };
        let (size, gap) = if rect.width() > 460.0 { (t.text * 2.0, 28.0) } else { (t.text * 1.5, 16.0) };
        // Other lines start again, in the middle.
        let key = self.key.with(id).with(items.iter().map(|l| l.text.as_str()).collect::<Vec<_>>());
        let timed = items.iter().any(|l| l.at.is_some());
        let heard = |l: &Timed| l.at.is_some_and(|at| at <= now + SOON);
        let current = items.iter().rposition(heard);
        if let Some(next) = items.iter().skip(current.map_or(0, |c| c + 1)).find_map(|l| l.at).filter(|_| moves) {
            ui.ctx().request_repaint_after(Duration::from_secs_f64((next - now - SOON).clamp(0.01, 60.0)));
        }

        // Without times, the first one starts below the part that fades.
        let space = rect.height() * if timed { 0.5 } else { 0.3 };
        let mut end = space;
        let texts: Vec<_> = items
            .iter()
            .map(|l| {
                let g = ui.painter().layout(l.text.clone(), bold(size), egui::Color32::PLACEHOLDER, rect.width() - 12.0);
                let top = end;
                end += g.size().y + gap;
                (top, g)
            })
            .collect();
        let target = current.map_or(0.0, |c| texts[c].0 + texts[c].1.size().y / 2.0 - rect.height() / 2.0);
        let time = ui.input(|i| i.time);
        let mut f = ui.data(|d| d.get_temp::<Follow>(key)).unwrap_or(Follow { on: timed, from: target, to: target, since: time });
        if f.to != target {
            f = Follow { from: f.place(time), to: target, since: time, ..f };
        }
        // The area below takes the movement of the wheel away.
        if ui.rect_contains_pointer(rect) && ui.input(|i| i.smooth_scroll_delta().y != 0.0) {
            f.on = false;
        }
        let place = f.place(time);
        if f.on && place != target {
            ui.ctx().request_repaint();
        }
        let mut area = ScrollArea::vertical().id_salt(key).auto_shrink(false).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
        if f.on {
            area = area.vertical_scroll_offset(place);
        }
        let (mut clicked, mut lit) = (false, false);
        let shown = area.show(&mut ui, |ui| {
            let (all, _) = ui.allocate_exact_size(vec2(rect.width(), end + space.max(if below.is_empty() { 0.0 } else { 40.0 })), Sense::hover());
            for (i, (top, g)) in texts.into_iter().enumerate() {
                let r = Rect::from_min_size(all.min + vec2(0.0, top), vec2(rect.width(), g.size().y));
                if !ui.is_rect_visible(r) {
                    continue;
                }
                let can = items[i].at.is_some();
                let response = ui.interact(r.expand2(vec2(0.0, gap / 2.0)), ui.scope_id().with(i), if can { Sense::click() } else { Sense::hover() });
                response.widget_info(|| WidgetInfo::selected(egui::Role::Button, can, current == Some(i), &items[i].text));
                // Its words light up, and a line that is over still has the last one of them for a moment.
                let sung = items[i].at.zip(items[i].end).filter(|_| current.is_some_and(|c| c == i || c == i + 1));
                let color = match () {
                    _ if !timed || current == Some(i) && sung.is_none() => t.ink,
                    _ if can && response.hovered() => t.accent,
                    _ => t.ink.gamma_multiply(0.42),
                };
                let fade = fade(r.center().y);
                ui.painter().galley(r.min, g.clone(), color.gamma_multiply(fade));
                let since = now + SOON - items[i].at.unwrap_or(now);
                let sung = match sung {
                    Some(_) if !items[i].words.is_empty() => known(&items[i]),
                    Some((at, end)) => words(&items[i].text, at, end),
                    None => Vec::new(),
                };
                for w in sung {
                    let light = w.light(now + SOON);
                    let rest = if current == Some(i) { w.rest(now + SOON, since) } else { 0.0 };
                    if light.max(rest) > 0.0 {
                        let place = r.min + w.place(&g);
                        glow(ui.painter(), place, &w.text, size, light * fade, light.max(rest) * fade);
                    }
                    lit |= w.changes(now + SOON);
                }
                if can && response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    self.events.push(json!({"event": "click", "id": id, "value": i}));
                    clicked = true;
                }
            }
            let under = Rect::from_min_max(pos2(all.left(), all.top() + end), pos2(all.right() - 12.0, all.bottom()));
            if !below.is_empty() && ui.is_rect_visible(under) {
                self.items(&mut ui.new_child(UiBuilder::new().id_salt("below").max_rect(under).layout(Layout::top_down(Align::Min))), below);
            }
        });
        let there = shown.state.clamped_offset().y;
        if lit && moves {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
        if clicked {
            f.again(time, there);
        } else if timed && !f.on {
            let at = Rect::from_center_size(rect.center_top() + vec2(0.0, 18.0), vec2(130.0, 28.0));
            let mut over = ui.new_child(UiBuilder::new().id_salt("follow").max_rect(at).layout(Layout::centered_and_justified(egui::Direction::TopDown)));
            if button("auto scroll").icon(Icon::Down).kind(Kind::Normal).show(&mut over).clicked() {
                f.again(time, there);
                ui.ctx().request_repaint();
            }
        }
        ui.data_mut(|d| d.insert_temp(key, f));
    }

    fn grid(&mut self, ui: &mut Ui, id: &str, items: &[Entry], rows: usize) {
        const GAP: f32 = 14.0;
        let t = t();
        let width = ui.available_width();
        let count = (((width + GAP) / (148.0 + GAP)).floor() as usize).max(1);
        let side = ((width - GAP * (count - 1) as f32) / count as f32).floor();
        let most = if rows == 0 { items.len() } else { rows * count };
        for (row, entries) in items[..items.len().min(most)].chunks(count).enumerate() {
            let (line, _) = ui.allocate_exact_size(vec2(width, side + 46.0), Sense::hover());
            if !ui.is_rect_visible(line) {
                continue;
            }
            for (i, e) in entries.iter().enumerate() {
                let r = Rect::from_min_size(line.min + vec2(i as f32 * (side + GAP), 0.0), vec2(side, side + 42.0));
                let response = ui.interact(r, ui.scope_id().with((row, i)), Sense::click());
                response.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, e.on, &e.text));
                let picture = Rect::from_min_size(r.min, vec2(side, side));
                self.pictures.paint(ui, picture, &e.image);
                let hot = response.hovered();
                if hot {
                    ui.painter().rect_stroke(picture, t.radius * 0.6, egui::Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
                }
                let color = if e.on || hot { t.accent } else { t.ink };
                for (what, color, y, slides) in [(&e.text, color, 14.0, e.slide), (&e.note, t.muted, 32.0, false)] {
                    let place = Rect::from_center_size(pos2(picture.center().x, picture.bottom() + y), vec2(side, 18.0));
                    if slides {
                        slide(ui, response.id.with("slide"), what, regular(t.small), color, place);
                    } else {
                        let g = elided(ui, what, regular(t.small), color, side);
                        ui.painter().galley(pos2(r.left(), place.center().y - g.size().y / 2.0).round(), g, color);
                    }
                }
                if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    self.events.push(json!({"event": "click", "id": id, "value": e.id}));
                }
            }
        }
    }
}

/// How long a text rests before and after it slides by, in seconds, and how far it gets in one.
const REST: f64 = 0.5;
const SPEED: f64 = 40.0;

/// How far a text that is too long by `extra` has moved, and when it has to be drawn again.
/// Nothing while it rests, at the start and at the end.
fn slid(elapsed: f64, extra: f64) -> (Option<f32>, Option<f64>) {
    let travel = extra / SPEED;
    match elapsed {
        e if e < REST => (None, Some(REST - e)),
        e if e < REST + travel => (Some(((e - REST) * SPEED) as f32), Some(1.0 / 30.0)),
        e if e < REST + travel + 2.0 * REST => (Some(extra as f32), Some(REST + travel + 2.0 * REST - e)),
        _ => (None, None),
    }
}

/// A line of text that ends with "…" when it is too long, and then slides by once when the pointer comes to it.
fn slide(ui: &Ui, key: Id, what: &str, font: egui::FontId, color: egui::Color32, place: Rect) {
    let y = |g: &egui::Galley| (place.center().y - g.size().y / 2.0).round();
    let full = ui.painter().layout_no_wrap(what.to_owned(), font.clone(), color);
    let extra = f64::from(full.size().x - place.width());
    if extra > 0.0 && ui.rect_contains_pointer(place) {
        let now = ui.input(|i| i.time);
        let since = ui.data_mut(|d| d.get_temp_mut_or(key, (what.to_owned(), now)).clone());
        let since = if since.0 == what { since.1 } else { now };
        ui.data_mut(|d| d.insert_temp(key, (what.to_owned(), since)));
        let (moved, next) = slid(now - since, extra);
        if let Some(next) = next {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(next));
        }
        if let Some(by) = moved {
            let at = pos2(place.left() - by, y(&full));
            ui.painter().with_clip_rect(place.intersect(ui.clip_rect())).galley(at, full, color);
            return;
        }
    } else {
        ui.data_mut(|d| d.remove::<(String, f64)>(key));
    }
    let g = elided(ui, what, font, color, place.width());
    ui.painter().galley(pos2(place.left().round(), y(&g)), g, color);
}

/// The value of a slider that goes along with the time. It is drawn again when it has moved by a pixel.
fn moved(ui: &Ui, start: f64, width: f32, max: f32) -> f32 {
    let value = since(start).max(0.0);
    if value < f64::from(max) {
        let pixels = f64::from((width * ui.pixels_per_point()).max(1.0));
        ui.ctx().request_repaint_after(Duration::from_secs_f64((f64::from(max) / pixels).clamp(1.0 / 30.0, 1.0)));
    }
    (value as f32).min(max)
}

/// Returns the value when the user lets go.
fn slider(ui: &mut Ui, key: Id, name: &str, width: f32, value: f32, max: f32, count: u64) -> Option<f32> {
    let t = t();
    let (r, response) = ui.allocate_exact_size(vec2(width, 14.0), Sense::click_and_drag());
    let max = if max.is_finite() && max > 0.0 { max } else { 1.0 };
    // What the user chose stays until the extension answers.
    let held = ui.data(|d| d.get_temp::<(f32, u64)>(key));
    let moving = response.dragged() || response.clicked();
    let pointer = response.interact_pointer_pos().filter(|_| moving);
    let now = match (pointer, held) {
        (Some(p), _) => ((p.x - r.left()) / r.width()).clamp(0.0, 1.0) * max,
        (_, Some((held, at))) if at == count || response.drag_stopped() => held,
        _ => value.clamp(0.0, max),
    };
    let done = response.clicked() || response.drag_stopped();
    if moving || done {
        ui.data_mut(|d| d.insert_temp(key, (now, count)));
    }
    response.widget_info(|| WidgetInfo::slider(true, now.into(), name));
    let hot = response.hovered() || response.dragged();
    let line = Rect::from_center_size(r.center(), vec2(r.width(), 3.0));
    let x = r.left() + r.width() * now / max;
    ui.painter().rect_filled(line, 1.5, t.muted.gamma_multiply(0.3));
    ui.painter().rect_filled(Rect::from_min_max(line.min, pos2(x, line.bottom())), 1.5, t.accent);
    if hot {
        ui.painter().circle_filled(pos2(x, r.center().y), 5.0, t.accent);
    }
    response.on_hover_cursor(CursorIcon::PointingHand);
    done.then_some(now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_beat_comes_at_once_and_goes_slowly() {
        // Two quiet seconds, one loud moment, and quiet again.
        let all: Vec<u8> = (0..80).flat_map(|i| [if i == 40 { 120 } else { 20 }; Heard::BANDS]).collect();
        let beat = |time: f64| Heard::at(&all, time).unwrap().beat;
        assert!(beat(1.5) < 0.05 && beat(2.0) > 0.9);
        assert!(beat(2.1) < beat(2.0) && beat(2.1) > beat(2.3) && beat(3.0) < 0.05, "{} {} {}", beat(2.1), beat(2.3), beat(3.0));
        assert!((Heard::at(&all, 2.0).unwrap().bands[5] - 120.0 / 255.0).abs() < 0.01);
        assert!(Heard::at(&all, 9.0).is_none() && Heard::at(&[], 0.0).is_none());
    }

    #[test]
    fn words_share_the_time_of_their_line() {
        let all = words("I am  the bad guy", 10.0, 11.0);
        assert_eq!(all.iter().map(|w| (w.first, w.text.as_str())).collect::<Vec<_>>(), [(0, "I"), (2, "am"), (6, "the"), (10, "bad"), (14, "guy")]);
        assert!(all[0].at == 10.0 && (all[4].end - 11.0).abs() < 1e-9 && all.windows(2).all(|w| w[0].end == w[1].at));
        let (middle, later) = ((all[2].at + all[2].end) / 2.0, all[2].end + Word::DOWN);
        assert!(all[2].light(middle) > 0.5 && all[2].light(all[2].at) == 0.0 && all[2].light(later) < 1e-6);
        assert!(words("slow", 0.0, 60.0)[0].end < 1.0, "the pause behind a line is not sung");
        assert_eq!(words("夜に the", 0.0, 1.0).iter().map(|w| w.text.as_str()).collect::<Vec<_>>(), ["夜", "に", "the"]);
        assert!(words("", 0.0, 1.0).is_empty());
    }

    #[test]
    fn a_word_in_the_next_row_is_lit_there() {
        let ctx = egui::Context::default();
        let mut shown = ctx.run_ui(Default::default(), |ui| {
            let g = ui.painter().layout("mad tight seduce".into(), egui::FontId::monospace(20.0), egui::Color32::WHITE, 130.0);
            assert_eq!(g.rows.len(), 2);
            let places: Vec<_> = words("mad tight seduce", 0.0, 1.0).iter().map(|w| w.place(&g)).collect();
            assert!(places[0] == egui::Vec2::ZERO && places[1].y == 0.0 && places[1].x > 0.0);
            assert!(places[2].x == 0.0 && places[2].y > 10.0, "{places:?}");
        });
        shown.textures_delta.clear();
    }

    #[test]
    fn a_word_that_is_over_is_darker_than_before() {
        let word = Word { first: 0, text: "now".into(), at: 10.0, end: 10.5 };
        let shown = |now: f64| word.light(now).max(word.rest(now, now - 8.0));
        let (before, sung, after) = (shown(9.0), shown(10.3), shown(12.0));
        assert!(sung > before && before > after && after > 0.0, "{before} {sung} {after}");
    }

    #[test]
    fn words_with_times_are_found_in_their_line() {
        let word = |at: f64, text: &str| Timed { at: Some(at), end: Some(at + 0.5), text: text.into(), ..Default::default() };
        let words = vec![word(1.0, "é "), word(2.0, "no"), word(3.0, "thing"), word(4.0, "else"), word(5.0, " "), word(6.0, "no")];
        let line = Timed { at: Some(1.0), end: Some(7.0), text: "é nothing, no".into(), words };
        assert_eq!(known(&line).iter().map(|w| (w.first, w.text.as_str(), w.at)).collect::<Vec<_>>(), [(0, "é", 1.0), (2, "no", 2.0), (4, "thing", 3.0), (11, "no", 6.0)]);
    }

    #[test]
    fn a_long_text_slides_by_once() {
        assert_eq!(slid(0.25, 80.0), (None, Some(0.25)));
        assert_eq!(slid(1.5, 80.0), (Some(40.0), Some(1.0 / 30.0)));
        assert_eq!(slid(3.0, 80.0), (Some(80.0), Some(0.5)));
        assert_eq!(slid(3.5, 80.0), (None, None));
    }
}
