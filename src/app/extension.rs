//! Extensions in the window: their icons, panels and commands, and the page that turns them on.

use super::rail::{Side, dot, head, note, rail_button};
use super::view::{divider, heading};
use super::App;
use crate::extensions::{Drawing, Entry, Extension, Item, Own, Running, Style};
use crate::theme::{bold, regular, t};
use crate::ui::{Icon, Kind, button, draw, elided, icon_button, input, panel, text};
use eframe::egui::{
    self, Align, CursorIcon, Frame, Id, Label, Layout, Margin, Painter, Rect, RichText, ScrollArea, Sense, Ui, WidgetInfo, pos2, vec2,
};
use serde_json::{Value, json};
use std::time::Instant;

pub fn paint(icon: &Drawing, painter: &Painter, rect: Rect, color: egui::Color32) {
    if icon.is_empty() {
        return Icon::Piece.paint(painter, rect, color);
    }
    draw(icon.iter().map(Vec::as_slice), painter, rect, color);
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
        if let Some(r) = self.running.remove(id) {
            r.end();
        }
        // The next one has to hear that its panel is open.
        self.view.panel_told.take_if(|open| open == id);
    }

    pub fn turned_on(&self) -> impl Iterator<Item = &Extension> {
        self.extensions.all.iter().filter(|e| self.config.extensions.contains(&e.id))
    }

    /// Takes what the extensions have said to the user.
    pub fn hear_extensions(&mut self) {
        let (mut insert, mut said) = (String::new(), None);
        for r in self.running.values() {
            let mut s = r.shown.lock().unwrap();
            insert += &std::mem::take(&mut s.insert);
            said = s.say.take().or(said);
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
        let now = self.view.panel_shown.take();
        if now == self.view.panel_told {
            return;
        }
        let tell = |id: &Option<String>, event: &str| {
            if let Some(r) = id.as_ref().and_then(|id| self.running.get(id)) {
                r.tell(json!({"event": event}));
            }
        };
        tell(&self.view.panel_told, "close");
        tell(&now, "open");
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
            let on = !self.config.side_closed && self.view.side == side;
            let clicked = rail_button(ui, r, &|p, r, c| paint(&e.icon, p, r, c), &e.name, on).clicked();
            if self.is_marked(&e.id) {
                dot(ui, r);
            }
            if clicked {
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
            let response = rail_button(ui, r, &|p, r, c| paint(&e.icon, p, r.shrink(2.0), c), &e.name, false);
            if self.is_marked(&e.id) {
                dot(ui, r);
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
        self.view.panel_shown = Some(id.to_owned());
        let Some(r) = self.running.get(id) else { return };
        let (items, count, ended, problem) = {
            let s = r.shown.lock().unwrap();
            (s.items.clone(), s.count, s.ended.clone(), s.problem.clone())
        };
        ui.spacing_mut().item_spacing.y = 0.0;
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
            return;
        }
        if let Some(why) = problem {
            note(ui, &why, t().warning);
        }
        if count == 0 {
            return note(ui, "starting…", t().muted);
        }
        let mut events = Vec::new();
        ScrollArea::vertical().id_salt(("extension", id)).auto_shrink(false).show(ui, |ui| {
            Frame::new().inner_margin(Margin { left: 19, right: 14, top: 0, bottom: 12 }).show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for i in items.iter() {
                    item(ui, Id::unique(("extension", id)), i, count, &mut events);
                }
            });
        });
        for e in events {
            r.tell(e);
        }
    }

    pub fn extension_settings(&mut self, ui: &mut Ui) {
        self.watch_own(ui);
        let t = t();
        heading(ui, "extensions");
        text(ui, "an extension adds an icon with a panel, and commands for the message box", t.small, t.muted);
        text(
            ui,
            "it is a program that can do everything you can do, such as read your files and use the internet. huli tells it \
             nothing about your chats. turn on only what you trust",
            t.small,
            t.warning,
        );
        ui.add_space(8.0);
        let mut change = None;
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
                    facts.push(if e.built_in { "comes with huli".into() } else { format!("runs {}", e.run.join(" ")) });
                    text(ui, facts.join("  "), t.small, t.muted);
                    if let Some(why) = ended {
                        text(ui, why, t.small, t.error);
                    }
                });
            });
            ui.add_space(12.0);
        }
        ui.spacing_mut().item_spacing.y = 6.0;
        for (name, why) in &self.extensions.broken {
            text(ui, format!("{name} can't be used: {why}"), t.small, t.warning);
        }
        divider(ui);
        text(ui, "your own ones belong here, each in a folder with an extension.json:", t.small, t.muted);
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

/// Draws a part of the panel, and adds what the user did with it.
fn item(ui: &mut Ui, key: Id, i: &Item, count: u64, events: &mut Vec<Value>) {
    let t = t();
    match i {
        Item::Text { text: what, style } => {
            let (font, color) = match style {
                Style::Title => (bold(t.text), t.ink),
                Style::Normal => (regular(t.text), t.ink),
                Style::Dim => (regular(t.small), t.muted),
                Style::Error => (regular(t.small), t.error),
            };
            ui.add(Label::new(RichText::new(what).font(font).color(color)).wrap());
        }
        Item::Button { id, text, icon, enabled } => {
            let icon = Icon::named(icon);
            let b = match icon {
                Some(icon) if text.is_empty() => icon_button(icon, id).kind(Kind::Small),
                _ => button(if text.is_empty() { id } else { text }).kind(Kind::Small),
            };
            let b = if let Some(icon) = icon { b.icon(icon) } else { b };
            if b.enabled(*enabled).show(ui).clicked() {
                events.push(json!({"event": "click", "id": id}));
            }
        }
        Item::Row { items } => {
            ui.horizontal(|ui| items.iter().for_each(|i| item(ui, key, i, count, events)));
        }
        Item::Slider { id, value, max, from, to } => {
            if let Some(value) = slider(ui, key.with(id), id, *value, *max, count) {
                events.push(json!({"event": "change", "id": id, "value": value}));
            }
            if !from.is_empty() || !to.is_empty() {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), t.label + 2.0), Sense::hover());
                let from = elided(ui, from, regular(t.label), t.muted, r.width() / 2.0);
                let to = elided(ui, to, regular(t.label), t.muted, r.width() / 2.0);
                let right = pos2(r.right() - to.size().x, r.top() - 4.0);
                ui.painter().galley(r.min - vec2(0.0, 4.0), from, t.muted);
                ui.painter().galley(right, to, t.muted);
            }
        }
        Item::Input { id, hint } => {
            let key = key.with(id);
            let mut value = ui.data(|d| d.get_temp::<String>(key)).unwrap_or_default();
            let r = input(ui, &mut value, hint, ui.available_width());
            if r.changed() {
                events.push(json!({"event": "change", "id": id, "value": value}));
            }
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                events.push(json!({"event": "submit", "id": id, "value": value}));
            }
            ui.data_mut(|d| d.insert_temp(key, value));
        }
        Item::List { id, items } => {
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for e in items {
                    if entry(ui, e).clicked() {
                        events.push(json!({"event": "click", "id": id, "value": e.id}));
                    }
                }
            });
        }
        Item::Line => {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
            ui.painter().hline(r.x_range(), r.center().y, egui::Stroke::new(1.0, t.line));
        }
    }
}

/// Returns the value when the user lets go.
fn slider(ui: &mut Ui, key: Id, name: &str, value: f32, max: f32, count: u64) -> Option<f32> {
    let t = t();
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 14.0), Sense::click_and_drag());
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
    ui.painter().rect_filled(line, 1.5, t.line);
    ui.painter().rect_filled(Rect::from_min_max(line.min, pos2(x, line.bottom())), 1.5, t.accent);
    if hot {
        ui.painter().circle_filled(pos2(x, r.center().y), 5.0, t.accent);
    }
    response.on_hover_cursor(CursorIcon::PointingHand);
    done.then_some(now)
}

/// A line of a list.
fn entry(ui: &mut Ui, e: &Entry) -> egui::Response {
    let t = t();
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, e.on, &e.text));
    if ui.is_rect_visible(r) {
        let hot = response.hovered();
        if hot {
            ui.painter().rect_filled(r.expand2(vec2(6.0, 0.0)), t.radius * 0.6, t.surface);
        }
        let note = elided(ui, &e.note, regular(t.small), t.muted, r.width() * 0.4);
        let room = r.width() - if e.note.is_empty() { 0.0 } else { note.size().x + 10.0 };
        let color = if e.on { t.accent } else if hot { t.ink } else { t.muted };
        let name = elided(ui, &e.text, regular(t.small), color, room);
        let y = |g: &egui::Galley| r.center().y - g.size().y / 2.0;
        ui.painter().galley(pos2(r.right() - note.size().x, y(&note)).round(), note, t.muted);
        ui.painter().galley(pos2(r.left(), y(&name)).round(), name, color);
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}
