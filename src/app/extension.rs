//! Extensions in the window: their icons, panels and commands, and the page that turns them on.

use super::rail::{Side, dot, head, note, rail_button};
use super::view::{divider, heading};
use super::App;
use crate::extensions::{Drawing, Entry, Extension, Item, Own, Place, Running, Style};
use crate::theme::{bold, regular, t};
use crate::ui::{Icon, Kind, button, draw, elided, icon_button, input, panel, text};
use eframe::egui::{
    self, Align, CursorIcon, Frame, Id, Label, Layout, Margin, Painter, Panel, Rect, RichText, ScrollArea, Sense, Ui, UiBuilder, WidgetInfo, pos2, vec2,
};
use serde_json::{Value, json};
use std::collections::HashMap;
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
        let mut open = None;
        for (id, r) in &self.running {
            let mut s = r.shown.lock().unwrap();
            insert += &std::mem::take(&mut s.insert);
            said = s.say.take().or(said);
            if std::mem::take(&mut s.open) && r.extension.page {
                open = Some(id.clone());
            }
        }
        if open.is_some() {
            self.view.page_of = open;
            self.view.settings = None;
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
            let on = if e.page { self.page_open() == Some(&e.id) } else { !self.side_hidden() && self.view.side == side };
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
            let response = rail_button(ui, r, &|p, r, c| paint(&e.icon, p, r.shrink(2.0), c), &e.name, self.page_open() == Some(&e.id));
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
        self.view.panel_shown = Some(id.to_owned());
        ui.spacing_mut().item_spacing.y = 0.0;
        if self.extension_trouble(ui, id) {
            return;
        }
        let Some(r) = self.running.get(id) else { return };
        let (items, count) = {
            let s = r.shown.lock().unwrap();
            (s.items.clone(), s.count)
        };
        let mut pen = Pen { key: Id::unique(("extension", id)), count, events: Vec::new(), pictures: &mut self.view.pictures, row: false };
        ScrollArea::vertical().id_salt(("extension", id)).auto_shrink(false).show(ui, |ui| {
            Frame::new().inner_margin(Margin { left: 19, right: 14, top: 0, bottom: 12 }).show(ui, |ui| pen.items(ui, &items));
        });
        for e in pen.events {
            r.tell(e);
        }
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
        let id = self.view.page_of.as_deref().filter(|_| self.view.settings.is_none() && self.view.setup.is_none())?;
        self.turned_on().any(|e| e.page && e.id == id).then_some(id)
    }

    /// Opens the page, or closes it when it is open.
    fn toggle_page(&mut self, id: &str) {
        let open = self.page_open() == Some(id);
        self.view.page_of = (!open).then(|| id.to_owned());
        self.view.settings = None;
        self.view.focus_input = open;
    }

    /// An extension in place of the conversation: its parts at the left, in the middle, and below.
    pub fn extension_page(&mut self, ui: &mut Ui, id: &str) {
        self.view.panel_shown = Some(id.to_owned());
        ui.add_space(0.0);
        if self.running.get(id).is_none_or(|r| r.shown.lock().unwrap().count == 0 || r.shown.lock().unwrap().ended.is_some()) {
            ui.add_space(20.0);
            self.extension_trouble(ui, id);
            return;
        }
        let Some(r) = self.running.get(id) else { return };
        let (items, side, bar, view, count, problem) = {
            let s = r.shown.lock().unwrap();
            (s.items.clone(), s.side.clone(), s.bar.clone(), s.view.clone(), s.count, s.problem.clone())
        };
        let t = t();
        let line = egui::Stroke::new(1.0, t.line);
        let mut pen = Pen { key: Id::unique(("extension", id)), count, events: Vec::new(), pictures: &mut self.view.pictures, row: false };
        if !bar.is_empty() {
            let frame = Frame::new().inner_margin(Margin::symmetric(20, 12));
            let r = Panel::bottom("extension_bar").resizable(false).show_separator_line(false).frame(frame).show(ui, |ui| pen.items(ui, &bar));
            ui.painter().hline(r.response.rect.x_range(), r.response.rect.top(), line);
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
            ScrollArea::vertical().id_salt(("extension_page", id, view)).auto_shrink(false).show(ui, |ui| {
                Frame::new().inner_margin(Margin { left: 24, right: 24, top: 14, bottom: 20 }).show(ui, |ui| pen.items(ui, &items));
            });
        });
        for e in pen.events {
            r.tell(e);
        }
    }

    /// Small controls of the extensions, below the conversation.
    /// The docks below the list at the side, or with a width, below the message box.
    pub fn docks(&mut self, ui: &mut Ui, width: Option<f32>) {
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
            let mut pen = Pen { key: Id::unique(("dock", id)), count, events: Vec::new(), pictures: &mut self.view.pictures, row: false };
            Panel::bottom(Id::unique(("dock panel", id))).resizable(false).show_separator_line(false).frame(frame).show(ui, |ui| match width {
                Some(width) => super::view::centered(ui, width, |ui| pen.items(ui, &dock)),
                None => {
                    ui.painter().hline(ui.max_rect().x_range(), ui.max_rect().top() - 12.0, egui::Stroke::new(1.0, t().line));
                    pen.items(ui, &dock);
                }
            });
            for e in pen.events {
                r.tell(e);
            }
        }
    }

    pub fn extension_settings(&mut self, ui: &mut Ui) {
        self.watch_own(ui);
        let t = t();
        heading(ui, "extensions");
        text(ui, "an extension adds an icon with a panel or a page of its own, and commands for the message box", t.small, t.muted);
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
                    facts.push(format!("runs {}", e.run.join(" ")));
                    text(ui, facts.join("  "), t.small, t.muted);
                    if let Some(why) = ended {
                        text(ui, why, t.small, t.error);
                    }
                });
            });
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
        let mut pen = Pen { key: Id::unique(("extension settings", id)), count, events: Vec::new(), pictures: &mut self.view.pictures, row: false };
        pen.items(ui, &items);
        for e in pen.events {
            r.tell(e);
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

/// The pictures that extensions show. Their files are read in another thread.
#[derive(Default)]
pub struct Pictures {
    all: HashMap<String, (Option<egui::TextureHandle>, u64)>,
    wanted: Vec<(String, String, u32)>,
    frame: u64,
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

    fn paint(&mut self, ui: &Ui, r: Rect, file: &str) {
        let t = t();
        if !ui.is_rect_visible(r) {
            return;
        }
        ui.painter().rect_filled(r, t.radius * 0.6, t.surface);
        if file.is_empty() {
            return;
        }
        let side = if r.width() > 60.0 { 320 } else { 96 };
        let key = format!("{side} {file}");
        match self.all.get_mut(&key) {
            Some((texture, used)) => {
                *used = self.frame;
                if let Some(texture) = texture {
                    // The middle of it, as a square.
                    let [w, h] = texture.resolution().map(|n| n as f32);
                    let part = vec2((h / w).min(1.0), (w / h).min(1.0));
                    let shape = egui::epaint::RectShape::filled(r, t.radius * 0.6, egui::Color32::WHITE);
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

/// Draws the parts of a panel, and keeps what the user does with them.
struct Pen<'a> {
    key: Id,
    count: u64,
    events: Vec<Value>,
    pictures: &'a mut Pictures,
    /// Whether the parts are next to each other.
    row: bool,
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
            Item::Image { file, size, id } => {
                let sense = if id.is_empty() { Sense::hover() } else { Sense::click() };
                let (r, response) = ui.allocate_exact_size(egui::Vec2::splat(size.clamp(8.0, 400.0)), sense);
                self.pictures.paint(ui, r, file);
                if !id.is_empty() {
                    response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, id));
                    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        self.click(id);
                    }
                }
            }
            Item::Button { id, text, icon, enabled, on } => {
                let icon = Icon::named(icon);
                let b = match icon {
                    Some(icon) if text.is_empty() => icon_button(icon, id),
                    _ => button(if text.is_empty() { id } else { text }).kind(Kind::Small),
                };
                let b = if let Some(icon) = icon { b.icon(icon) } else { b };
                let b = if *on { b.kind(Kind::On) } else { b };
                if b.enabled(*enabled).show(ui).clicked() {
                    self.click(id);
                }
            }
            Item::Row { items, align } => {
                // How wide it was in the last frame.
                let key = ui.scope_id().with("row");
                let was = ui.data(|d| d.get_temp::<f32>(key));
                let free = (ui.available_width() - was.unwrap_or(0.0)).max(0.0);
                let before = std::mem::replace(&mut self.row, true);
                let now = ui.horizontal(|ui| {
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
                if *align != Place::Start && was.is_none_or(|w| (w - now.inner).abs() > 0.5) {
                    ui.data_mut(|d| d.insert_temp(key, now.inner));
                    ui.ctx().request_repaint();
                }
            }
            Item::Columns { columns, widths } => self.columns(ui, columns, widths),
            Item::Slider { id, value, max, from, to } => {
                let height = t.label + 2.0;
                let name = |s: &str| elided(ui, s, regular(t.label), t.muted, ui.available_width() / 3.0);
                let (from, to) = (name(from), name(to));
                ui.allocate_ui_with_layout(vec2(ui.available_width(), height.max(14.0)), Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let end = if to.is_empty() { 0.0 } else { to.size().x + 8.0 };
                    let text = |ui: &mut Ui, g: std::sync::Arc<egui::Galley>| {
                        if !g.is_empty() {
                            let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
                            ui.painter().galley(r.min, g, t.muted);
                        }
                    };
                    text(ui, from);
                    let width = (ui.available_width() - end).max(20.0);
                    if let Some(value) = slider(ui, self.key.with(id), id, width, *value, *max, self.count) {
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
                    for (i, e) in items.iter().enumerate() {
                        ui.push_id(i, |ui| self.entry(ui, id, e, tall));
                    }
                });
            }
            Item::Grid { id, items, rows } => self.grid(ui, id, items, *rows),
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
            Some(Item::Image { size, .. }) if widths.get(i) == Some(&0.0) => size.clamp(8.0, 400.0),
            _ => 0.0,
        };
        // Without much room, the others go below each other.
        if ui.available_width() < 260.0 && (0..columns.len()).all(|i| fixed(i) == 0.0) {
            for (i, items) in columns.iter().enumerate() {
                ui.push_id(i, |ui| self.items(ui, items));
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

    /// A line of a list.
    fn entry(&mut self, ui: &mut Ui, list: &str, e: &Entry, tall: bool) {
        let t = t();
        let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), if tall { 48.0 } else { 26.0 }), Sense::click());
        response.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, e.on, &e.text));
        if !ui.is_rect_visible(r) {
            return;
        }
        let hot = ui.rect_contains_pointer(r);
        if hot || e.on {
            ui.painter().rect_filled(r.expand2(vec2(6.0, 0.0)), t.radius * 0.6, t.surface);
        }
        let mut left = r.left();
        if tall {
            self.pictures.paint(ui, Rect::from_center_size(pos2(left + 18.0, r.center().y), vec2(36.0, 36.0)), &e.image);
            left += 48.0;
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
        let room = end - left - notes - actions.len() as f32 * 28.0;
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
    ui.painter().rect_filled(line, 1.5, t.line);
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
    fn a_long_text_slides_by_once() {
        assert_eq!(slid(0.25, 80.0), (None, Some(0.25)));
        assert_eq!(slid(1.5, 80.0), (Some(40.0), Some(1.0 / 30.0)));
        assert_eq!(slid(3.0, 80.0), (Some(80.0), Some(0.5)));
        assert_eq!(slid(3.5, 80.0), (None, None));
    }
}
