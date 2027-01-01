//! The icons at the side of the window, and what they open: the chats, the notifications, or the skills.

use super::view::{day, short, time};
use super::{App, Mode, Own};
use crate::store::{Chat, Chats, Panels};
use crate::theme::{bold, regular, t};
use crate::ui::{Icon, Kind, button, elided, fox, icon_button, panel, text};
use eframe::egui::{
    self, Align, Color32, CursorIcon, Frame, Label, Layout, Margin, Panel, Rect, RichText, ScrollArea, Sense, Stroke, Ui, UiBuilder, WidgetInfo, pos2,
    vec2,
};

/// Width of the icons.
const RAIL: f32 = 46.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Side {
    #[default]
    Chats,
    News,
    Skills,
    /// The one in the folder with this name.
    Extension(String),
}

const SIDES: [(Side, Icon, &str); 3] =
    [(Side::Chats, Icon::Talk, "conversations"), (Side::News, Icon::Bell, "notifications"), (Side::Skills, Icon::Bolt, "skills")];

/// Something that happened in a chat while another one was open.
struct News {
    id: String,
    title: String,
    what: String,
    color: Color32,
}

impl App {
    pub fn side_width(&self) -> f32 {
        RAIL + if self.side_hidden() { 0.0 } else { t().sidebar }
    }

    /// A page of an extension takes the room of the lists too. The settings and the tasks always have one.
    pub fn side_hidden(&self) -> bool {
        self.page_open().is_some() || self.config.side_closed && !self.has_menu()
    }

    /// Whether the settings or the tasks are open, with their own list at the side.
    fn has_menu(&self) -> bool {
        self.view.settings.is_some() || self.in_tasks()
    }

    /// Whether this list is open. Only one icon is lit at a time.
    pub fn shows(&self, side: &Side) -> bool {
        !self.side_hidden() && !self.has_menu() && self.view.side == *side
    }

    /// Whether there is a place at the side for lists.
    pub fn has_side(&self) -> bool {
        matches!(self.config.layout.chats, Chats::Left | Chats::Right)
    }

    pub fn side(&mut self, ui: &mut Ui) {
        let (edge, layout) = (ui.max_rect(), &self.config.layout);
        let right = layout.chats == Chats::Right;
        let (rail, rest) = if right {
            let (rest, rail) = edge.split_left_right_at_x(edge.right() - RAIL);
            (rail, rest)
        } else {
            edge.split_left_right_at_x(edge.left() + RAIL)
        };
        let line = Stroke::new(1.0, t().line);
        let inner = |r: Rect| if right { r.left() + 0.5 } else { r.right() - 0.5 };
        if layout.panels == Panels::Lines {
            ui.painter().vline(inner(edge), edge.y_range(), line);
        }
        if layout.panels != Panels::Flat && !self.side_hidden() {
            ui.painter().vline(inner(rail), edge.y_range(), line);
        }
        ui.scope_builder(UiBuilder::new().id_salt("rail").max_rect(rail), |ui| self.rail(ui));
        if !self.side_hidden() {
            ui.scope_builder(UiBuilder::new().id_salt("side").max_rect(rest), |ui| {
                self.docks(ui, None);
                match self.view.side.clone() {
                    _ if self.view.settings.is_some() => self.settings_side(ui),
                    _ if self.in_tasks() => self.tasks_side(ui),
                    Side::Chats => self.sidebar(ui),
                    Side::News => self.news_side(ui),
                    Side::Skills => self.skills_side(ui),
                    Side::Extension(id) => self.extension_side(ui, &id),
                }
            });
        }
    }

    fn rail(&mut self, ui: &mut Ui) {
        let all = ui.max_rect();
        let x = all.center().x;
        fox(ui.painter(), Rect::from_center_size(pos2(x, all.top() + 22.0), vec2(20.0, 20.0)));
        let news = !self.news().is_empty();
        for (i, (side, icon, name)) in SIDES.into_iter().enumerate() {
            let on = self.shows(&side);
            let r = Rect::from_center_size(pos2(x, all.top() + 66.0 + i as f32 * 40.0), vec2(34.0, 34.0));
            let clicked = rail_button(ui, r, &|p, r, c| icon.paint(p, r, c), name, on).clicked();
            if side == Side::News && news {
                dot(ui, r);
            }
            if clicked {
                self.toggle_side(side, on);
            }
        }
        let place = |i: usize| Rect::from_center_size(pos2(x, all.top() + 66.0 + i as f32 * 40.0), vec2(34.0, 34.0));
        let r = place(SIDES.len());
        if rail_button(ui, r, &|p, r, c| Icon::List.paint(p, r, c), "tasks", self.in_tasks()).clicked() {
            self.toggle_tasks();
        }
        if self.has_results() {
            dot(ui, r);
        }
        let first = place(SIDES.len() + 1);
        self.extension_icons(ui, first, all.bottom() - 46.0);
        let r = Rect::from_center_size(pos2(x, all.bottom() - 25.0), vec2(34.0, 34.0));
        if rail_button(ui, r, &|p, r, c| Icon::Sliders.paint(p, r, c), "settings", self.view.settings.is_some()).clicked() {
            self.toggle_settings();
        }
        if self.unsaved.is_some() {
            dot(ui, r);
        }
    }

    fn settings_side(&mut self, ui: &mut Ui) {
        head(ui, "settings", None);
        ScrollArea::vertical().id_salt("settings_side").show(ui, |ui| {
            Frame::new().inner_margin(Margin { left: 10, right: 10, top: 0, bottom: 10 }).show(ui, |ui| self.settings_pages(ui));
        });
    }

    /// Opens the settings, with what was changed and not saved the last time.
    pub fn open_settings(&mut self) {
        let config = self.config.clone();
        self.view.settings = Some(match self.unsaved.take() {
            Some((base, draft)) => config.with_changes(&base, &draft),
            None => config,
        });
    }

    /// Closes the settings, and keeps what is not saved for the next time. Returns whether they were open.
    pub fn leave_settings(&mut self) -> bool {
        let Some(draft) = self.view.settings.take() else { return false };
        if draft != self.config {
            self.unsaved = Some((self.config.clone(), draft));
        }
        true
    }

    /// A click on the open one closes it.
    pub fn toggle_side(&mut self, side: Side, open: bool) {
        self.leave_settings();
        self.leave_tasks();
        self.view.page_of = None;
        if self.config.side_closed || open {
            self.close_side(open);
        }
        if side == Side::Skills {
            self.disk.load_skills();
        }
        self.view.side = side;
        self.view.focus_input = true;
    }

    pub fn close_side(&mut self, closed: bool) {
        let mut config = self.config.clone();
        config.side_closed = closed;
        self.arrange(config);
    }

    /// Questions first, then what is new.
    fn news(&self) -> Vec<News> {
        let t = t();
        let about = |c: &Chat| {
            let last = c.messages.last();
            let (what, color) = match last.and_then(|m| m.error.as_deref()) {
                _ if self.is_asking(&c.id) => ("needs your answer".into(), t.accent),
                _ if let Some(e) = &c.errand => {
                    let (about, color) = self.about_result(e);
                    (format!("task: {about}"), color)
                }
                Some(e) => (format!("failed: {}", e.lines().next().unwrap_or_default()), t.warning),
                None => {
                    let at = match day(c.updated) {
                        "today" => last.map(time).unwrap_or_default(),
                        day => day.to_owned(),
                    };
                    let place = c.project().map(|f| format!(" · {}", short(f))).unwrap_or_default();
                    (format!("new reply · {at}{place}"), t.muted)
                }
            };
            News { id: c.id.clone(), title: c.title.clone(), what, color }
        };
        // The open chat is out of sight behind the page of an extension.
        let other = self.chats.iter().filter(|c| self.page_open().is_some() || self.current.as_ref() != Some(&c.id));
        let (asks, rest): (Vec<_>, Vec<_>) = other.filter(|c| c.unread || self.is_asking(&c.id)).partition(|c| self.is_asking(&c.id));
        asks.into_iter().chain(rest).map(about).collect()
    }

    fn news_side(&mut self, ui: &mut Ui) {
        let any = self.chats.iter().any(|c| c.unread);
        let clear = head(ui, "notifications", any.then_some("clear"));
        if clear {
            for c in self.chats.iter_mut().filter(|c| c.unread) {
                c.unread = false;
                self.disk.save(c);
            }
        }
        self.news_list(ui);
    }

    fn news_list(&mut self, ui: &mut Ui) {
        let all = self.news();
        if all.is_empty() {
            return note(ui, "nothing new. replies that are ready and questions of the model in other chats show up here", t().muted);
        }
        let mut open = None;
        ScrollArea::vertical().id_salt("news").auto_shrink(false).show(ui, |ui| {
            for n in all {
                if row(ui, &n.title, &n.what, n.color).clicked() {
                    open = Some(n.id);
                }
            }
        });
        if let Some(id) = open {
            self.visit(id);
        }
    }

    /// The notifications in a menu, for the layout without the icons.
    pub fn news_menu(&mut self, ui: &mut Ui) {
        let t = t();
        let r = icon_button(Icon::Bell, "notifications").show(ui);
        if !self.news().is_empty() {
            dot(ui, r.rect);
        }
        let open = self.current.clone();
        egui::Popup::menu(&r).gap(6.0).frame(panel(t.surface, t.line, Margin::symmetric(0, 6))).show(|ui| {
            ui.set_width(t.sidebar + 40.0);
            ui.set_height(240.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            self.news_list(ui);
            if self.current != open {
                ui.close();
            }
        });
    }

    fn skills_side(&mut self, ui: &mut Ui) {
        self.watch_own(ui);
        Panel::bottom("skills_foot")
            .exact_size(42.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().inner_margin(Margin { left: 10, right: 0, top: 4, bottom: 0 }))
            .show(ui, |ui| {
                if button("open folder").icon(Icon::Folder).kind(Kind::Row).width(t().sidebar - 20.0).show(ui).clicked() {
                    self.open_own(self.own_folder(Own::Skills));
                }
            });
        head(ui, "skills", None);
        if self.skills == Default::default() {
            return note(ui, "none yet. a skill is a folder with a SKILL.md in it: instructions for one kind of task", t().muted);
        }
        let mut chosen = None;
        ScrollArea::vertical().id_salt("skills").auto_shrink(false).show(ui, |ui| {
            for s in &self.skills.all {
                let about = format!("{}\n\nadds about {} tokens to your message", s.about, super::view::count(s.tokens()));
                if row(ui, &s.name, &s.about, t().muted).on_hover_text(about).clicked() {
                    chosen = Some(s.name.clone());
                }
            }
            for (name, why) in &self.skills.broken {
                note(ui, &format!("{name} can't be used: {why}"), t().warning);
            }
        });
        if let Some(name) = chosen {
            self.use_skill(&name);
        }
    }

    /// Puts the skill in front of what is written, instead of another one.
    fn use_skill(&mut self, name: &str) {
        let draft = self.drafts.entry(self.current.clone()).or_default();
        let (first, rest) = draft.split_once(char::is_whitespace).unwrap_or((draft, ""));
        let other = first.strip_prefix('/').is_some_and(|f| self.skills.all.iter().any(|s| s.name == f));
        let words = if other { rest } else { draft.as_str() }.trim_start();
        *draft = format!("/{name} {words}");
        self.view.typed = true;
        self.leave_settings();
        self.view.focus_input = true;
        self.view.cursor_to_end = true;
    }

    /// Opens a chat, also one of the other mode.
    pub fn visit(&mut self, id: String) {
        let Some(chat) = self.chats.iter().find(|c| c.id == id) else { return };
        if chat.errand.is_some() {
            return self.open_task(id);
        }
        self.set_mode(if chat.folder.is_some() { Mode::Code } else { Mode::Chat });
        self.open(Some(id));
    }
}

pub fn rail_button(ui: &mut Ui, r: Rect, icon: &dyn Fn(&egui::Painter, Rect, Color32), name: &str, on: bool) -> egui::Response {
    let t = t();
    let response = ui.interact(r, ui.scope_id().with(name), Sense::click());
    response.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, on, name));
    if on || response.hovered() {
        ui.painter().rect_filled(r, t.radius * 0.6, t.surface);
    }
    let color = if on || response.hovered() { t.ink } else { t.muted };
    icon(ui.painter(), Rect::from_center_size(r.center(), vec2(18.0, 18.0)), color);
    response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(name)
}

/// The mark on an icon.
pub fn dot(ui: &mut Ui, r: Rect) {
    let at = Rect::from_center_size(r.right_top() + vec2(-9.0, 9.0), vec2(6.0, 6.0));
    ui.interact(at, ui.scope_id().with("news"), Sense::hover()).widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, "something new"));
    ui.painter().circle_filled(at.center(), 3.0, t().accent);
}

/// The title of a list, with a button at its end.
pub fn head(ui: &mut Ui, title: &str, end: Option<&str>) -> bool {
    let t = t();
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.add_space(10.0);
    let clicked = ui.allocate_ui_with_layout(vec2(t.sidebar - 10.0, 24.0), Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_height(24.0);
        ui.add_space(19.0);
        ui.add(Label::new(RichText::new(title).font(bold(t.text)).color(t.ink)).selectable(false));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| end.is_some_and(|e| button(e).kind(Kind::Quiet).show(ui).clicked())).inner
    });
    ui.add_space(12.0);
    clicked.inner
}

pub fn note(ui: &mut Ui, what: &str, color: Color32) {
    Frame::new().inner_margin(Margin { left: 19, right: 12, top: 4, bottom: 0 }).show(ui, |ui| {
        text(ui, what, t().small, color);
    });
}

/// A name with a line about it.
fn row(ui: &mut Ui, name: &str, about: &str, color: Color32) -> egui::Response {
    entry(ui, format!("{name}: {about}"), [name, about], color, false, false)
}

/// A task with a line about it.
pub fn result(ui: &mut Ui, name: &str, about: &str, color: Color32, on: bool, unread: bool) -> egui::Response {
    entry(ui, format!("open {name}: {about}"), [name, about], color, on, unread).on_hover_text(format!("{name}\n{about}"))
}

fn entry(ui: &mut Ui, label: String, [name, about]: [&str; 2], color: Color32, on: bool, unread: bool) -> egui::Response {
    let t = t();
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width() - 1.0, 48.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, &label));
    let r = r.shrink2(vec2(10.0, 0.5));
    if on || response.hovered() {
        ui.painter().rect_filled(r, t.radius * 0.6, t.surface);
    }
    if unread {
        ui.painter().circle_filled(pos2(r.right() - 9.0, r.top() + 15.0), 3.0, t.accent);
    }
    for (what, size, color, y, less) in [(name, t.text, t.ink, 15.0, if unread { 12.0 } else { 0.0 }), (about, t.label, color, 34.0, 0.0)] {
        let galley = elided(ui, what, regular(size), color, r.width() - 18.0 - less);
        ui.painter().galley(pos2(r.left() + 9.0, r.top() + y - galley.size().y / 2.0).round(), galley, color);
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}
