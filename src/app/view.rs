//! Drawing the window.

use super::commands::about;
use super::{App, Mode};
use crate::markdown::{self, Block};
use crate::server::State;
use crate::store::{Config, Message, Messages, Preset, Role, Sidebar, Status, Thinking, Width};
use crate::theme::{bold, regular, t};
use crate::ui::{Icon, Kind, button, choices, elided, fox, icon_button, input, panel, text};
use chrono::{Local, TimeZone};
use eframe::egui::{
    self, Align, Color32, CursorIcon, Frame, Id, Key, Label, Layout, Margin, Modifiers, Panel, Rect, RichText,
    ScrollArea, Sense, Stroke, Ui, WidgetInfo, pos2, vec2,
};
use std::collections::HashMap;

pub struct ViewState {
    pub mode: Mode,
    search: String,
    rename: Option<(String, String)>,
    /// The chat whose delete button was pressed once.
    confirm: Option<String>,
    pub settings: Option<Config>,
    /// The marked line of the command list, and the text it belongs to.
    marked: (usize, String),
    mark_moved: bool,
    /// The text for which the command list was closed with Esc.
    pub dismissed: Option<String>,
    pub cursor_to_end: bool,
    /// Put the cursor back into the message box on the next frame.
    pub focus_input: bool,
    /// Scroll to the end on the next frame.
    pub follow: bool,
    /// Measured messages of the open chat: width and height by index.
    heights: Vec<(f32, f32)>,
    /// Parsed replies of the open chat, with the text length they were made from.
    parsed: HashMap<usize, (usize, Vec<Block>)>,
    thinking_open: HashMap<usize, bool>,
}

impl Default for ViewState {
    fn default() -> Self {
        Self {
            mode: Mode::Chat,
            search: String::new(),
            rename: None,
            confirm: None,
            settings: None,
            marked: Default::default(),
            mark_moved: false,
            dismissed: None,
            cursor_to_end: false,
            focus_input: true,
            follow: false,
            heights: Vec::new(),
            parsed: HashMap::new(),
            thinking_open: HashMap::new(),
        }
    }
}

impl ViewState {
    /// Another chat was opened.
    pub fn opened(&mut self) {
        self.heights.clear();
        self.parsed.clear();
        self.thinking_open.clear();
        self.settings = None;
        self.confirm = None;
        self.focus_input = true;
        self.follow = true;
    }
}

fn count(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        _ => format!("{:.1}k", n as f64 / 1000.0),
    }
}

fn duration(ms: u64) -> String {
    match ms {
        0..1000 => format!("{ms} ms"),
        _ => format!("{:.1} s", ms as f64 / 1000.0),
    }
}

/// The heading a chat is listed under.
fn day(updated: i64) -> &'static str {
    let today = Local::now().date_naive();
    let date = Local.timestamp_opt(updated, 0).single().map_or(today, |d| d.date_naive());
    match (today - date).num_days() {
        ..=0 => "today",
        1 => "yesterday",
        2..=7 => "last 7 days",
        _ => "older",
    }
}

impl App {
    pub fn draw(&mut self, ui: &mut Ui) {
        let t = t();
        let focused = ui.input(|i| i.focused);
        self.set_polling(focused);
        let zoom = self.config.layout.size.clamp(50, 300) as f32 / 100.0;
        if ui.ctx().zoom_factor() != zoom {
            ui.ctx().set_zoom_factor(zoom);
        }
        let (new, side, escape) = ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::CTRL, Key::N),
                i.consume_key(Modifiers::CTRL, Key::B),
                i.key_pressed(Key::Escape),
            )
        });
        if new {
            self.view.mode = Mode::Chat;
            self.open(None);
        }
        if side {
            self.toggle_sidebar();
        }
        if escape && !self.commands().is_empty() && self.view.settings.is_none() {
            self.view.dismissed = self.drafts.get(&self.current).cloned();
            self.view.focus_input = true;
        } else if escape && self.view.rename.take().is_none() && self.view.settings.take().is_none() {
            self.stop();
        }

        let layout = self.config.layout.clone();
        let fixed = |p: Panel, size| {
            let frame = Frame::new().fill(t.bg);
            p.exact_size(size).resizable(false).show_separator_line(false).frame(frame)
        };
        let side = match layout.sidebar {
            Sidebar::Left => Some(Panel::left("side")),
            Sidebar::Right => Some(Panel::right("side")),
            Sidebar::Hidden => None,
        };
        if let Some(p) = side {
            fixed(p, t.sidebar).show(ui, |ui| self.sidebar(ui));
        }
        if layout.status != Status::Hidden {
            fixed(Panel::bottom("status"), 26.0).show(ui, |ui| self.status_bar(ui));
        }
        fixed(Panel::top("top"), 44.0).show(ui, |ui| self.top_bar(ui));
        if self.view.mode == Mode::Chat && self.view.settings.is_none() {
            Panel::bottom("composer")
                .resizable(false)
                .show_separator_line(false)
                .frame(Frame::new().fill(t.bg).inner_margin(Margin { left: 0, right: 0, top: 6, bottom: 12 }))
                .show(ui, |ui| self.composer(ui));
        }
        egui::CentralPanel::default().frame(Frame::new().fill(t.bg)).show(ui, |ui| {
            if self.view.settings.is_some() {
                self.settings(ui);
            } else if self.view.mode == Mode::Code {
                welcome(ui, "code", "Code mode is not available yet.");
            } else if self.current_chat().is_some_and(|c| !c.messages.is_empty()) {
                self.conversation(ui);
            } else {
                welcome(ui, "start a chat", "Nothing you type leaves this computer.");
            }
        });
    }

    /// The width of the text column.
    fn column(&self) -> f32 {
        t().column * [0.8, 1.0, 1.4][self.config.layout.width as usize]
    }

    fn toggle_sidebar(&mut self) {
        let mut config = self.config.clone();
        config.layout.sidebar = match config.layout.sidebar {
            Sidebar::Hidden => Sidebar::Left,
            _ => Sidebar::Hidden,
        };
        self.set_config(config);
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        let t = t();
        let edge = ui.max_rect();
        let x = if self.config.layout.sidebar == Sidebar::Right { edge.left() + 0.5 } else { edge.right() - 0.5 };
        ui.painter().vline(x, edge.y_range(), Stroke::new(1.0, t.line));
        ui.spacing_mut().item_spacing.y = 0.0;
        let width = t.sidebar - 20.0;
        Panel::bottom("side_foot")
            .exact_size(42.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().inner_margin(Margin { left: 10, right: 0, top: 4, bottom: 0 }))
            .show(ui, |ui| {
                if button("settings").icon(Icon::Sliders).kind(Kind::Row).width(width).show(ui).clicked() {
                    self.view.settings = match self.view.settings {
                        Some(_) => None,
                        None => Some(self.config.clone()),
                    };
                }
            });
        Frame::new().inner_margin(Margin { left: 10, right: 0, top: 0, bottom: 0 }).show(ui, |ui| {
            ui.set_width(width);
            ui.add_space(10.0);
            ui.allocate_ui_with_layout(vec2(width, 24.0), Layout::left_to_right(Align::Center), |ui| {
                ui.set_min_height(24.0);
                ui.add_space(9.0);
                ui.spacing_mut().item_spacing.x = 8.0;
                let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                fox(ui.painter(), r);
                ui.add(Label::new(RichText::new("huli").font(bold(t.text)).color(t.ink)).selectable(false));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.mode_switch(ui));
            });
            ui.add_space(16.0);
            let new = button("new chat").icon(Icon::Plus).kind(Kind::Row).width(width);
            if new.enabled(self.view.mode == Mode::Chat).show(ui).clicked() {
                self.open(None);
            }
            ui.add_space(4.0);
            input(ui, &mut self.view.search, "search", width);
            ui.add_space(4.0);
        });
        self.chat_list(ui);
    }

    /// Drawn from the right.
    fn mode_switch(&mut self, ui: &mut Ui) {
        let t = t();
        ui.spacing_mut().item_spacing.x = 12.0;
        for (mode, name) in [(Mode::Code, "code"), (Mode::Chat, "chat")] {
            let on = self.view.mode == mode;
            let galley = elided(ui, name, regular(t.text), Color32::PLACEHOLDER, f32::INFINITY);
            let (r, response) = ui.allocate_exact_size(galley.size() + vec2(0.0, 8.0), Sense::click());
            response.widget_info(|| WidgetInfo::selected(egui::Role::Tab, true, on, name));
            let response = response.on_hover_cursor(CursorIcon::PointingHand);
            let color = if on || response.hovered() { t.ink } else { t.muted };
            ui.painter().galley(r.min + vec2(0.0, 4.0), galley, color);
            if on {
                ui.painter().hline(r.x_range(), r.bottom(), Stroke::new(1.0, t.ink));
            }
            if response.clicked() && !on {
                self.view.mode = mode;
                self.view.settings = None;
                self.view.focus_input = true;
            }
        }
    }

    fn chat_list(&mut self, ui: &mut Ui) {
        let t = t();
        let find = self.view.search.trim().to_lowercase();
        let rows: Vec<(String, String, i64)> = match self.view.mode {
            Mode::Code => Vec::new(),
            Mode::Chat => self
                .chats
                .iter()
                .filter(|c| find.is_empty() || c.title.to_lowercase().contains(&find))
                .map(|c| (c.id.clone(), c.title.clone(), c.updated))
                .collect(),
        };
        if rows.is_empty() {
            let note = match (self.view.mode, find.is_empty()) {
                (Mode::Code, _) => "no sessions yet",
                (_, true) => "no chats yet",
                _ => "nothing found",
            };
            Frame::new().inner_margin(Margin { left: 19, right: 12, top: 12, bottom: 0 }).show(ui, |ui| {
                text(ui, note, t.small, t.muted);
            });
            return;
        }
        ScrollArea::vertical().id_salt("chats").auto_shrink(false).show(ui, |ui| {
            let mut heading = "";
            for (id, title, updated) in rows {
                if day(updated) != heading {
                    heading = day(updated);
                    let (r, _) = ui.allocate_exact_size(vec2(t.sidebar - 1.0, 33.0), Sense::hover());
                    let at = pos2(r.left() + 19.0, r.bottom() - 4.0);
                    ui.painter().text(at, egui::Align2::LEFT_BOTTOM, heading, regular(t.label), t.muted);
                }
                self.chat_row(ui, &id, &title);
            }
            ui.add_space(8.0);
        });
    }

    fn chat_row(&mut self, ui: &mut Ui, id: &str, title: &str) {
        let t = t();
        if let Some((_, name)) = self.view.rename.as_mut().filter(|(r, _)| r == id) {
            let r = ui.horizontal(|ui| {
                ui.add_space(10.0);
                input(ui, name, "name", t.sidebar - 21.0)
            });
            let r = r.inner;
            if r.lost_focus() {
                let (_, name) = self.view.rename.take().unwrap_or_default();
                if ui.input(|i| i.key_pressed(Key::Enter)) && !name.trim().is_empty() {
                    self.rename(id, &name);
                }
            } else {
                r.request_focus();
            }
            return;
        }
        let (row, _) = ui.allocate_exact_size(vec2(t.sidebar - 1.0, 31.0), Sense::hover());
        let row = row.shrink2(vec2(10.0, 0.5));
        if !ui.is_rect_visible(row) {
            return;
        }
        let response = ui.interact(row, Id::unique(("chat", id)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, title));
        let on = self.current.as_deref() == Some(id);
        let hot = ui.rect_contains_pointer(row);
        if on || hot {
            ui.painter().rect_filled(row, 0.0, t.surface);
        }
        let confirm = self.view.confirm.as_deref() == Some(id);
        let state = match (self.is_active(id), self.is_waiting(id)) {
            (true, _) => "…",
            (_, true) => "waiting",
            _ => "",
        };
        let buttons = if confirm { 108.0 } else if hot { 52.0 } else { state.chars().count() as f32 * 7.5 };
        let color = if on || hot { t.ink } else { t.muted };
        let galley = elided(ui, title, regular(t.text), color, row.width() - 16.0 - buttons);
        ui.painter().galley(pos2(row.left() + 9.0, row.center().y - galley.size().y / 2.0).round(), galley, color);
        let mut side = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("row", id))
                .max_rect(row.shrink2(vec2(3.0, 0.0)))
                .layout(Layout::right_to_left(Align::Center)),
        );
        side.spacing_mut().item_spacing.x = 2.0;
        if confirm {
            if button("keep").kind(Kind::Quiet).show(&mut side).clicked() {
                self.view.confirm = None;
            }
            if button("delete").kind(Kind::Small).show(&mut side).clicked() {
                self.view.confirm = None;
                self.delete(id);
            }
        } else if hot {
            if icon_button(Icon::Trash, "delete chat").show(&mut side).clicked() {
                self.view.confirm = Some(id.to_owned());
            }
            if icon_button(Icon::Edit, "rename chat").show(&mut side).clicked() {
                self.view.rename = Some((id.to_owned(), title.to_owned()));
            }
        } else if !state.is_empty() {
            side.add(Label::new(RichText::new(state).size(t.label).color(t.muted)).selectable(false));
        }
        if response.clicked() && !on {
            self.open(Some(id.to_owned()));
        } else if response.clicked() {
            self.view.settings = None;
        }
    }

    fn top_bar(&mut self, ui: &mut Ui) {
        let hidden = self.config.layout.sidebar == Sidebar::Hidden;
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.add_space(10.0);
            if hidden {
                if icon_button(Icon::Side, "show sidebar").show(ui).clicked() {
                    self.toggle_sidebar();
                }
                if icon_button(Icon::Plus, "new chat").show(ui).clicked() {
                    self.view.mode = Mode::Chat;
                    self.open(None);
                }
            }
            if self.snapshot.online() {
                self.model_menu(ui);
            } else if self.server.is_some() {
                self.stop_button(ui, Kind::Small);
            } else if button("start server").icon(Icon::Power).kind(Kind::Small).show(ui).clicked() {
                self.start_server();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(12.0);
                self.notice(ui);
            });
        });
    }

    fn stop_button(&mut self, ui: &mut Ui, kind: Kind) {
        let own = self.server.is_some();
        let label = if self.stopping { "stopping…" } else { "stop server" };
        let mut r = button(label).icon(Icon::Power).kind(kind).enabled(own && !self.stopping).show(ui);
        if !own {
            r = r.on_hover_text("Huli did not start this server, so it does not stop it.");
        }
        if r.clicked() {
            self.stop_server();
        }
    }

    /// The message at the top right: errors with a red outline, progress in gray.
    fn notice(&mut self, ui: &mut Ui) {
        let t = t();
        let (message, bad) = match (&self.problem, self.snapshot.state) {
            (Some(p), _) => (p.clone(), true),
            (_, State::Unknown) => ("connecting…".into(), false),
            (_, State::Offline) if self.stopping => ("stopping the server…".into(), false),
            (_, State::Offline) if self.server.is_some() => ("starting the server…".into(), false),
            (_, State::Offline) => ("the server is off".into(), true),
            (_, State::Loading) => ("loading the model…".into(), false),
            _ => return,
        };
        let color = if bad { t.error } else { t.muted };
        let galley = elided(ui, &message, regular(t.small), color, ui.available_width() - 22.0);
        let (rect, r) = ui.allocate_exact_size(galley.size() + vec2(20.0, 8.0), Sense::click());
        r.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, &message));
        if bad {
            ui.painter().rect(rect, 0.0, t.error.gamma_multiply(0.09), Stroke::new(1.0, t.error), egui::StrokeKind::Inside);
        }
        ui.painter().galley(rect.min + vec2(10.0, 4.0), galley, color);
        let r = r.on_hover_text(&message);
        if r.clicked() {
            self.problem = None;
        }
    }

    /// The model's name, with its details and the server's controls below it.
    fn model_menu(&mut self, ui: &mut Ui) {
        let t = t();
        let s = self.snapshot.clone();
        let name = if s.model.is_empty() { "model" } else { &s.model };
        let width = (name.chars().count() as f32 * t.small * 0.6 + 40.0).min(ui.available_width() * 0.6);
        let r = button(name).trailing(Icon::Down).kind(Kind::Quiet).width(width).show(ui);
        egui::Popup::menu(&r).gap(2.0).frame(panel(t.surface, t.line, Margin::same(6))).show(|ui| {
            ui.set_width(260.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            let mut facts = Vec::new();
            if s.model_size > 0 {
                facts.push(format!("{:.1} GB", s.model_size as f64 / 1024f64.powi(3)));
            }
            facts.push(format!("context {}", count(s.ctx)));
            if s.state == State::Unloaded {
                facts.push("not in memory".into());
            }
            Frame::new().inner_margin(Margin::symmetric(10, 4)).show(ui, |ui| {
                text(ui, facts.join(" · "), t.small, t.muted);
            });
            let idle = self.can_unload();
            let label = match s.state {
                State::Unloaded => "unloaded",
                _ if self.unloading => "unloading…",
                _ => "unload",
            };
            let tip = "Frees the video memory. The next message loads the model again.";
            let b = button(label).icon(Icon::Eject).kind(Kind::Row).width(260.0).enabled(idle);
            if b.show(ui).on_hover_text(tip).clicked() {
                self.unload();
            }
            self.stop_button(ui, Kind::Row);
        });
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        let t = t();
        let full = self.config.layout.status == Status::Full;
        let s = &self.snapshot;
        let last = self.current_chat().and_then(|c| c.messages.iter().rev().find(|m| m.role == Role::Assistant));
        let context = self
            .current_chat()
            .and_then(|c| c.messages.iter().rev().find(|m| m.context > 0))
            .map_or((0, false), |m| (m.context, m.stopped || m.error.is_some()));
        let live = self.active.as_ref().filter(|a| Some(&a.chat) == self.current.as_ref()).and_then(|a| {
            let s = a.first?.elapsed().as_secs_f32();
            (s > 0.3).then(|| a.tokens as f32 / s)
        });
        let speed = live.or(last.map(|m| m.per_second).filter(|v| *v > 0.0));
        let mut parts: Vec<(String, Color32)> = Vec::new();
        if let Some(v) = speed {
            parts.push((format!("{v:.1}"), t.accent));
            parts.push((" tok/s".into(), t.muted));
        }
        let mut field = |s: String| {
            let gap = if parts.is_empty() { "" } else { "   " };
            parts.push((format!("{gap}{s}"), t.muted));
        };
        if let Some(ms) = last.map(|m| m.ttft_ms).filter(|v| full && *v > 0) {
            field(format!("ttft {}", duration(ms)));
        }
        if s.ctx > 0 {
            let about = if context.1 { "~" } else { "" };
            field(format!("ctx {about}{}/{}", count(context.0), count(s.ctx)));
        }
        if let Some((used, total)) = s.vram.filter(|_| full) {
            field(format!("vram {:.1} GB/{:.1} GB", used as f64 / 10.0, total as f64 / 10.0));
        }
        if let Some(p) = s.experts_pct.filter(|_| full) {
            field(format!("experts {p}%"));
        }
        let state = match s.state {
            State::Unknown => "connecting",
            State::Offline if self.server.is_some() => "server starting",
            State::Offline => "server off",
            State::Unloaded => "model unloaded",
            State::Loading => "loading model",
            State::Reading => "reading",
            State::Generating => "writing",
            State::Idle => "ready",
        };
        let waiting = match self.waiting.len() {
            0 => String::new(),
            n => format!("{n} waiting   "),
        };
        let device = if s.device.is_empty() || !full { String::new() } else { format!(" · {}", s.device) };
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(19.0);
            let mut job = egui::text::LayoutJob::default();
            for (s, color) in parts {
                job.append(&s, 0.0, egui::TextFormat::simple(regular(t.small), color));
            }
            ui.add(Label::new(job).selectable(false).extend());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(12.0);
                let right = RichText::new(format!("{waiting}{state}{device}")).size(t.small).color(t.muted);
                ui.add(Label::new(right).selectable(false).truncate());
            });
        });
    }

    fn conversation(&mut self, ui: &mut Ui) {
        let t = t();
        let Some(id) = self.current.clone() else { return };
        let Some(index) = self.chats.iter().position(|c| c.id == id) else { return };
        let active = self.is_active(&id);
        let waiting = self.is_waiting(&id);
        let progress = if active { self.progress() } else { String::new() };
        let ahead = self
            .active
            .as_ref()
            .filter(|_| waiting)
            .and_then(|a| self.chats.iter().find(|c| c.id == a.chat))
            .map(|c| c.title.clone());
        let can_retry = self.can_send();
        let mut retry = false;
        let follow = std::mem::take(&mut self.view.follow);
        let boxes = self.config.layout.messages == Messages::Boxes;
        let column = self.column();
        let view = &mut self.view;
        let messages = &self.chats[index].messages;
        ScrollArea::vertical().id_salt(("chat", &id)).auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
            centered(ui, column, |ui| {
                ui.spacing_mut().item_spacing.y = 18.0;
                ui.add_space(6.0);
                view.heights.resize(messages.len(), (0.0, 0.0));
                let width = ui.available_width();
                for (i, m) in messages.iter().enumerate() {
                    // Messages out of sight only take their space.
                    let (w, h) = view.heights[i];
                    let place = Rect::from_min_size(ui.cursor().min, vec2(width, h));
                    let last = i + 1 == messages.len();
                    if w == width && !last && !ui.is_rect_visible(place.expand(100.0)) {
                        ui.allocate_space(vec2(width, h));
                        continue;
                    }
                    let live = active && last;
                    let r = ui.push_id(i, |ui| match m.role {
                        Role::User => user_message(ui, m, boxes),
                        Role::Assistant => {
                            let open = view.thinking_open.entry(i).or_insert(false);
                            let blocks = view.parsed.entry(i).or_default();
                            if blocks.0 != m.text.len() {
                                *blocks = (m.text.len(), markdown::parse(&m.text));
                            }
                            let style = Style { boxes, last, live, retry: last && can_retry };
                            retry |= reply(ui, m, &blocks.1, open, &progress, style);
                        }
                    });
                    view.heights[i] = (width, r.response.rect.height());
                }
                if waiting {
                    let who = ahead.map_or_else(|| "another reply".to_owned(), |a| format!("“{a}”"));
                    text(ui, format!("waiting for {who} to finish…"), t.small, t.muted);
                }
                if follow {
                    ui.scroll_to_cursor(Some(Align::BOTTOM));
                }
            });
        });
        if retry {
            self.retry();
        }
    }

    fn composer(&mut self, ui: &mut Ui) {
        let t = t();
        let busy = self.is_busy();
        let online = self.snapshot.online();
        let limit = ui.ctx().content_rect().height() * 0.4;
        let mut send = false;
        let key = Id::unique("message");
        let focused = ui.memory(|m| m.has_focus(key));
        let commands = self.commands();
        let mut run = self.command_keys(ui, commands.len(), focused);
        centered(ui, self.column(), |ui| {
            let line = if focused { t.line.lerp_to_gamma(t.muted, 0.5) } else { t.line };
            let frame = panel(t.raised, line, Margin { left: 5, right: 9, top: 11, bottom: 8 });
            let area = frame.show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.add_space(9.0);
                    ui.add(Label::new(RichText::new(">").font(bold(t.text)).color(t.accent)).selectable(false));
                    let draft = self.drafts.entry(self.current.clone()).or_default();
                    ScrollArea::vertical().id_salt("draft").max_height(limit).show(ui, |ui| {
                        // Enter sends. Shift+Enter makes a new line.
                        if focused && ui.input(|i| i.modifiers.is_none()) {
                            send = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
                        }
                        if std::mem::take(&mut self.view.cursor_to_end) {
                            let end = egui::text::CCursor::new(draft.chars().count());
                            let mut state = egui::text_edit::TextEditState::load(ui.ctx(), key).unwrap_or_default();
                            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
                            state.store(ui.ctx(), key);
                        }
                        let r = egui::TextEdit::multiline(draft)
                            .id(key)
                            .hint_text(RichText::new("message, or / for commands").color(t.muted))
                            // Tab moves through the commands while the list is open.
                            .lock_focus(!commands.is_empty())
                            .desired_rows(1)
                            .desired_width(f32::INFINITY)
                            .return_key(egui::KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter))
                            .frame(Frame::NONE)
                            .margin(Margin::ZERO)
                            .show(ui)
                            .response
                            .response;
                        if std::mem::take(&mut self.view.focus_input) {
                            r.request_focus();
                        }
                    });
                });
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::left_to_right(Align::Center), |ui| {
                    ui.set_min_height(28.0);
                    self.thinking_menu(ui);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if busy {
                            if icon_button(Icon::Stop, "stop").kind(Kind::Normal).show(ui).clicked() {
                                self.stop();
                            }
                        } else {
                            let empty = self.drafts.get(&self.current).is_none_or(|d| d.trim().is_empty());
                            let b = icon_button(Icon::Send, "send").kind(Kind::Primary).enabled(online && !empty);
                            send |= b.show(ui).clicked();
                        }
                        let hint = match (online, self.active.is_some() && !busy) {
                            (false, _) => "start the server to send",
                            (_, true) => "another chat is being answered, this one will wait",
                            _ => "",
                        };
                        ui.add(Label::new(RichText::new(hint).size(t.small).color(t.muted)).selectable(false).truncate());
                    });
                });
            });
            if !commands.is_empty() {
                run = run.or(command_list(&area.response, &commands, self.view.marked.0, std::mem::take(&mut self.view.mark_moved)));
            }
        });
        if let Some(c) = run.and_then(|i| commands.get(i)) {
            let ctx = ui.ctx().clone();
            self.run(&ctx, c);
        } else if send {
            self.send();
        }
    }

    /// Moves the mark in the command list. Returns the line picked with Enter.
    fn command_keys(&mut self, ui: &mut Ui, count: usize, focused: bool) -> Option<usize> {
        let draft = self.drafts.get(&self.current).map_or("", |d| d.as_str());
        if self.view.marked.1 != draft {
            if draft == "/" {
                self.disk.load_skills();
            }
            self.view.marked = (0, draft.to_owned());
            self.view.mark_moved = true;
        }
        if self.view.dismissed.as_deref().is_some_and(|d| d != draft) {
            self.view.dismissed = None;
        }
        if count == 0 || !focused {
            return None;
        }
        let mark = &mut self.view.marked.0;
        let before = *mark;
        let picked = ui.input_mut(|i| {
            // Shift+Tab first, because a plain Tab also matches it.
            let up = i.consume_key(Modifiers::SHIFT, Key::Tab) | i.consume_key(Modifiers::NONE, Key::ArrowUp);
            let down = i.consume_key(Modifiers::NONE, Key::Tab) | i.consume_key(Modifiers::NONE, Key::ArrowDown);
            *mark = (*mark + usize::from(down) + if up { count - 1 } else { 0 }) % count;
            i.consume_key(Modifiers::NONE, Key::Enter).then_some(*mark)
        });
        self.view.mark_moved |= *mark != before;
        picked
    }

    fn thinking_menu(&mut self, ui: &mut Ui) {
        let t = t();
        let now = self.config.thinking;
        let label = format!("think {}", now.name());
        let kind = if now == Thinking::Off { Kind::Quiet } else { Kind::On };
        let r = button(&label).trailing(Icon::Down).kind(kind).show(ui);
        let mut picked = None;
        egui::Popup::menu(&r).gap(4.0).frame(panel(t.surface, t.line, Margin::same(4))).show(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for level in Thinking::ALL {
                if line(ui, [&level.name(), about(*level), ""], 60.0, 330.0, *level == now, true).clicked() {
                    picked = Some(*level);
                    ui.close();
                }
            }
        });
        if let Some(level) = picked {
            self.set_thinking(level);
        }
    }

    fn settings(&mut self, ui: &mut Ui) {
        let t = t();
        let Some(mut c) = self.view.settings.take() else { return };
        let mut keep = true;
        ScrollArea::vertical().id_salt("settings").auto_shrink(false).show(ui, |ui| {
            centered(ui, t.empty, |ui| {
                ui.add_space(14.0);
                heading(ui, "layout");
                self.layout_settings(ui);
                c.layout = self.config.layout.clone();
                ui.add_space(18.0);
                heading(ui, "replies");
                let width = ui.available_width();
                let label = |ui: &mut Ui, s: &str| {
                    ui.add_space(6.0);
                    text(ui, s, t.small, t.muted);
                };
                label(ui, "instructions for every chat. short ones make replies start sooner");
                panel(t.bg, t.line, Margin::symmetric(8, 6)).show(ui, |ui| {
                    egui::TextEdit::multiline(&mut c.system_prompt)
                        .desired_rows(3)
                        .desired_width(f32::INFINITY)
                        .frame(Frame::NONE)
                        .margin(Margin::ZERO)
                        .show(ui);
                });
                let number = |ui: &mut Ui, w: egui::DragValue<'_>| ui.add_sized(vec2(110.0, 26.0), w);
                label(ui, "temperature: 0 is predictable, higher is more varied");
                number(ui, egui::DragValue::new(&mut c.temperature).range(0.0..=2.0).speed(0.01).fixed_decimals(2));
                label(ui, "longest thinking, in tokens. 0 uses the server's own limit");
                number(ui, egui::DragValue::new(&mut c.thinking_budget).range(0..=32_768).speed(16));
                ui.add_space(18.0);
                heading(ui, "server");
                label(ui, "program that starts the server");
                input(ui, &mut c.server_command, "~/.local/bin/qwenrs", width);
                label(ui, "port of the server on this computer");
                number(ui, egui::DragValue::new(&mut c.port).range(1..=65535));
                label(ui, "colors and sizes can be changed in this file");
                text(ui, self.paths.theme().display().to_string(), t.small, t.ink);
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if button("save").icon(Icon::Check).enabled(c != self.config).show(ui).clicked() {
                        self.set_config(c.clone());
                    }
                    if button("close").show(ui).clicked() {
                        keep = false;
                    }
                });
            });
        });
        if keep {
            self.view.settings = Some(c);
        }
    }
}

/// A line of a menu: a name, what it does, and a note at the right end.
fn line(ui: &mut Ui, [name, about, note]: [&str; 3], names: f32, width: f32, marked: bool, ready: bool) -> egui::Response {
    let t = t();
    let sense = if ready { Sense::click() } else { Sense::hover() };
    let (r, response) = ui.allocate_exact_size(vec2(width, 27.0), sense);
    response.widget_info(|| WidgetInfo::selected(egui::Role::MenuItem, ready, marked, name));
    if marked || ready && response.hovered() {
        ui.painter().rect_filled(r, 0.0, t.line);
    }
    let note = if ready { note } else { "not possible now" };
    let put = |text: &str, size, color, x: f32, room: f32| {
        let galley = elided(ui, text, regular(size), color, room);
        ui.painter().galley(pos2(r.left() + x, r.center().y - galley.size().y / 2.0).round(), galley, color);
    };
    put(name, t.text, if ready { t.ink } else { t.muted }, 10.0, names);
    let start = names + 26.0;
    let end = note.chars().count() as f32 * t.small * 0.6 + 10.0;
    put(about, t.small, t.muted, start, width - start - end - 16.0);
    put(note, t.small, t.muted, width - end, end);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// The commands above the message box. Returns the clicked line.
fn command_list(area: &egui::Response, commands: &[super::commands::Command], marked: usize, moved: bool) -> Option<usize> {
    let t = t();
    let width = area.rect.width() - 10.0;
    let mut picked = None;
    egui::Popup::from_response(area)
        .id(Id::unique("commands"))
        .open(true)
        .align(egui::RectAlign::TOP_START)
        .align_alternatives(&[])
        .close_behavior(egui::PopupCloseBehavior::IgnoreClicks)
        .gap(4.0)
        .frame(panel(t.surface, t.line, Margin::same(4)))
        .show(|ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.spacing_mut().scroll.fade.strength = 0.0; // it would dim the marked line
            ScrollArea::vertical().id_salt("commands").max_height(27.0 * 9.0).show(ui, |ui| {
                let longest = commands.iter().map(|c| c.name.chars().count()).max().unwrap_or(0);
                let names = (longest as f32 * t.text * 0.6).min(width * 0.4);
                for (i, c) in commands.iter().enumerate() {
                    let r = line(ui, [&c.name, &c.about, &c.note], names, width, i == marked, c.ready);
                    if i == marked && moved {
                        r.scroll_to_me(None);
                    }
                    if r.clicked() {
                        picked = Some(i);
                    }
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                let keys = RichText::new("tab to move, enter to pick, esc to close").size(t.label).color(t.muted);
                ui.add(Label::new(keys).selectable(false));
            });
        });
    picked
}

impl App {
    /// These apply at once.
    fn layout_settings(&mut self, ui: &mut Ui) {
        let t = t();
        let mut l = self.config.layout.clone();
        let presets: Vec<_> = Preset::ALL.iter().map(|p| (Some(*p), p.name())).collect();
        fn names<T: Copy + std::fmt::Debug>(all: &[T]) -> Vec<(T, String)> {
            all.iter().map(|v| (*v, format!("{v:?}").to_lowercase())).collect()
        }
        let row = |ui: &mut Ui, name: &str, add: &mut dyn FnMut(&mut Ui)| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(110.0, 24.0), Sense::hover());
                ui.painter().text(r.left_center(), egui::Align2::LEFT_CENTER, name, regular(t.small), t.muted);
                add(ui);
            });
        };
        row(ui, "preset", &mut |ui| {
            if let Some(Some(p)) = choices(ui, l.preset(), &presets) {
                l = l.with(p);
            }
        });
        row(ui, "sidebar", &mut |ui| l.sidebar = choices(ui, l.sidebar, &names(Sidebar::ALL)).unwrap_or(l.sidebar));
        row(ui, "messages", &mut |ui| l.messages = choices(ui, l.messages, &names(Messages::ALL)).unwrap_or(l.messages));
        row(ui, "text width", &mut |ui| l.width = choices(ui, l.width, &names(Width::ALL)).unwrap_or(l.width));
        row(ui, "status bar", &mut |ui| l.status = choices(ui, l.status, &names(Status::ALL)).unwrap_or(l.status));
        let sizes = [90, 100, 110, 125, 150].map(|p| (p, format!("{p}%")));
        row(ui, "size", &mut |ui| l.size = choices(ui, l.size, &sizes).unwrap_or(l.size));
        if l != self.config.layout {
            let mut config = self.config.clone();
            config.layout = l;
            self.set_config(config);
        }
    }
}

/// A centered column of at most `width`, with room at the sides.
fn centered<R>(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let room = ui.available_width();
    let width = width.min(room - 40.0).max(100.0);
    let side = ((room - width) / 2.0).floor().max(0.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(side);
        ui.vertical(|ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            add(ui)
        })
        .inner
    })
    .inner
}

fn heading(ui: &mut Ui, s: &str) {
    let t = t();
    let format = |color| egui::TextFormat { font_id: bold(16.0), color, ..Default::default() };
    let mut job = egui::text::LayoutJob::default();
    job.append(s, 0.0, format(t.accent));
    ui.add(Label::new(job).selectable(false));
}

/// The start of a new chat.
fn welcome(ui: &mut Ui, title: &str, about: &str) {
    let t = t();
    centered(ui, t.empty, |ui| {
        ui.add_space((ui.available_height() * 0.36).round());
        ui.vertical_centered(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
            fox(ui.painter(), r);
            ui.add_space(10.0);
            ui.add(Label::new(RichText::new(title).font(bold(16.0)).color(t.accent)).selectable(false));
            ui.add(Label::new(RichText::new(about).size(t.small).color(t.muted)).selectable(false));
        });
    });
}

fn time(m: &Message) -> String {
    Local.timestamp_opt(m.at, 0).single().map(|d| d.format("%H:%M").to_string()).unwrap_or_default()
}

fn user_message(ui: &mut Ui, m: &Message, boxes: bool) {
    let t = t();
    let line = if boxes { t.line } else { t.surface };
    let r = panel(t.surface, line, Margin::symmetric(14, 9)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let prompt = egui::TextFormat {
                font_id: bold(t.text),
                color: t.accent,
                line_height: Some((t.text * t.line_height).round()),
                ..Default::default()
            };
            ui.add(Label::new(egui::text::LayoutJob::single_section(">".into(), prompt)).selectable(false));
            text(ui, m.text.as_str(), t.text, t.ink);
        });
    });
    r.response.on_hover_text(time(m));
}

#[derive(Clone, Copy)]
struct Style {
    boxes: bool,
    last: bool,
    live: bool,
    retry: bool,
}

/// Draws a reply. Returns true when "retry" was clicked.
fn reply(ui: &mut Ui, m: &Message, blocks: &[Block], open: &mut bool, progress: &str, style: Style) -> bool {
    let t = t();
    let Style { boxes, last, live, retry: can_retry } = style;
    let mut retry = false;
    let frame = match boxes {
        true => panel(t.raised, t.line, Margin::symmetric(14, 9)),
        false => Frame::new().inner_margin(Margin::symmetric(15, 0)),
    };
    // Actions and numbers show on the last reply, and on others under the pointer.
    let hot = last || ui.rect_contains_pointer(ui.available_rect_before_wrap());
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 8.0;
        if !m.thinking.is_empty() {
            thinking(ui, m, open, live && m.text.is_empty());
        }
        if !blocks.is_empty() {
            ui.scope(|ui| markdown::show(ui, blocks));
        }
        if live && m.text.is_empty() && m.thinking.is_empty() {
            text(ui, progress, t.text, t.muted);
        }
        if let Some(e) = &m.error {
            panel(t.error.gamma_multiply(0.08), t.error, Margin::symmetric(10, 8)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                text(ui, e, t.text, t.error);
            });
        }
        if live || (m.text.is_empty() && m.tokens == 0 && !m.stopped && !can_retry) {
            return;
        }
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 22.0), Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_height(22.0);
            if !hot {
                return;
            }
            ui.spacing_mut().item_spacing.x = 2.0;
            if !m.text.is_empty() {
                markdown::copy_button(ui, &m.text);
            }
            if can_retry && button("retry").icon(Icon::Retry).kind(Kind::Quiet).show(ui).clicked() {
                retry = true;
            }
            let mut facts = Vec::new();
            if m.stopped {
                facts.push("stopped".to_owned());
            }
            if m.cut {
                facts.push("cut off: the context is full".to_owned());
            }
            if m.tokens > 0 {
                facts.push(format!("{} tok", m.tokens));
                facts.push(format!("{:.1} tok/s", m.per_second));
                facts.push(format!("ttft {}", duration(m.ttft_ms)));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(Label::new(RichText::new(facts.join(" · ")).size(t.small).color(t.muted)).truncate());
            });
        });
    });
    retry
}

fn thinking(ui: &mut Ui, m: &Message, open: &mut bool, live: bool) {
    let t = t();
    let label = match (live, m.think_ms) {
        (true, _) => "thinking…".to_owned(),
        (_, 0) => "thinking".to_owned(),
        (_, ms) => format!("thought for {}", duration(ms)),
    };
    let icon = if *open { Icon::Down } else { Icon::Right };
    if button(&label).icon(icon).kind(Kind::Quiet).show(ui).clicked() {
        *open = !*open;
    }
    if *open {
        let r = ScrollArea::vertical().id_salt("thinking").max_height(320.0).stick_to_bottom(live).show(ui, |ui| {
            Frame::new().inner_margin(Margin { left: 16, right: 12, top: 0, bottom: 0 }).show(ui, |ui| {
                ui.set_width(ui.available_width());
                text(ui, m.thinking.trim(), t.small, t.muted);
            });
        });
        let mut shown = r.inner_rect;
        shown.set_height(shown.height().min(r.content_size.y));
        ui.painter().vline(shown.left() + 0.5, shown.y_range(), Stroke::new(1.0, t.line));
    }
}
