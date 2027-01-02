//! Drawing the window.

use super::commands::{AUTO_COMPACT, about, about_layout, mention, percent};
use super::jump::Jump;
use super::rail::Side;
use super::tabs::{Tab, Tabs, changed_files};
use super::{App, Choice, Mode, Own, Progress, write};
use crate::agent::{self, ASK, HELPER, installed};
use crate::cmd::{self, CMD};
use crate::complete::Found;
use crate::diff;
use crate::files::{File, IMAGES, Kind as FileKind, Source};
use crate::greeting;
use crate::git::Git;
use crate::markdown::{self, Block};
use crate::notes::Note;
use crate::process;
use crate::rules;
use crate::said::{self, Part as Said};
use crate::search::Search;
use crate::server::State;
use crate::shell::RUN;
use crate::store::{
    self, Access, Chat, Chats, Config, Corners, Files, Input, Message, Messages, Panels, Preset, Role, SERVER, Sampling, Status, Thinking, Tool, Width,
};
use crate::theme::{self, bold, regular, t};
use crate::tree;
use crate::ui::{Icon, Kind, button, choices, elided, fox, icon_button, input, panel, text};
use crate::usage::{self, Part};
use crate::web;
use chrono::{Local, TimeZone};
use eframe::egui::{
    self, Align, Color32, CursorIcon, Frame, Id, Key, Label, Layout, Margin, Modifiers, Panel, Pos2, Rect, RichText,
    ScrollArea, Sense, Stroke, Ui, WidgetInfo, pos2, vec2,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

/// Width of the files.
const FILES: f32 = 250.0;

/// How long a message that all is well stays.
const SAID: Duration = Duration::from_secs(4);
/// How far above its end a chat shows the button to go there.
const FAR: f32 = 160.0;

/// The pages of the settings.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Look,
    Replies,
    Code,
    Tools,
    Extensions,
    /// The settings of the one in the folder with this name.
    Extension(String),
    Server,
    About,
}

/// How wide the list of them is.
const PAGES_WIDTH: f32 = 148.0;

const PAGES: [(Page, &str); 7] = [
    (Page::Look, "look"),
    (Page::Replies, "replies"),
    (Page::Code, "code"),
    (Page::Tools, "tools"),
    (Page::Extensions, "extensions"),
    (Page::Server, "server"),
    (Page::About, "about"),
];

/// The options for the last word of a command in the message box.
pub struct Completion {
    pub found: Found,
    /// The one that is in the box now.
    pub at: Option<usize>,
    /// The whole text it belongs to. After any other change it is over.
    pub draft: String,
}

/// A file of the project that is open.
pub enum Shown {
    Text(tree::Page),
    Picture {
        texture: egui::TextureHandle,
        size: (u32, u32),
        /// Whether something behind it shows through.
        clear: bool,
        bytes: u64,
    },
}

/// Looking for words in the open file.
#[derive(Default)]
pub struct Find {
    words: String,
    /// Line and place of each. Nothing before it was looked for.
    pub found: Option<Vec<(usize, std::ops::Range<usize>)>>,
    /// The marked one.
    at: usize,
    /// The box for the words has to get the cursor.
    begin: bool,
}

/// A note that is being written.
pub struct Noting {
    note: Note,
    /// Below its line.
    at: Pos2,
    /// Its box has to get the cursor.
    begin: bool,
}

/// The notes of the open session, and the line that was clicked for one.
struct Notes {
    all: Vec<Note>,
    picked: Option<Noting>,
    /// The path of a picture that was clicked.
    picture: Option<String>,
}

impl Notes {
    /// Shows changes of a file, whose lines take notes.
    fn diff(&mut self, ui: &mut Ui, path: &str, lines: &[diff::Line], height: f32) -> (Rect, bool) {
        let here: Vec<&Note> = self.all.iter().filter(|n| n.path == path).collect();
        // Most files have none, and then there is nothing to look for.
        let all = if here.is_empty() { 0 } else { lines.len() };
        let noted: Vec<usize> = (0..all).filter(|i| Note::on(path, lines, *i).is_some_and(|n| here.iter().any(|h| h.is_at(&n)))).collect();
        let (shown, clicked) = markdown::diff_with_notes(ui, lines, height, &noted);
        if let Some((note, at)) = clicked.and_then(|(i, at)| Some((Note::on(path, lines, i)?, at))) {
            let note = here.into_iter().find(|h| h.is_at(&note)).cloned().unwrap_or(note);
            self.picked = Some(Noting { note, at, begin: true });
        }
        shown
    }
}

pub struct ViewState {
    pub mode: Mode,
    /// What the sidebar shows.
    pub side: Side,
    search: String,
    hits: Search,
    /// The message that a search has led to, and how far down in it the words are.
    found: Option<(usize, f32)>,
    /// It has to come into sight on the next frame.
    jump: bool,
    rename: Option<(String, String)>,
    /// The chat whose delete button was pressed once.
    pub confirm: Option<String>,
    pub settings: Option<Config>,
    /// The marked line of the command list, and the text it belongs to.
    marked: (usize, String),
    mark_moved: bool,
    /// The text for which the command list was closed with Esc.
    pub dismissed: Option<String>,
    pub cursor_to_end: bool,
    pub completion: Option<Completion>,
    /// Whether an open picture has its real size.
    pub full: bool,
    pub find: Option<Find>,
    /// The question of the model that is open, and the marked choice.
    choice: (String, Option<usize>),
    /// The box that finds places, while it is open.
    pub jumping: Option<Jump>,
    /// The lines of the open file that the pointer is going over, from the first to the last.
    marking: Option<(usize, usize)>,
    /// The note that is being written.
    pub noting: Option<Noting>,
    /// The lines of the open file that are in sight.
    in_sight: std::ops::Range<usize>,
    /// Something was typed that is not saved yet.
    pub typed: bool,
    /// The lines of the files, until something in them changes, and the folders that are open.
    pub tree: Option<Vec<tree::Row>>,
    folders_open: HashSet<String>,
    /// The open files.
    pub tabs: Tabs,
    /// An earlier command in the message box: its place from the end, what was typed before, and
    /// the text it belongs to.
    pub recalled: Option<(usize, String, String)>,
    /// Put the cursor back into the message box on the next frame.
    pub focus_input: bool,
    /// Scroll to the end on the next frame.
    pub follow: bool,
    /// Measured messages of the open chat: width and height by index.
    heights: Vec<(f32, f32)>,
    /// Where the first and the last dot of each message are, from its top.
    dots: Vec<Option<(f32, f32)>>,
    /// Parsed replies of the open chat, with the text length they were made from.
    parsed: HashMap<usize, (usize, Vec<Block>)>,
    thinking_open: HashMap<usize, bool>,
    /// The uses of tools whose result is shown.
    pub tools_open: HashSet<String>,
    summary_open: bool,
    /// Whether the message box shows what fills the context.
    pub usage: bool,
    /// The turn whose files were changed since then, and their names, while the user is asked
    /// whether undo or redo may replace them.
    pub replaces: Option<(usize, Vec<String>)>,
    /// Small versions of the open chat's pictures. `None` while one is loading or broken.
    thumbs: HashMap<String, Option<egui::TextureHandle>>,
    loaded: Vec<(String, egui::ColorImage)>,
    /// Pictures to load after this frame.
    pub wanted: Vec<String>,
    /// Whether the colors of the theme are being changed in the settings.
    customize: bool,
    /// The open page of the settings.
    pub page: Page,
    /// The name of the preset that is being made, and whether it is only for the model that runs.
    /// Counts the greetings, for another one each time.
    greeting: usize,
    /// The settings on the page for a new user, while it is open.
    pub setup: Option<Box<Config>>,
    /// Whether the agent for Code mode was there when it was opened.
    pub agent: bool,
    pub fonts: Option<Vec<String>>,
    /// The extension whose panel this frame shows, and the one that was told so.
    pub panel_shown: Vec<String>,
    pub panel_told: Vec<String>,
    /// The extension whose page is open in place of the conversation.
    pub page_of: Option<String>,
    /// The one whose page stands next to the conversation, and whether the window has room for both.
    pub beside_of: Option<String>,
    pub wide: bool,
    /// The place of the tasks is open: their page, or the session of one.
    pub tasks: bool,
    pub task: bool,
    pub pictures: super::extension::Pictures,
    pub boxes: write::Boxes,
    pub fonts_asked: bool,
    pub preset_name: String,
    /// When the folders of presets and skills were last read, while a list of them is shown.
    pub watched: Option<Instant>,
    /// Presets with changes that are not saved yet, by name.
    pub preset_drafts: HashMap<String, crate::presets::Preset>,
    pub preset_model: bool,
    /// The skills were read again for the page that shows them.
    skills_read: bool,
    /// The color code being typed: its key and text.
    code: Option<(&'static str, String)>,
    /// A color was changed and is not saved yet.
    recolored: bool,
    /// Whether the files of the project have room in the window.
    room: bool,
    /// What is written in the message box with its look, and what that was made for.
    draft_look: Option<(u64, egui::text::LayoutJob)>,
    /// The next message of a session asks for a plan.
    pub planning: bool,
    /// Whether commands can run in a sandbox.
    pub sandbox: bool,
    /// Whether the model of a chat can run commands.
    pub cmd: bool,
}

impl Default for ViewState {
    fn default() -> Self {
        Self {
            mode: Mode::Chat,
            side: Side::Chats,
            search: String::new(),
            hits: Search::default(),
            found: None,
            jump: false,
            rename: None,
            confirm: None,
            settings: None,
            marked: Default::default(),
            mark_moved: false,
            dismissed: None,
            cursor_to_end: false,
            completion: None,
            tree: None,
            folders_open: HashSet::new(),
            tabs: Tabs::default(),
            full: false,
            find: None,
            choice: Default::default(),
            jumping: None,
            marking: None,
            noting: None,
            in_sight: 0..0,
            typed: false,
            recalled: None,
            focus_input: true,
            follow: false,
            heights: Vec::new(),
            dots: Vec::new(),
            parsed: HashMap::new(),
            thinking_open: HashMap::new(),
            tools_open: HashSet::new(),
            summary_open: false,
            replaces: None,
            usage: false,
            thumbs: HashMap::new(),
            loaded: Vec::new(),
            wanted: Vec::new(),
            customize: false,
            page: Page::Look,
            greeting: Local::now().timestamp_subsec_nanos() as usize / 1000,
            setup: None,
            agent: false,
            fonts: None,
            panel_shown: Vec::new(),
            panel_told: Vec::new(),
            page_of: None,
            beside_of: None,
            wide: true,
            tasks: false,
            task: false,
            boxes: Default::default(),
            pictures: Default::default(),
            fonts_asked: false,
            preset_name: String::new(),
            watched: None,
            preset_drafts: HashMap::new(),
            preset_model: false,
            skills_read: false,
            code: None,
            recolored: false,
            room: false,
            draft_look: None,
            planning: false,
            sandbox: installed("bwrap"),
            cmd: cmd::is_here(installed("bwrap")),
        }
    }
}

impl ViewState {
    pub fn thumbnail(&mut self, copy: String, image: Option<egui::ColorImage>) {
        self.loaded.extend(image.map(|i| (copy, i)));
    }

    /// The messages from this one on have changed.
    pub fn forget(&mut self, from: usize) {
        self.heights.truncate(from);
        self.parsed.retain(|i, _| *i < from);
        self.thinking_open.retain(|i, _| *i < from);
    }

    /// The layout changed, so measured sizes no longer fit.
    pub fn rearranged(&mut self) {
        self.heights.clear();
        self.follow = true;
    }

    /// Another chat was opened.
    pub fn opened(&mut self) {
        self.greeting = self.greeting.wrapping_add(1);
        self.heights.clear();
        self.parsed.clear();
        self.thinking_open.clear();
        self.tools_open.clear();
        self.summary_open = false;
        self.replaces = None;
        self.noting = None;
        self.marking = None;
        self.jumping = None;
        self.usage = false;
        self.found = None;
        self.jump = false;
        self.thumbs.clear();
        self.settings = None;
        self.page_of = None;
        (self.tasks, self.task) = (false, false);
        self.skills_read = false;
        self.tabs.at = None;
        self.confirm = None;
        self.focus_input = true;
        self.cursor_to_end = true;
        self.follow = true;
    }
}

pub fn count(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        _ => format!("{:.1}k", n as f64 / 1000.0),
    }
}

/// About how long something still takes.
pub fn left(s: u64) -> String {
    match s {
        0..90 => format!("about {} s left", s.max(1)),
        _ => format!("about {} min left", (s + 30) / 60),
    }
}

/// Minutes and seconds, as on a clock.
fn clock(s: u64) -> String {
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

fn duration(ms: u64) -> String {
    match ms {
        0..1000 => format!("{ms} ms"),
        _ => format!("{:.1} s", ms as f64 / 1000.0),
    }
}

/// What an answer spent its time on, one part in each line.
fn spent(times: &[(String, u64)]) -> String {
    let time = |ms: u64| if ms < 60_000 { duration(ms) } else { clock(ms / 1000) };
    times.iter().filter(|(_, ms)| *ms > 0).map(|(what, ms)| format!("{what} {}", time(*ms))).collect::<Vec<_>>().join("\n")
}

/// A path with "~" for the home folder.
pub fn short(path: &Path) -> String {
    let home = std::env::var_os("HOME");
    match home.and_then(|h| path.strip_prefix(h).ok().map(|p| p.display().to_string())) {
        Some(rest) if rest.is_empty() => "~".into(),
        Some(rest) => format!("~/{rest}"),
        None => path.display().to_string(),
    }
}

/// The heading a chat is listed under.
pub fn day(updated: i64) -> &'static str {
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
        if focused != self.focused || self.compared.elapsed() >= Duration::from_secs(2) {
            self.keep_unsent();
        }
        if self.view.typed {
            // Nothing else may draw the window until then.
            ui.ctx().request_repaint_after(Duration::from_secs(2));
        }
        self.set_polling(focused);
        if self.view.setup.is_some() {
            self.first_steps(ui);
            return self.tell_panels();
        }
        let zoom = self.config.layout.size.clamp(50, 300) as f32 / 100.0;
        if ui.ctx().zoom_factor() != zoom {
            ui.ctx().set_zoom_factor(zoom);
        }
        for (copy, image) in std::mem::take(&mut self.view.loaded) {
            let texture = ui.ctx().load_texture(&copy, image, egui::TextureOptions::LINEAR);
            self.view.thumbs.insert(copy, Some(texture));
        }
        self.check_tabs();
        self.view.wide = ui.available_width() > 1000.0;
        self.show_openers(ui.ctx());
        let (jump, new, side, files, find, save, next, escape) = ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::CTRL, Key::K),
                i.consume_key(Modifiers::CTRL, Key::N),
                i.consume_key(Modifiers::CTRL, Key::B),
                i.consume_key(Modifiers::CTRL, Key::E),
                i.consume_key(Modifiers::CTRL, Key::F),
                i.consume_key(Modifiers::CTRL, Key::S),
                i.consume_key(Modifiers::CTRL, Key::Tab),
                i.key_pressed(Key::Escape),
            )
        });
        if jump {
            self.view.jumping = if self.view.jumping.is_some() { None } else { Some(Jump::default()) };
            self.view.focus_input |= self.view.jumping.is_none();
        }
        if new {
            self.open(None);
        }
        if side {
            self.toggle_sidebar();
        }
        if files && self.view.mode == Mode::Code {
            self.toggle_files();
        }
        if let Some(tab) = self.view.tabs.shown_mut().filter(|o| find && self.view.settings.is_none() && matches!(o.page, Some(Ok(Shown::Text(_))))) {
            self.view.find.get_or_insert_default().begin = true;
            tab.compared = false;
        }
        if save && self.view.settings.is_none() {
            self.save_open_edit();
        }
        if next && self.has_tabs() {
            self.next_tab();
        }
        let page = self.page_open().map(str::to_owned);
        if escape && self.view.jumping.is_none() && page.is_some() {
            self.close_page();
            self.view.focus_input = true;
        } else if escape && self.view.jumping.is_none() && self.tasks_open() {
            self.leave_tasks();
            self.view.focus_input = true;
        } else if escape && (self.view.jumping.take().is_some() || self.view.noting.take().is_some()) {
            self.view.focus_input = true;
        } else if escape && !self.commands().is_empty() && self.view.settings.is_none() {
            self.view.dismissed = self.drafts.get(&self.current).cloned();
            self.view.focus_input = true;
        } else if escape && self.view.settings.is_none() && (self.view.completion.take().is_some() || self.view.find.take().is_some() || self.closes_usage() || self.closes_commit()) {
            self.view.focus_input = true;
        } else if escape && self.view.rename.take().is_none() && !self.leave_settings() && !self.leave_edit() && !self.close_file() && !self.cancel_edit() {
            self.stop();
        }

        let layout = self.config.layout.clone();
        let tiles = layout.panels == Panels::Tiles;
        // Tiles have a border and a gap around them, the other panels touch.
        let gap = if tiles { 8 } else { 0 };
        let tile = |outer: Margin| match tiles {
            true => panel(t.bg, t.line, Margin::ZERO).outer_margin(outer),
            false => Frame::new().fill(t.bg),
        };
        let more = if tiles { gap as f32 + 2.0 } else { 0.0 };
        let fixed = |p: Panel, size: f32, frame: Frame| p.exact_size(size).resizable(false).show_separator_line(false).frame(frame);
        let plain = Frame::new().fill(t.bg);
        if tiles {
            ui.painter().rect_filled(ui.max_rect(), 0.0, t.bg);
        }
        let to_left = Margin { left: gap, right: 0, top: gap, bottom: gap };
        let to_right = Margin { left: 0, right: gap, top: gap, bottom: gap };

        // The chats and the files stand next to the conversation, or the chats above it.
        let mut below = gap;
        match layout.chats {
            Chats::Left => {
                fixed(Panel::left("side"), self.side_width() + more, tile(to_left)).show(ui, |ui| self.side(ui));
            }
            Chats::Right => {
                fixed(Panel::right("side"), self.side_width() + more, tile(to_right)).show(ui, |ui| self.side(ui));
            }
            Chats::Top => {
                let outer = Margin { left: gap, right: gap, top: gap, bottom: 0 };
                fixed(Panel::top("tabs"), 40.0 + more, tile(outer)).show(ui, |ui| self.tabs(ui));
            }
            Chats::Hidden => {}
        }
        let page = self.page_open().map(str::to_owned);
        if let Some(id) = page {
            self.view.room = false;
            let main = tile(Margin { left: gap, right: gap, top: gap, bottom: gap });
            egui::CentralPanel::default().frame(main).show(ui, |ui| self.extension_page(ui, &id));
            return self.end_frame(ui);
        }
        if let Some(id) = self.beside_open().map(str::to_owned) {
            let all = ui.available_width();
            let p = Panel::right("beside").resizable(true).show_separator_line(!tiles).default_size((all * 0.55).round()).size_range(360.0..=(all - 400.0).max(360.0));
            p.frame(tile(to_right)).show(ui, |ui| self.extension_page(ui, &id));
        }
        // A small window has no room for the files.
        self.view.room = self.project().is_some() && ui.available_width() > FILES + 520.0;
        let around = |left, right| Margin { left, right, top: gap, bottom: gap };
        match layout.files {
            Files::Left if self.view.room => {
                fixed(Panel::left("files"), FILES + more, tile(around(gap, 0))).show(ui, |ui| self.files(ui));
            }
            Files::Right if self.view.room => {
                fixed(Panel::right("files"), FILES + more, tile(around(0, gap))).show(ui, |ui| self.files(ui));
            }
            _ => {}
        }
        if layout.status != Status::Hidden {
            let height = 26.0 + if tiles { 4.0 } else { 0.0 };
            fixed(Panel::bottom("status"), height, plain).show(ui, |ui| self.status_bar(ui));
            below = 0;
        }
        if layout.info {
            let outer = Margin { left: gap, right: gap, top: gap, bottom: below };
            fixed(Panel::bottom("info"), 106.0 + if tiles { f32::from(gap + below) + 2.0 } else { 0.0 }, tile(outer)).show(ui, |ui| self.info(ui));
            below = 0;
        }
        let main = tile(Margin { left: gap, right: gap, top: gap, bottom: below });
        egui::CentralPanel::default().frame(main).show(ui, |ui| {
            fixed(Panel::top("top"), 44.0, Frame::new()).show(ui, |ui| self.top_bar(ui));
            let tasks = self.tasks_open();
            let chat = self.view.settings.is_none() && !tasks;
            let empty = self.current_chat().is_none_or(|c| c.messages.is_empty());
            let file = chat && self.view.tabs.at.is_some();
            let middle = layout.input == Input::Center && empty && !file;
            if chat && self.has_tabs() {
                fixed(Panel::top("file_tabs"), 32.0, Frame::new()).show(ui, |ui| self.file_tabs(ui));
            }
            if chat && (layout.chats == Chats::Top || self.side_hidden()) {
                self.docks(ui, Some(self.column()));
            }
            if chat && !middle {
                let (p, margin) = match layout.input {
                    Input::Top => (Panel::top("composer_top"), Margin { left: 0, right: 0, top: 2, bottom: 12 }),
                    _ => (Panel::bottom("composer"), Margin { left: 0, right: 0, top: 6, bottom: 12 }),
                };
                let r = p
                    .resizable(false)
                    .show_separator_line(false)
                    .frame(Frame::new().inner_margin(margin))
                    .show(ui, |ui| self.composer(ui, layout.input != Input::Top));
                // It gets the height of the frame before. A long text that is put in at once would be cut until something moves.
                let (id, height) = (Id::unique("composer height"), r.response.rect.height());
                if ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or(id, 0.0), height) != height) {
                    ui.ctx().request_repaint();
                }
            }
            egui::CentralPanel::default().frame(Frame::new()).show(ui, |ui| {
                if self.view.settings.is_some() {
                    self.settings(ui);
                } else if tasks {
                    self.tasks_page(ui);
                } else if file {
                    self.page(ui);
                } else if !empty {
                    self.conversation(ui);
                } else {
                    if self.view.mode == Mode::Code {
                        self.start_session(ui, if middle { 0.12 } else { 0.22 });
                    } else {
                        welcome(ui, if middle { 0.24 } else { 0.36 }, &self.greeting(), &self.privacy());
                    }
                    if middle {
                        ui.add_space(22.0);
                        self.composer(ui, false);
                    }
                }
            });
        });
        self.write_note(ui);
        self.end_frame(ui);
    }

    /// What every page has: the box of Ctrl+K, and pictures that come later.
    fn end_frame(&mut self, ui: &mut Ui) {
        self.jump_box(ui);
        self.load_thumbnails();
        self.load_pictures();
        self.tell_panels();
    }

    /// The box for a note, below the line it is about.
    fn write_note(&mut self, ui: &mut Ui) {
        let t = t();
        let Some(mut n) = self.view.noting.take().filter(|_| self.view.settings.is_none()) else { return };
        let (mut add, mut remove) = (false, false);
        let known = self.noted().iter().any(|o| o.is_at(&n.note));
        let width = 460f32.min(ui.ctx().content_rect().width() - 40.0);
        let area = egui::Area::new(Id::unique("note")).order(egui::Order::Foreground).fixed_pos(n.at + vec2(24.0, 4.0)).constrain(true);
        let shown = area.show(ui.ctx(), |ui| {
            panel(t.raised, t.accent, Margin::symmetric(12, 10)).show(ui, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 6.0;
                let line = match n.note.to {
                    Some(to) => format!("{}  {} lines", n.note.place(), to + 1 - n.note.line),
                    None => format!("{}  {} {}", n.note.place(), n.note.kind, n.note.code.trim()),
                };
                ui.add(Label::new(elided(ui, &line, regular(t.small), t.muted, width)).selectable(false));
                let r = input(ui, &mut n.note.text, "a question, or what should be different here", width);
                if std::mem::take(&mut n.begin) {
                    r.request_focus();
                }
                add = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    add |= button(if known { "save note" } else { "add note" }).kind(Kind::Small).enabled(!n.note.text.trim().is_empty()).show(ui).clicked();
                    remove = known && button("remove").kind(Kind::Small).show(ui).clicked();
                    ui.add_space(4.0);
                    ui.add(Label::new(RichText::new("the model gets it with your next message").size(t.small).color(t.muted)).selectable(false).truncate());
                });
            });
        });
        // A click somewhere else ends it, and keeps what was written.
        let away = ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !shown.response.rect.contains(p)));
        if remove {
            n.note.text.clear();
        }
        if add || remove || away {
            n.note.text = n.note.text.trim().to_owned();
            self.note(n.note);
            ui.ctx().request_repaint();
        } else {
            self.view.noting = Some(n);
        }
    }

    /// The notes that go with the message. A click on one changes it.
    fn notes(&mut self, ui: &mut Ui) {
        if self.noted().is_empty() {
            return;
        }
        let t = t();
        let (mut change, mut gone) = (None, None);
        let height = 24.0;
        ui.spacing_mut().scroll.fade.strength = 0.0;
        ScrollArea::vertical().id_salt("notes").max_height(height * 5.0).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for note in self.noted() {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                let place = note.place();
                let response = ui.interact(r, ui.scope_id().with((&place, note.kind, &note.code)), Sense::click());
                response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, format!("note on {place}: {}", note.text)));
                if ui.rect_contains_pointer(r) {
                    ui.painter().rect_filled(r, t.radius * 0.6, t.surface);
                }
                ui.painter().rect_filled(Rect::from_min_size(pos2(r.left() + 10.0, r.top() + 5.0), vec2(2.0, height - 10.0)), 0.0, t.accent);
                let mut x = r.left() + 20.0;
                for (text, color) in [(&place, t.accent), (&note.text, t.ink)] {
                    let galley = elided(ui, text, regular(t.small), color, (r.right() - 30.0 - x).min(if *text == place { r.width() * 0.5 } else { f32::INFINITY }));
                    let next = x + galley.size().x + 10.0;
                    ui.painter().galley(pos2(x, r.center().y - galley.size().y / 2.0).round(), galley, color);
                    x = next;
                }
                let at = Rect::from_center_size(pos2(r.right() - 13.0, r.center().y), vec2(23.0, 23.0));
                let mut side = ui.new_child(egui::UiBuilder::new().id_salt(("no note", &place, note.kind, &note.code)).max_rect(at));
                if icon_button(Icon::Close, "remove the note").show(&mut side).clicked() {
                    gone = Some(Note { text: String::new(), ..note.clone() });
                } else if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    change = Some(Noting { note: note.clone(), at: r.left_top() - vec2(0.0, 110.0), begin: true });
                }
            }
        });
        if let Some(note) = gone {
            self.note(note);
        } else if change.is_some() {
            self.view.noting = change;
        }
    }

    /// The width of the text column.
    /// Where the words of a chat go.
    fn greeting(&self) -> String {
        greeting::line(&Local::now(), &self.config.user_name, self.view.greeting)
    }

    fn privacy(&self) -> String {
        let tools = if self.offered().is_empty() { "" } else { " Your extensions get what the model writes to their tools." };
        let web = match (self.config.web, self.config.search_address.trim().is_empty()) {
            (false, _) if tools.is_empty() => "Nothing you type leaves this computer.",
            (false, _) => "The web is off.",
            (_, true) => "The web is on: searches and page addresses go to exa.ai.",
            _ => "The web is on: searches go to your SearXNG server.",
        };
        format!("{web}{tools}")
    }

    fn web_switch(&mut self, ui: &mut Ui) {
        let on = self.config.web;
        let r = icon_button(Icon::Web, if on { "web on" } else { "web off" }).kind(if on { Kind::Dot } else { Kind::Quiet }).show(ui);
        let who = if self.config.search_address.trim().is_empty() { "exa.ai, a free service that also learns from them" } else { "your SearXNG server" };
        let about = match on {
            true => format!("The model may search. Searches go to {who}."),
            false => format!("Let the model search the web and read pages. Searches would go to {who}."),
        };
        if r.on_hover_text(about).clicked() {
            self.set_web(!on);
        }
    }

    fn cmd_switch(&mut self, ui: &mut Ui) {
        let on = self.config.cmd;
        let r = icon_button(Icon::Terminal, if on { "cmd on" } else { "cmd off" }).kind(if on { Kind::Dot } else { Kind::Quiet }).show(ui);
        let about = match on {
            true => "The model may run commands and Python, and never asks first: they have no internet, little time, and of your files only the tables in this chat.",
            false => "Let the model run commands and Python to calculate, instead of in its head. They have no internet, and of your files only the tables in this chat, so it never asks first.",
        };
        if r.on_hover_text(about).clicked() {
            self.set_cmd(!on);
        }
    }

    pub fn column(&self) -> f32 {
        t().column * [0.8, 1.0, 1.4, 100.0][self.config.layout.width as usize]
    }

    fn toggle_sidebar(&mut self) {
        let mut config = self.config.clone();
        match config.layout.chats {
            Chats::Hidden => (config.layout.chats, config.side_closed) = (Chats::Left, false),
            Chats::Top => config.layout.chats = Chats::Hidden,
            Chats::Left | Chats::Right => config.side_closed = !config.side_closed,
        }
        self.arrange(config);
    }

    /// Moves the panels, also for the settings that are open and not saved yet.
    pub fn arrange(&mut self, config: Config) {
        if let Some(c) = &mut self.view.settings {
            (c.layout, c.side_closed) = (config.layout.clone(), config.side_closed);
        }
        self.set_config(config);
    }

    fn toggle_files(&mut self) {
        let mut config = self.config.clone();
        config.layout.files = match config.layout.files {
            Files::Hidden => Files::Right,
            _ => Files::Hidden,
        };
        self.arrange(config);
    }

    pub fn sidebar(&mut self, ui: &mut Ui) {
        let t = t();
        ui.spacing_mut().item_spacing.y = 0.0;
        let width = t.sidebar - 20.0;
        Frame::new().inner_margin(Margin { left: 10, right: 0, top: 0, bottom: 0 }).show(ui, |ui| {
            ui.set_width(width);
            ui.add_space(10.0);
            ui.allocate_ui_with_layout(vec2(width, 24.0), Layout::left_to_right(Align::Center), |ui| {
                ui.set_min_height(24.0);
                ui.add_space(9.0);
                ui.add(Label::new(RichText::new("huli").font(bold(t.text)).color(t.ink)).selectable(false));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.mode_switch(ui));
            });
            ui.add_space(16.0);
            if button(self.new_label()).icon(Icon::Plus).kind(Kind::Row).width(width).show(ui).clicked() {
                self.open(None);
            }
            ui.add_space(4.0);
            input(ui, &mut self.view.search, "search", width);
            ui.add_space(4.0);
        });
        self.chat_list(ui);
    }

    fn new_label(&self) -> &'static str {
        if self.view.mode == Mode::Code { "new session" } else { "new chat" }
    }

    pub fn toggle_settings(&mut self) {
        if !self.leave_settings() {
            self.open_settings();
        }
    }

    /// The chats as tabs, for the layouts without a sidebar.
    fn tabs(&mut self, ui: &mut Ui) {
        let t = t();
        let edge = ui.max_rect();
        if self.config.layout.panels == Panels::Lines {
            ui.painter().hline(edge.x_range(), edge.bottom() - 0.5, Stroke::new(1.0, t.line));
        }
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.add_space(10.0);
            let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
            fox(ui.painter(), r);
            ui.add_space(6.0);
            ui.allocate_ui_with_layout(vec2(92.0, 30.0), Layout::right_to_left(Align::Center), |ui| self.mode_switch(ui));
            ui.add_space(8.0);
            self.all_chats(ui);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.add_space(10.0);
                if icon_button(Icon::Sliders, "settings").show(ui).clicked() {
                    self.toggle_settings();
                }
                self.news_menu(ui);
                self.tasks_button(ui);
                self.extension_menus(ui);
                if icon_button(Icon::Plus, self.new_label()).show(ui).clicked() {
                    self.open(None);
                }
                ui.add_space(6.0);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    self.tab_list(ui);
                });
            });
        });
    }

    fn pinned_first(&self) -> impl Iterator<Item = &Chat> {
        self.chats.iter().filter(|c| c.pinned).chain(self.chats.iter().filter(|c| !c.pinned))
    }

    /// As many of the newest chats as fit, and always the open one.
    fn tab_list(&mut self, ui: &mut Ui) {
        let t = t();
        let width = 150.0;
        let fit = ((ui.available_width() / width).floor() as usize).max(1);
        let mut shown: Vec<(String, String)> = self.pinned_first().filter(|c| self.fits(c)).take(fit).map(|c| (c.id.clone(), c.title.clone())).collect();
        if let Some(c) = self.current_chat().filter(|c| shown.iter().all(|(id, _)| *id != c.id)) {
            shown.pop();
            shown.push((c.id.clone(), c.title.clone()));
        }
        for (id, title) in shown {
            let on = self.current.as_deref() == Some(&id);
            let (r, response) = ui.allocate_exact_size(vec2(width, 30.0), Sense::click());
            response.widget_info(|| WidgetInfo::selected(egui::Role::Tab, true, on, &title));
            let color = if on || response.hovered() { t.ink } else { t.muted };
            let title = if self.is_active(&id) || self.is_running(&id) { format!("… {title}") } else { title };
            let galley = elided(ui, &title, regular(t.small), color, width - 20.0);
            if on {
                ui.painter().rect_filled(r, t.radius * 0.6, t.surface);
                ui.painter().hline(r.x_range().shrink(t.radius), r.bottom() - 0.5, Stroke::new(1.0, t.accent));
            }
            ui.painter().galley(pos2(r.left() + 10.0, r.center().y - galley.size().y / 2.0).round(), galley, color);
            if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                self.open(Some(id));
            }
        }
    }

    /// The whole list with search, rename and delete in a menu.
    fn all_chats(&mut self, ui: &mut Ui) {
        let t = t();
        let r = icon_button(Icon::Chats, "all chats").show(ui);
        let open = self.current.clone();
        egui::Popup::menu(&r)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .gap(6.0)
            .frame(panel(t.surface, t.line, Margin { left: 0, right: 0, top: 10, bottom: 4 }))
            .show(|ui| {
                ui.set_width(t.sidebar);
                ui.set_height(380.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                Frame::new().inner_margin(Margin { left: 10, right: 0, top: 0, bottom: 4 }).show(ui, |ui| {
                    input(ui, &mut self.view.search, "search", t.sidebar - 20.0);
                });
                self.chat_list(ui);
                if self.current != open {
                    ui.close();
                }
            });
    }

    /// The files of the project. A click opens a folder, or shows a file.
    fn files(&mut self, ui: &mut Ui) {
        let t = t();
        let edge = ui.max_rect();
        if self.config.layout.panels == Panels::Lines {
            let x = if self.config.layout.files == Files::Right { edge.left() + 0.5 } else { edge.right() - 0.5 };
            ui.painter().vline(x, edge.y_range(), Stroke::new(1.0, t.line));
        }
        self.git(); // looks for the files too
        let Some(folder) = self.project().cloned() else { return };
        let width = FILES - 1.0;
        let (r, response) = ui.allocate_exact_size(vec2(width, 44.0), Sense::hover());
        let name = folder.file_name().map_or_else(|| short(&folder), |n| n.to_string_lossy().into_owned());
        let galley = elided(ui, &name, bold(t.small), t.accent, width - 32.0);
        ui.painter().galley(pos2(r.left() + 16.0, r.center().y - galley.size().y / 2.0).round(), galley, t.accent);
        response.on_hover_text(folder.display().to_string());
        let Some((_, files)) = self.listed.as_ref().filter(|(f, _)| *f == folder) else { return };
        if files.is_empty() {
            Frame::new().inner_margin(Margin::symmetric(16, 0)).show(ui, |ui| text(ui, "no files yet", t.small, t.muted));
            return;
        }
        let rows = self.view.tree.take().unwrap_or_else(|| tree::rows(files, &self.view.folders_open));
        let shown = self.view.tabs.shown().map(|o| o.path.clone());
        let (mut opened, mut mentioned, mut keep) = (None, None, false);
        ui.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::vertical().id_salt(("files", &folder)).auto_shrink(false).show_rows(ui, 24.0, rows.len(), |ui, range| {
            for row in &rows[range] {
                let (r, _) = ui.allocate_exact_size(vec2(width, 24.0), Sense::hover());
                let r = r.shrink2(vec2(8.0, 0.0));
                let response = ui.interact(r, Id::unique(("file", &row.path)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                let on = shown.as_ref() == Some(&row.path);
                response.widget_info(|| WidgetInfo::selected(egui::Role::TreeItem, true, on || row.open, &row.path));
                let hot = ui.rect_contains_pointer(r);
                if on || hot {
                    ui.painter().rect_filled(r, t.radius * 0.6, t.surface);
                }
                let place = if row.folder { format!("{}/", row.path) } else { row.path.clone() };
                let change = self.changes.iter().find(|c| c.touches(&place));
                let x = r.left() + 8.0 + row.depth as f32 * 12.0;
                if row.folder {
                    let icon = Rect::from_center_size(pos2(x + 5.0, r.center().y), vec2(10.0, 10.0));
                    (if row.open { Icon::Down } else { Icon::Right }).paint(ui.painter(), icon, t.muted);
                }
                let color = match change {
                    Some(c) if !row.folder => if c.new { t.added } else { t.warning },
                    _ if on || hot || row.folder => t.ink,
                    _ => t.muted,
                };
                let x = x + 16.0;
                let galley = elided(ui, row.name(), regular(t.small), color, r.right() - x - 26.0);
                ui.painter().galley(pos2(x, r.center().y - galley.size().y / 2.0).round(), galley, color);
                if row.folder && change.is_some() {
                    ui.painter().circle_filled(pos2(r.right() - 12.0, r.center().y), 2.5, t.warning);
                }
                if hot && !row.folder {
                    let at = Rect::from_center_size(pos2(r.right() - 13.0, r.center().y), vec2(23.0, 23.0));
                    let mut side = ui.new_child(egui::UiBuilder::new().id_salt(("mention", &row.path)).max_rect(at));
                    if icon_button(Icon::Plus, "mention in the message").show(&mut side).clicked() {
                        mentioned = Some(row.path.clone());
                    }
                }
                if response.clicked() {
                    opened = Some((row.path.clone(), row.folder));
                }
                keep |= response.double_clicked();
            }
        });
        self.view.tree = Some(rows);
        if let Some(path) = mentioned {
            self.mention(&path);
        } else if let Some((path, true)) = opened {
            if !self.view.folders_open.remove(&path) {
                self.view.folders_open.insert(path);
            }
            self.view.tree = None;
            self.view.focus_input = true;
        } else if let Some((path, _)) = opened {
            self.show_file(path.clone(), None);
            if keep {
                self.view.tabs.keep(&path);
            }
        }
    }

    /// A file of the project, to read it.
    fn page(&mut self, ui: &mut Ui) {
        let t = t();
        let Some(at) = self.view.tabs.at else { return };
        let mut find = self.view.find.take();
        let Some(Tab { path, page, since, compared: was, .. }) = self.view.tabs.all.get(at) else { return };
        let (mut edit, mut mention, mut full) = (None, false, self.view.full);
        let (mut outside, mut save, mut opened) = (false, false, None);
        let opener = self.opener_of(path);
        let own = self.edit_of(path);
        let (pencil, unsaved) = own.map_or((false, false), |e| (e.on, e.is_unsaved()));
        let changing = pencil || unsaved;
        // What the search looks through while the file is being changed.
        let newest = own.filter(|_| changing).map(|e| (egui::util::hash(&e.text), e.searched));
        let program = self.config.editor.split_whitespace().next().map(|p| format!("open in {}", p.rsplit('/').next().unwrap_or(p)));
        let (was, mut compared) = (*was, *was);
        // How many further the mark moves, and whether it has to be in sight again.
        let mut step = None;
        let sight = self.view.in_sight.clone();
        let mut in_sight = 0..0;
        let mut notes = Notes { all: self.noted().to_vec(), picked: None, picture: None };
        let mut marking = self.view.marking;
        let writing = self.view.noting.as_ref().map(|n| n.note.clone());
        let around = Frame::new().inner_margin(Margin { left: 20, right: 20, top: 4, bottom: 4 });
        around.show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 6.0);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
                if let Some(raw) = write::raw(page) {
                    edit = write::lock_or_pencil(ui, pencil, self.no_edit(path, raw));
                    ui.add_space(4.0);
                }
                if unsaved {
                    save = button("save").icon(Icon::Check).kind(Kind::Small).show(ui).on_hover_text("ctrl+s").clicked();
                }
                if let Some(name) = &program {
                    outside = button(name).icon(Icon::Link).kind(Kind::Quiet).show(ui).on_hover_text("your own editor, from the settings").clicked();
                }
                if let Some((id, name)) = &opener
                    && button(name).named(&format!("show in {name}")).icon(Icon::Play).kind(Kind::Quiet).show(ui).on_hover_text("show this file in the extension").clicked()
                {
                    opened = Some(id.clone());
                }
                mention = button("mention").icon(Icon::Plus).kind(Kind::Quiet).show(ui).on_hover_text("name this file in your message").clicked();
                let facts = match page {
                    Some(Ok(Shown::Text(p))) => {
                        markdown::copy_button(ui, &p.text);
                        let text = own.filter(|_| changing).map_or(&p.text, |e| &e.text);
                        match &mut find {
                            Some(f) => {
                                if newest.is_some_and(|(now, known)| known != Some(now)) {
                                    f.found = None;
                                }
                                step = find_box(ui, f, text, sight.start);
                            }
                            None if button("find").kind(Kind::Quiet).show(ui).on_hover_text("ctrl+f").clicked() => {
                                find = Some(Find { begin: true, ..Default::default() });
                                compared = false;
                            }
                            None => {}
                        }
                        let changed = |sign| p.changes.iter().filter(|l| l.0 == sign).count();
                        if !p.changes.is_empty() && !changing {
                            let label = format!("changes +{} -{}", changed('+'), changed('-'));
                            let b = button(&label).kind(if compared { Kind::On } else { Kind::Quiet });
                            if b.show(ui).on_hover_text(if since.is_some() { "what has changed since your question" } else { "what is different from the last commit" }).clicked() {
                                compared = !compared;
                                find = None;
                            }
                        }
                        match if changing { text.lines().count() } else { p.lines.len() } {
                            _ if unsaved => "not saved".into(),
                            1 => "1 line".into(),
                            n => format!("{n} lines"),
                        }
                    }
                    Some(Ok(Shown::Picture { size: (w, h), bytes, .. })) => format!("{w} × {h} · {}", weight(*bytes)),
                    _ => String::new(),
                };
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    let width = facts.chars().count() as f32 * t.small * 0.62 + 16.0;
                    let galley = elided(ui, path, regular(t.text), t.ink, ui.available_width() - width);
                    ui.add(Label::new(galley).selectable(false));
                    ui.add(Label::new(RichText::new(facts).size(t.small).color(t.muted)).selectable(false).truncate());
                });
            });
            let p = match page {
                Some(Ok(Shown::Text(p))) => p,
                Some(Ok(Shown::Picture { texture, size, clear, .. })) => {
                    picture(ui, path, texture, *size, *clear, &mut full);
                    return;
                }
                Some(Err(e)) => {
                    text(ui, e, t.text, t.muted);
                    return;
                }
                None => return,
            };
            if changing {
                return;
            }
            if compared && !p.changes.is_empty() {
                let height = ui.available_height() - 2.0;
                ui.scope(|ui| {
                    show_scroll_bars(ui);
                    notes.diff(ui, path, &p.changes, height);
                });
                return;
            }
            let found = find.as_ref().and_then(|f| f.found.as_deref()).unwrap_or_default();
            let marked = find.as_ref().map_or(0, |f| f.at);
            panel(t.surface, t.line, Margin::same(1)).show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                show_scroll_bars(ui);
                let (height, letter) = ((t.text * t.line_height).round(), t.text * 0.6);
                let digits = p.lines.len().to_string().len();
                let width = (digits + 3 + p.width) as f32 * letter + 24.0;
                let mut area = ScrollArea::both().id_salt(("page", path)).auto_shrink(false);
                if let Some((line, place)) = found.get(marked).filter(|_| step.is_some()) {
                    let room = ui.available_size();
                    if !(sight.start..sight.end.saturating_sub(2)).contains(line) {
                        area = area.vertical_scroll_offset((*line as f32 * height - room.y / 2.0).max(0.0));
                    }
                    let start = p.text[..place.start].rfind('\n').map_or(0, |i| i + 1);
                    let x = (digits + 2 + p.text[start..place.end].chars().count()) as f32 * letter + 12.0;
                    area = area.horizontal_scroll_offset(if x > room.x - 40.0 { x - room.x / 2.0 } else { 0.0 });
                }
                area.show_rows(ui, height, p.lines.len(), |ui, range| {
                    in_sight = range.clone();
                    ui.set_min_width(width);
                    // The numbers take notes: a click for one line, a pull for several.
                    let top = ui.cursor().min;
                    let numbers = Rect::from_min_size(top, vec2((digits + 1) as f32 * letter + 12.0, range.len() as f32 * height));
                    let pull = ui.interact(numbers, ui.scope_id().with("numbers"), Sense::click_and_drag());
                    pull.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, "line numbers"));
                    let at = |y: f32| (range.start + ((y - top.y).max(0.0) / height) as usize).min(range.end - 1);
                    let now = pull.interact_pointer_pos().or(pull.hover_pos()).map(|p| at(p.y));
                    if let Some(now) = now.filter(|_| pull.is_pointer_button_down_on()) {
                        marking = Some((marking.map_or(now, |m| m.0), now));
                    } else if let Some((a, b)) = marking.take() {
                        let (from, to) = (a.min(b), a.max(b));
                        let known = notes.all.iter().find(|n| from == to && n.path == *path && n.covers(from + 1, p.line(from)));
                        let code = || (from..=to).map(|i| p.line(i)).collect::<Vec<_>>().join("\n");
                        let note = known.cloned().unwrap_or_else(|| Note::about(path, from + 1, to + 1, code()));
                        let below = top.y + (to + 1).saturating_sub(range.start) as f32 * height;
                        notes.picked = Some(Noting { note, at: pos2(ui.clip_rect().left(), below), begin: true });
                    }
                    let hot = now.filter(|_| marking.is_none());
                    if hot.is_some() {
                        let pull = pull.on_hover_cursor(CursorIcon::PointingHand);
                        if writing.is_none() {
                            pull.on_hover_text_at_pointer("click or drag to write a note");
                        }
                    }
                    for i in range.clone() {
                        let noted = notes.all.iter().chain(&writing).any(|n| n.path == *path && n.covers(i + 1, p.line(i)));
                        let pulled = marking.is_some_and(|(a, b)| (a.min(b)..=a.max(b)).contains(&i));
                        if noted || pulled || hot == Some(i) {
                            let row = Rect::from_min_size(pos2(ui.clip_rect().left(), top.y + (i - range.start) as f32 * height), vec2(ui.clip_rect().width(), height));
                            let color = if noted || pulled { t.accent } else { t.muted };
                            ui.painter().rect_filled(row, 0.0, color.gamma_multiply(0.14));
                            ui.painter().rect_filled(row.with_max_x(row.left() + 2.0), 0.0, color);
                        }
                        ui.horizontal(|ui| {
                            ui.set_min_height(height);
                            ui.add_space(12.0);
                            let number = RichText::new(format!("{:>digits$}  ", i + 1)).font(regular(t.text)).color(t.muted);
                            ui.add(Label::new(number).selectable(false));
                            let first = found.partition_point(|(line, _)| *line < i);
                            let here = found[first..].iter().take_while(|(line, _)| *line == i).enumerate();
                            let here: Vec<_> = here.map(|(n, (_, r))| (r.clone(), first + n == marked)).collect();
                            ui.add(Label::new(line_job(p, i, &here)).extend());
                        });
                    }
                });
            });
        });
        self.view.focus_input |= compared != was && find.is_none();
        let (path, raw) = (path.clone(), write::raw(page).map(str::to_owned).filter(|_| edit.is_some()));
        if changing {
            let none = Vec::new();
            let found = find.as_ref().and_then(|f| f.found.as_ref()).unwrap_or(&none);
            let chosen = find.as_ref().map_or(0, |f| f.at);
            // It lies where the locked file was: one gap of 6 below the line with the name, and not two margins.
            ui.add_space(-ui.spacing().item_spacing.y - 2.0);
            around.show(ui, |ui| self.edit_page(ui, &path, found, chosen, step.is_some()));
            self.searched(&path, newest.map(|(now, _)| now).filter(|_| find.is_some()));
        }
        self.view.find = find;
        self.view.in_sight = in_sight;
        self.view.marking = marking;
        if notes.picked.is_some() {
            self.view.noting = notes.picked;
        }
        self.view.full = full;
        if let Some(tab) = self.view.tabs.all.get_mut(at) {
            tab.compared = compared;
        }
        if mention {
            self.mention(&path);
        }
        if save {
            self.save_edit(&path);
        }
        if let (Some(on), Some(raw)) = (edit, raw) {
            self.set_edit(&path, &raw, on);
        }
        if let Some(id) = opened {
            let file = self.project().map_or_else(|| path.clone().into(), |p| p.join(&path));
            self.hand_over(&id, serde_json::json!({"event": "file", "file": file}));
        }
        if outside {
            self.open_in_editor(path);
        }
    }

    /// Numbers about the chat and the model, next to each other.
    fn info(&mut self, ui: &mut Ui) {
        let t = t();
        let edge = ui.max_rect();
        if self.config.layout.panels == Panels::Lines {
            ui.painter().hline(edge.x_range(), edge.top() + 0.5, Stroke::new(1.0, t.line));
        }
        let s = &self.snapshot;
        let chat = self.current_chat();
        let messages = chat.map_or(&[][..], |c| &c.messages);
        let used = chat.map_or(0, |c| c.context().0);
        let last = messages.iter().rev().find(|m| m.role == Role::Assistant && m.tokens > 0);
        let written: u64 = messages.iter().map(|m| m.tokens).sum();
        let questions = messages.iter().filter(|m| m.role == Role::User && m.tools.is_empty()).count();
        // Each value, with how full it is if it has an end.
        type Line = (&'static str, String, Option<f32>);
        let line = |name, value: String| -> Line { (name, value, None) };
        let mut context = vec![
            ("used", format!("{} of {}", count(used), count(s.ctx)), Some(used as f32 / s.ctx.max(1) as f32)),
            line("auto compact", percent(self.config.auto_compact)),
        ];
        context.extend(s.cached.map(|(known, all)| line("from cache", format!("{}%", known * 100 / all))));
        let mut now = vec![line("questions", questions.to_string()), line("tokens written", count(written))];
        now.extend(last.map(|m| line("speed", format!("{:.1} tok/s", m.per_second))));
        let (mut model, mut memory) = (Vec::new(), Vec::new());
        if s.online() {
            model.push(line("name", s.model.clone()));
            if s.model_size > 0 {
                model.push(line("size", format!("{:.1} GB", s.model_size as f64 / 1024f64.powi(3))));
            }
            model.push(line("reads", inputs(s.images).to_owned()));
            if let Some((used, total)) = s.vram {
                let value = format!("{:.1} of {:.1} GB", used as f64 / 10.0, total as f64 / 10.0);
                memory.push(("vram", value, Some(used as f32 / total.max(1) as f32)));
            }
            memory.extend(s.experts_pct.map(|p| line("experts in vram", format!("{p}%"))));
            memory.extend(s.mtp.map(|n| line("mtp", mtp(n))));
        } else {
            model.push(line("server", "off".into()));
        }
        let mut replies = vec![line("thinking", self.thinking().name()), line("temperature", format!("{:.2}", self.config_for(self.current.as_deref()).temperature))];
        replies.extend(last.map(|m| line("first word after", duration(m.ttft_ms))));
        let mut columns = vec![("context", context), ("chat", now), ("model", model), ("memory", memory), ("replies", replies)];
        columns.retain(|(_, lines)| !lines.is_empty());

        let gap = 32.0;
        let n = columns.len() as f32;
        let width = ((edge.width() - 38.0 - gap * (n - 1.0)) / n).floor().max(150.0);
        ScrollArea::horizontal().id_salt("info").auto_shrink(false).show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                ui.add_space(19.0);
                for (heading, lines) in columns {
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.add_space(10.0);
                        ui.add(Label::new(RichText::new(heading).font(bold(t.small)).color(t.accent)).selectable(false));
                        ui.add_space(2.0);
                        for (name, value, full) in lines {
                            let (r, response) = ui.allocate_exact_size(vec2(width, 22.0), Sense::hover());
                            response.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, format!("{name}: {value}")));
                            let name = elided(ui, name, regular(t.small), t.muted, width);
                            let value = elided(ui, &value, regular(t.small), t.ink, width - name.size().x - 12.0);
                            let y = |g: &egui::Galley| r.center().y - g.size().y / 2.0;
                            ui.painter().galley(pos2(r.right() - value.size().x, y(&value)).round(), value, t.ink);
                            ui.painter().galley(pos2(r.left(), y(&name)).round(), name, t.muted);
                            if let Some(full) = full {
                                let bar = Rect::from_min_max(pos2(r.left(), r.bottom() - 2.0), r.max);
                                ui.painter().rect_filled(bar, 0.0, t.line);
                                ui.painter().rect_filled(bar.with_max_x(bar.left() + width * full.clamp(0.0, 1.0)), 0.0, t.accent);
                            }
                        }
                    });
                }
            });
        });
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
            if !on && self.chats.iter().any(|c| c.unread && c.errand.is_none() && c.folder.is_some() == (mode == Mode::Code)) {
                ui.painter().circle_filled(pos2(r.right() + 5.0, r.top() + 6.0), 2.5, t.accent);
            }
            if response.clicked() {
                self.set_mode(mode);
            }
        }
    }

    fn chat_list(&mut self, ui: &mut Ui) {
        let t = t();
        let find = self.view.search.trim().to_lowercase();
        let code = self.view.mode == Mode::Code;
        let done = self.view.hits.look(&find, self.chats.iter().filter(|c| c.folder.is_some() == code), Duration::from_millis(5));
        if !done {
            ui.ctx().request_repaint();
        }
        let found = |c: &&Chat| {
            let folder = c.project().map(|p| short(p)).unwrap_or_default();
            find.is_empty() || c.title.to_lowercase().contains(&find) || folder.to_lowercase().contains(&find) || self.view.hits.hit(&c.id).is_some()
        };
        let shown = self.pinned_first().filter(|c| self.fits(c)).filter(found);
        // Chats are listed by day, sessions by project, and pinned ones above all others.
        let mut rows: Vec<(String, String, String)> = shown
            .map(|c| {
                let heading = if c.pinned { "pinned".to_owned() } else { c.project().map_or_else(|| day(c.updated).to_owned(), |p| short(p)) };
                (c.id.clone(), c.title.clone(), heading)
            })
            .collect();
        if code {
            let mut order: Vec<String> = Vec::new();
            for (.., folder) in &rows {
                if !order.contains(folder) {
                    order.push(folder.clone());
                }
            }
            rows.sort_by_key(|(.., folder)| order.iter().position(|f| f == folder));
        }
        if rows.is_empty() {
            let note = match (find.is_empty(), code) {
                (true, true) => "no sessions yet",
                (true, false) => "no chats yet",
                _ if !done => "searching…",
                _ => "nothing found",
            };
            Frame::new().inner_margin(Margin { left: 19, right: 12, top: 12, bottom: 0 }).show(ui, |ui| {
                text(ui, note, t.small, t.muted);
            });
            return;
        }
        ScrollArea::vertical().id_salt("chats").auto_shrink(false).show(ui, |ui| {
            let mut above = String::new();
            for (id, title, heading) in rows {
                if heading != above {
                    let (r, _) = ui.allocate_exact_size(vec2(t.sidebar - 1.0, 33.0), Sense::hover());
                    let at = pos2(r.left() + 19.0, r.bottom() - 4.0);
                    let galley = elided(ui, &heading, regular(t.label), t.muted, t.sidebar - 32.0);
                    ui.painter().galley(at - vec2(0.0, galley.size().y), galley, t.muted);
                    above = heading;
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
        let hit = self.view.hits.hit(id).cloned();
        let (row, _) = ui.allocate_exact_size(vec2(t.sidebar - 1.0, if hit.is_some() { 48.0 } else { 31.0 }), Sense::hover());
        let whole = row.shrink2(vec2(10.0, 0.5));
        if !ui.is_rect_visible(whole) {
            return;
        }
        // The title and the buttons are in the first line.
        let row = whole.with_max_y(whole.top() + 30.0);
        let response = ui.interact(whole, Id::unique(("chat", id)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, title));
        let on = self.current.as_deref() == Some(id);
        let hot = ui.rect_contains_pointer(whole);
        if on || hot {
            ui.painter().rect_filled(whole, t.radius * 0.6, t.surface);
        }
        if let Some(h) = &hit {
            let mut job = egui::text::LayoutJob::default();
            for (part, color) in h.text.iter().zip([t.muted, t.accent, t.muted]) {
                job.append(part, 0.0, egui::TextFormat::simple(regular(t.label), color));
            }
            job.wrap = egui::text::TextWrapping::truncate_at_width(whole.width() - 18.0);
            let galley = ui.fonts_mut(|f| f.layout_job(job));
            ui.painter().galley(pos2(whole.left() + 9.0, row.bottom() - 4.0).round(), galley, t.muted);
        }
        let confirm = self.view.confirm.as_deref() == Some(id);
        let (new, task) = self.chats.iter().find(|c| c.id == id).map_or((false, false), |c| (c.unread && !on, c.errand.is_some()));
        let state = match (self.is_active(id) || self.is_running(id) || self.is_prepared(id), self.is_waiting(id)) {
            _ if self.is_asking(id) => "asks",
            (true, _) => "…",
            (_, true) => "waiting",
            _ if task && !new => "review",
            _ => "",
        };
        let unread = state.is_empty() && new;
        let buttons = if confirm { 108.0 } else if hot { 78.0 } else if unread { 16.0 } else { state.chars().count() as f32 * 7.5 };
        let color = if on || hot || unread { t.ink } else { t.muted };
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
            let pinned = self.chats.iter().any(|c| c.id == id && c.pinned);
            if icon_button(Icon::Pin, if pinned { "unpin chat" } else { "pin chat" }).show(&mut side).clicked() {
                self.pin(id);
                self.view.focus_input = true;
            }
        } else if !state.is_empty() {
            side.add(Label::new(RichText::new(state).size(t.label).color(t.muted)).selectable(false));
        } else if unread {
            let (r, dot) = side.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
            dot.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, "new reply"));
            side.painter().circle_filled(r.center(), 3.0, t.accent);
        }
        if response.clicked() {
            self.open(Some(id.to_owned()));
            if let Some(h) = hit {
                self.view.found = Some((h.message, h.down));
                self.view.jump = true;
                self.view.follow = false;
            }
        } else if response.clicked() {
            self.leave_settings();
        }
    }

    fn top_bar(&mut self, ui: &mut Ui) {
        let hidden = self.config.layout.chats == Chats::Hidden;
        let closed = self.config.side_closed && self.config.layout.chats != Chats::Top;
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.add_space(10.0);
            if hidden && icon_button(Icon::Side, "show sidebar").show(ui).clicked() {
                self.toggle_sidebar();
            }
            if (hidden || closed) && icon_button(Icon::Plus, self.new_label()).show(ui).clicked() {
                self.open(None);
            }
            if self.snapshot.online() {
                self.model_menu(ui);
            } else if self.server.is_some() {
                self.stop_button(ui, Kind::Small);
            } else {
                self.start_button(ui);
            }
            let chat = self.current_chat().filter(|_| !self.tasks_open());
            if let Some((folder, project, copy)) = chat.and_then(|c| Some((c.folder.clone()?, short(c.project()?), c.errand.is_some()))) {
                let git = self.git().filter(|_| !copy);
                let label = if copy { format!("{project} · a copy") } else { project };
                // The path gives way to the branch.
                let free = ui.available_width() - 330.0;
                let branch = self.branch.as_ref().filter(|_| git.is_some()).map(|b| {
                    let (label, color) = (format!("· {}", b.short()), if b.name.is_empty() { t().warning } else { t().muted });
                    (elided(ui, &label, regular(t().small), color, (free - 46.0).clamp(90.0, 220.0)), label, color, b.about())
                });
                let taken = branch.as_ref().map_or(0.0, |(g, ..)| g.size().x + 6.0);
                let galley = elided(ui, &label, regular(t().small), t().muted, (free - taken).clamp(40.0, 360.0));
                let (r, response) = ui.allocate_exact_size(galley.size(), Sense::hover());
                response.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, &label));
                ui.painter().galley(r.min, galley, t().muted);
                response.on_hover_text(folder.display().to_string());
                if let Some((galley, label, color, about)) = branch {
                    let (r, response) = ui.allocate_exact_size(galley.size(), Sense::hover());
                    response.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, &label));
                    ui.painter().galley(r.min, galley, color);
                    response.on_hover_text(about);
                }
                if let Some((note, about)) = git.and_then(|g| Some((g.short()?, g.warning()?))) {
                    let color = if git == Some(Git::Missing) { t().warning } else { t().muted };
                    let note = RichText::new(format!("· {note}")).size(t().small).color(color);
                    let commits = self.can_commit();
                    let r = ui.add(Label::new(note).selectable(false).sense(if commits { Sense::click() } else { Sense::hover() }));
                    if commits && r.clone().on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        self.toggle_commit();
                    }
                    r.on_hover_text(if commits { format!("{about} A click lets you do that here.") } else { about });
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(12.0);
                if self.view.room {
                    let shown = self.config.layout.files != Files::Hidden;
                    if icon_button(Icon::Folder, if shown { "hide files" } else { "show files" }).show(ui).clicked() {
                        self.toggle_files();
                    }
                }
                self.context_button(ui);
                self.notice(ui);
            });
        });
    }

    /// How full the context of the session is, with a button to make room.
    fn context_button(&mut self, ui: &mut Ui) {
        let (used, about) = self.current_chat().filter(|c| c.folder.is_some()).map_or((0, false), |c| c.context());
        let ctx = self.snapshot.ctx;
        if used == 0 || ctx == 0 || self.view.settings.is_some() || self.tasks_open() {
            return;
        }
        let ready = self.can_send() && self.can_compact();
        let b = button("compact").kind(Kind::Small).enabled(ready).show(ui);
        if b.on_hover_text("summarize the older messages, to make room").clicked() {
            self.compact(String::new());
        }
        let share = (used * 100).div_ceil(ctx).min(100);
        let color = if share >= 70 { t().warning } else { t().muted };
        let label = format!("context {}{share}%", if about { "~" } else { "" });
        let r = ui.add(Label::new(RichText::new(label).size(t().small).color(color)).selectable(false).sense(Sense::click()));
        if r.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("see what fills it").clicked() {
            self.view.usage = !self.view.usage;
        }
    }

    /// Starts the server. With several programs it names the one that was used last, and has a list of the others.
    fn start_button(&mut self, ui: &mut Ui) {
        let others = process::others(&self.config);
        let label = if others.is_empty() { "start server".to_owned() } else { format!("start {}", process::name(&self.config.server_command)) };
        if button(&label).icon(Icon::Power).kind(Kind::Small).show(ui).clicked() {
            self.start_server();
        }
        if others.is_empty() {
            return;
        }
        let r = icon_button(Icon::Down, "start another model").show(ui);
        egui::Popup::menu(&r).gap(2.0).frame(panel(t().surface, t().line, Margin::same(6))).show(|ui| {
            ui.set_width(260.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            for p in &others {
                let label = format!("start {}", process::name(p));
                if button(&label).icon(Icon::Power).kind(Kind::Row).width(260.0).show(ui).on_hover_text(p).clicked() {
                    self.switch_server(p);
                }
            }
        });
    }

    pub fn stop_button(&mut self, ui: &mut Ui, kind: Kind) {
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
            _ if self.reloading => ("loading the model…".into(), false),
            (_, State::Loading) => ("loading the model…".into(), false),
            _ => match &self.said {
                Some((what, at)) if at.elapsed() < SAID => {
                    ui.ctx().request_repaint_after(SAID - at.elapsed());
                    (what.to_string(), false)
                }
                _ => return,
            },
        };
        let color = if bad { t.error } else { t.muted };
        let galley = elided(ui, &message, regular(t.small), color, ui.available_width() - 22.0);
        let (rect, r) = ui.allocate_exact_size(galley.size() + vec2(20.0, 8.0), Sense::click());
        r.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, &message));
        if bad {
            ui.painter().rect(rect, t.radius * 0.6, t.error.gamma_multiply(0.09), Stroke::new(1.0, t.error), egui::StrokeKind::Inside);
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
            if let Some(n) = s.mtp.filter(|n| *n > 0) {
                facts.push(format!("mtp {n}"));
            }
            if s.state == State::Unloaded {
                facts.push("not in memory".into());
            }
            Frame::new().inner_margin(Margin::symmetric(10, 4)).show(ui, |ui| {
                text(ui, facts.join(" · "), t.small, t.muted);
                text(ui, format!("reads {}", inputs(s.images)), t.small, t.muted);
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
            let can = self.can_switch();
            for p in process::others(&self.config) {
                let label = format!("switch to {}", process::name(&p));
                let tip = match self.server {
                    None => "Huli did not start this server, so it does not stop it. Stop it where you started it.",
                    _ if can => "Stops this server and starts the other one.",
                    _ => "Possible once the reply is complete.",
                };
                if button(&label).icon(Icon::Retry).kind(Kind::Row).width(260.0).enabled(can).show(ui).on_hover_text(tip).clicked() {
                    self.switch_server(&p);
                }
            }
        });
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        let t = t();
        let full = self.config.layout.status == Status::Full;
        let s = &self.snapshot;
        let last = self.current_chat().and_then(|c| c.messages.iter().rev().find(|m| m.role == Role::Assistant));
        let context = self.current_chat().map_or((0, false), |c| c.context());
        let live = self.active.as_ref().filter(|a| Some(&a.chat) == self.current.as_ref() && a.summary.is_none()).and_then(|a| self.speed(a));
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
        let thinks = self.active.as_ref().is_some_and(|a| Some(&a.chat) == self.current.as_ref() && a.first.is_some() && a.calling.is_empty() && a.summary.is_none())
            && last.is_some_and(|m| m.text.is_empty());
        let state = match s.state {
            _ if self.active.as_ref().is_some_and(|a| !a.questions.is_empty()) => "waits for your answer",
            _ if self.current.as_deref().is_some_and(|id| self.is_running(id)) => "running",
            State::Unknown => "connecting",
            State::Offline if self.server.is_some() => "server starting",
            State::Offline => "server off",
            State::Unloaded => "model unloaded",
            State::Loading => "loading model",
            State::Reading => "reading",
            State::Generating if thinks => "thinking",
            State::Generating => "writing",
            State::Idle if self.active.is_some() => "working",
            State::Idle => "ready",
        };
        let waiting = match self.waiting.len() {
            0 => String::new(),
            n => format!("{n} waiting   "),
        };
        let device = if !full || s.device.chars().all(|c| " ·".contains(c)) { String::new() } else { format!(" · {}", s.device) };
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(19.0);
            let mut job = egui::text::LayoutJob::default();
            for (s, color) in parts {
                job.append(&s, 0.0, egui::TextFormat::simple(regular(t.small), color));
            }
            let r = ui.add(Label::new(job).selectable(false).extend().sense(Sense::click()));
            if r.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("see what fills the context").clicked() {
                self.view.usage = !self.view.usage;
            }
            ui.add_space(20.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(12.0);
                let info = self.config.layout.info;
                if button("info").kind(if info { Kind::On } else { Kind::Quiet }).show(ui).on_hover_text("numbers about the chat and the model").clicked() {
                    let mut config = self.config.clone();
                    config.layout.info = !info;
                    self.set_config(config);
                    self.view.focus_input = true;
                }
                ui.add_space(6.0);
                let right = RichText::new(format!("{waiting}{state}{device}")).size(t.small).color(t.muted);
                ui.add(Label::new(right).selectable(false).truncate());
            });
        });
    }

    /// The start of a session: choose its folder.
    fn start_session(&mut self, ui: &mut Ui, down: f32) {
        let about = match self.folder {
            Some(_) => "The model can read this folder, and change it as you allow.",
            None => "Choose the folder of a project for the model to work in.",
        };
        welcome(ui, down, &self.greeting(), about);
        if let Some(warning) = self.git().and_then(Git::warning) {
            ui.add_space(6.0);
            ui.vertical_centered(|ui| text(ui, warning, t().small, t().warning));
            if self.can_commit() && !self.close_commit(false) {
                ui.add_space(6.0);
                ui.vertical_centered(|ui| {
                    if button("commit them").kind(Kind::Small).show(ui).clicked() {
                        self.toggle_commit();
                    }
                });
            }
        }
        ui.add_space(14.0);
        let projects = self.projects();
        centered(ui, 420.0, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let width = ui.available_width();
            for p in &projects {
                let name = p.file_name().map_or_else(|| short(p), |n| n.to_string_lossy().into_owned());
                let parent = p.parent().map(short).unwrap_or_default();
                let chosen = self.folder.as_ref() == Some(p);
                let branch = self.branch.as_ref().filter(|_| chosen).map(|b| short_name(&b.short())).unwrap_or_default();
                if line(ui, [&name, &parent, &branch], 150.0, width, chosen, true).clicked() {
                    self.folder = Some(p.clone());
                    self.view.focus_input = true;
                }
            }
            ui.add_space(4.0);
            let choose = button("choose a folder").icon(Icon::Folder).kind(if projects.is_empty() { Kind::Normal } else { Kind::Quiet });
            ui.vertical_centered(|ui| {
                if choose.enabled(!self.choosing).show(ui).clicked() {
                    self.choose_folder();
                }
            });
        });
    }

    fn conversation(&mut self, ui: &mut Ui) {
        let t = t();
        let Some(id) = self.current.clone() else { return };
        let Some(index) = self.chats.iter().position(|c| c.id == id) else { return };
        if std::mem::take(&mut self.chats[index].unread) {
            self.disk.save(&self.chats[index]);
        }
        let compacting = self.is_compacting(&id);
        let active = self.is_active(&id) && !compacting;
        let waiting = self.is_waiting(&id) && !compacting;
        let ahead = self
            .active
            .as_ref()
            .filter(|_| waiting)
            .and_then(|a| self.chats.iter().find(|c| c.id == a.chat))
            .map(|c| c.title.clone());
        let since = self.active.as_ref().filter(|a| active && a.questions.is_empty() && !a.stopping).map(|a| a.sent);
        let running = self.shells.get(&id).map(|s| s.started);
        let preparing = self.preparing(&id);
        let can_retry = self.can_retry();
        let can_edit = self.can_edit();
        let mut edit = None;
        let mut asked = None;
        let answers = self.chats[index].answers();
        let [undo, redo] = [false, true].map(|r| self.chats[index].changed_last(r).filter(|_| self.can_undo(r)));
        let mut share = None;
        let steers = self.active.as_ref().filter(|a| a.chat == id).map_or(Vec::new(), |a| a.steers.iter().cloned().collect());
        let mut notes = Notes { all: self.noted().to_vec(), picked: None, picture: None };
        let follow = std::mem::take(&mut self.view.follow);
        let jump = std::mem::take(&mut self.view.jump);
        let shape = self.config.layout.messages;
        let column = self.column();
        let view = &mut self.view;
        let messages = &self.chats[index].messages;
        let compact = self.chats[index].compact.as_ref();
        let folder = self.chats[index].folder.as_deref();
        // When a box was just made larger, its start stays in sight, and not the end of the chat.
        let resized = view.tools_open.iter().any(|k| k.starts_with(RESIZED));
        let shown = ScrollArea::vertical().id_salt(("chat", &id)).auto_shrink(false).stick_to_bottom(!resized && !jump).show(ui, |ui| {
            centered(ui, column, |ui| {
                let gap = if shape == Messages::Compact { 8.0 } else { 18.0 };
                ui.spacing_mut().item_spacing.y = gap;
                ui.add_space(6.0);
                view.heights.resize(messages.len(), (0.0, 0.0));
                view.dots.resize(messages.len(), None);
                let steps = with_steps(messages);
                let mut trail = Trail::default();
                let mut from: Option<f32> = None;
                let width = ui.available_width();
                for (i, m) in messages.iter().enumerate() {
                    if let Some(c) = compact.filter(|c| c.from == i) {
                        summary(ui, &c.summary, &mut view.summary_open);
                    }
                    // Between two uses of tools there is less room.
                    let more = !m.tools.is_empty() && messages.get(i + 1).is_some_and(|m| m.role == Role::Assistant);
                    ui.spacing_mut().item_spacing.y = if more { 6.0 } else { gap };
                    // Messages out of sight only take their space.
                    let (w, h) = view.heights[i];
                    let place = Rect::from_min_size(ui.cursor().min, vec2(width, h));
                    let last = i + 1 == messages.len();
                    if m.role == Role::User {
                        from = None;
                    }
                    if w == width && !last && !ui.is_rect_visible(place.expand(100.0)) {
                        if let Some((first, end)) = view.dots[i] {
                            trail.line(ui, from, place.top() + first);
                            from = Some(place.top() + end);
                        }
                        ui.allocate_space(vec2(width, h));
                        continue;
                    }
                    let live = active && last;
                    // The line above the message box says what happens until then.
                    if live && super::unwritten(m) && m.role == Role::Assistant && m.error.is_none() {
                        continue;
                    }
                    let r = ui.push_id(i, |ui| match m.role {
                        // A command that the user ran.
                        Role::User if !m.tools.is_empty() => {
                            ui.spacing_mut().item_spacing.y = 6.0;
                            for tool in &m.tools {
                                tool_card(ui, tool, folder, running, &mut view.tools_open, &mut notes, None);
                                if !tool.given && !view.tools_open.contains(&tool.id) && share_switch(ui, tool.share).clicked() {
                                    share = Some(i);
                                }
                            }
                        }
                        Role::User => {
                            if user_message(ui, m, shape, can_edit, &mut view.thumbs, &mut view.wanted) {
                                edit = Some(i);
                            }
                        }
                        Role::Assistant => {
                            let open = view.thinking_open.entry(i).or_insert(false);
                            let blocks = view.parsed.entry(i).or_default();
                            if blocks.0 != m.text.len() {
                                *blocks = (m.text.len(), markdown::parse(&m.text));
                            }
                            let style = Style { folder, shape, last, live, since: since.filter(|_| last), retry: last && can_retry, answers: if last && !waiting { answers } else { (0, 1) }, branch: folder.is_none() && !m.text.is_empty(), undo: undo == Some(i), redo: redo == Some(i) };
                            let clicked = reply(ui, m, &blocks.1, (open, &mut view.tools_open, &mut notes), steps[i].then_some(&mut trail), style);
                            asked = asked.take().or(clicked.map(|a| (i, a)));
                            let turn = m.changed.as_ref().map(|c| (c.turn, c.undone));
                            if let Some((_, files)) = view.replaces.as_ref().filter(|(of, _)| turn.is_some_and(|(t, _)| t == *of)) {
                                let redo = turn.is_some_and(|(_, undone)| undone);
                                if let Some(yes) = ask_to_replace(ui, files, redo) {
                                    asked = Some((i, if yes { Asked::Undo { redo, force: true } } else { Asked::Keep }));
                                }
                            }
                        }
                    });
                    let place = r.response.rect;
                    view.heights[i] = (width, place.height());
                    let dots = std::mem::take(&mut trail.dots);
                    for y in &dots {
                        trail.line(ui, from, *y);
                        from = Some(*y);
                    }
                    view.dots[i] = dots.first().zip(dots.last()).map(|(a, b)| (a - place.top(), b - place.top()));
                    if let Some((_, down)) = view.found.filter(|(of, _)| *of == i) {
                        ui.painter().vline(place.left() - 9.0, place.y_range(), Stroke::new(2.0, t.accent));
                        if jump {
                            let at = Rect::from_center_size(pos2(place.left(), place.top() + place.height() * down), vec2(1.0, 1.0));
                            ui.scroll_to_rect_animation(at, Some(Align::Center), egui::style::ScrollAnimation::none());
                        }
                    }
                }
                if let Some(c) = compact.filter(|c| c.from >= messages.len()) {
                    summary(ui, &c.summary, &mut view.summary_open);
                }
                for (i, m) in steers.iter().enumerate() {
                    ui.push_id(("steer", i), |ui| user_message(ui, m, shape, false, &mut view.thumbs, &mut view.wanted));
                }
                if !steers.is_empty() {
                    ui.spacing_mut().item_spacing.y = gap;
                    text(ui, "waiting: the model reads this before its next step", t.small, t.muted);
                }
                if let Some(what) = &preparing {
                    text(ui, what.as_str(), t.small, t.muted);
                }
                if waiting {
                    let who = ahead.map_or_else(|| "another reply".to_owned(), |a| format!("“{a}”"));
                    text(ui, format!("waiting for {who} to finish…"), t.small, t.muted);
                }
                if follow {
                    // At once, and beyond the end: it is reached in the next frame, when it may be further
                    // down. Only a view that is exactly at the end follows the reply.
                    let end = ui.cursor().translate(vec2(0.0, 1e5));
                    ui.scroll_to_rect_animation(end, Some(Align::BOTTOM), egui::style::ScrollAnimation::none());
                }
            });
        });
        let below = shown.content_size.y - shown.inner_rect.height() - shown.state.clamped_offset().y;
        if !follow && below > FAR {
            let at = Rect::from_center_size(shown.inner_rect.center_bottom() - vec2(0.0, 24.0), vec2(24.0, 24.0));
            let mut over = ui.new_child(egui::UiBuilder::new().id_salt("end").max_rect(at));
            if icon_button(Icon::Down, "go to the end").kind(Kind::Normal).show(&mut over).clicked() {
                self.view.follow = true;
                self.view.focus_input = true;
            }
        }
        if notes.picked.is_some() {
            self.view.noting = notes.picked;
        }
        if let Some(path) = notes.picture {
            self.show_file(path, None);
        }
        if let Some(i) = share {
            self.share(i);
        }
        match asked {
            Some((_, Asked::Retry)) => self.retry(),
            Some((_, Asked::Answer(to))) => self.show_answer(to),
            Some((i, Asked::Branch)) => self.branch(i + 1, None),
            Some((_, Asked::Undo { redo, force })) => self.undo(redo, force),
            Some((_, Asked::Keep)) => self.view.replaces = None,
            Some((_, Asked::Show(path, turn))) => {
                let since = self.current.as_ref().map(|id| self.paths.undo(id).join(turn.to_string()));
                self.show_file(path, since);
            }
            None => {
                if let Some(i) = edit {
                    self.edit(i);
                }
            }
        }
    }

    /// Closes the parts of the context, unless a file or another box is in front of them.
    fn closes_usage(&mut self) -> bool {
        self.view.tabs.at.is_none() && self.view.rename.is_none() && std::mem::take(&mut self.view.usage)
    }

    fn closes_commit(&mut self) -> bool {
        self.view.tabs.at.is_none() && self.view.rename.is_none() && self.close_commit(true)
    }

    /// What fills the context of the open chat, and how much of it the server still knew.
    fn usage(&mut self, ui: &mut Ui) {
        let asks = self.active.as_ref().is_some_and(|a| Some(&a.chat) == self.current.as_ref() && !a.questions.is_empty());
        if !self.view.usage || asks {
            return;
        }
        let t = t();
        let ctx = self.snapshot.ctx;
        let system = self.instructions();
        let (used, parts) = self.current_chat().map_or((0, [0; 7]), |c| (c.context().0, usage::parts(c, system)));
        let ready = self.can_send() && self.can_compact();
        let color = |part: Part| match part {
            Part::Instructions => t.muted,
            Part::Summary => t.fox,
            Part::Questions => t.ink,
            Part::Files => t.warning,
            Part::Thinking => t.accent.lerp_to_gamma(t.bg, 0.5),
            Part::Replies => t.accent,
            Part::Results => t.added,
        };
        let (mut compact, mut close) = (false, false);
        panel(t.raised, t.line, Margin::symmetric(14, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.horizontal(|ui| {
                let title = match (used, ctx) {
                    (0, _) => "context: known after the first reply".to_owned(),
                    (_, 0) => format!("context: {}", count(used)),
                    _ => format!("context: {} of {}, {}%", count(used), count(ctx), (used * 100).div_ceil(ctx).min(100)),
                };
                ui.add(Label::new(RichText::new(title).size(t.small).color(t.ink)).selectable(false));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    close = icon_button(Icon::Close, "close the context").show(ui).clicked();
                    compact = button("compact now").kind(Kind::Small).enabled(ready).show(ui).clicked();
                });
            });
            if used > 0 {
                let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::hover());
                ui.painter().rect_filled(bar, 2.0, t.line);
                let mut x = bar.left();
                for (part, n) in Part::ALL.into_iter().zip(parts) {
                    let width = bar.width() * n as f32 / ctx.max(used) as f32;
                    // A gap keeps parts next to each other apart.
                    let r = Rect::from_min_max(pos2(x, bar.top()), pos2(x + (width - 1.0).max(width.min(1.0)), bar.bottom()));
                    ui.painter().rect_filled(r, 0.0, color(part));
                    x += width;
                }
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(18.0, 4.0);
                    let rows = Part::ALL.into_iter().zip(parts).filter(|(_, n)| *n > 0);
                    let rows = rows.map(|(part, n)| (part.name(), n, color(part)));
                    for (name, n, color) in rows.chain((ctx > used).then_some(("free", ctx - used, t.line))) {
                        let mut job = egui::text::LayoutJob::default();
                        for (text, color) in [("■ ", color), (name, t.muted), (&format!(" {}", count(n)), t.ink)] {
                            job.append(text, 0.0, egui::TextFormat::simple(regular(t.small), color));
                        }
                        ui.add(Label::new(job).selectable(false).extend());
                    }
                });
            }
            if let Some((known, all)) = self.snapshot.cached {
                let line = format!("last prompt: {}% from the cache, {} of {} tokens were new", known * 100 / all, count(all - known), count(all));
                ui.add(Label::new(RichText::new(line).size(t.small).color(t.muted)).selectable(false))
                    .on_hover_text("the server keeps what it has read. only new text takes time before a reply starts");
            }
            if used > 0 {
                ui.add(Label::new(RichText::new("the server counts the sum. the parts are estimates").size(t.small).color(t.muted)).selectable(false));
            }
        });
        ui.add_space(4.0);
        if close || compact {
            self.view.usage = false;
            self.view.focus_input = true;
        }
        if compact {
            self.compact(String::new());
        }
    }

    /// The message box. Its menus open above it, or below when it is not at the bottom.
    fn composer(&mut self, ui: &mut Ui, above: bool) {
        let t = t();
        let busy = self.is_busy();
        let online = self.snapshot.online();
        let own = self.own_command().map(|(_, share)| share);
        let limit = ui.ctx().content_rect().height() * 0.4;
        let mut send = false;
        let key = Id::unique("message");
        let focused = ui.memory(|m| m.has_focus(key));
        let elsewhere = !focused && ui.memory(|m| m.focused().is_some());
        for e in ui.input(|i| i.events.clone()) {
            if let egui::Event::PasteImage(image) = e
                && !elsewhere
            {
                self.add(self.current.clone(), Source::Pixels(image));
            }
        }
        let commands = self.commands();
        let hint = match self.view.mode {
            Mode::Chat => "message, or / for commands",
            Mode::Code if self.question().is_some_and(|q| q.tool == ASK) => "write your own answer",
            Mode::Code if self.plan_open() => "write to change the plan",
            Mode::Code if self.can_steer() => "write to the model while it works",
            Mode::Code => "ask about the project, @ file, / command, ! terminal",
        };
        let [tab, mut run] = self.command_keys(ui, commands.len(), focused);
        let keys = if focused { self.terminal_keys(ui) } else { [false; 4] };
        let terminal = self.terminal().is_some();
        let ways = self.view.mode == Mode::Code && !terminal && commands.is_empty();
        if focused && ways {
            self.way_keys(ui);
        }
        let options = self.options();
        let mut option = None;
        let progress = self.progress();
        centered(ui, self.column(), |ui| {
            self.approval(ui);
            self.plan(ui);
            self.result_box(ui);
            self.usage(ui);
            self.commit_box(ui);
            if let Some(p) = &progress {
                progress_line(ui, p);
            }
            let line = match focused {
                // What is typed now runs, and is not a message.
                _ if terminal => t.accent,
                true => t.line.lerp_to_gamma(t.muted, 0.5),
                false => t.line,
            };
            let frame = panel(t.raised, line, Margin { left: 5, right: 9, top: 11, bottom: 8 });
            let area = frame.show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                let attached = self.attached.get(&self.current).cloned().unwrap_or_default();
                if !attached.is_empty() {
                    let mut gone = None;
                    let alone = attached.len() == 1;
                    ui.horizontal_wrapped(|ui| {
                        ui.add_space(9.0);
                        for f in &attached {
                            if file(ui, f, alone.then_some(64.0), true, &mut self.view.thumbs, &mut self.view.wanted) {
                                gone = Some(f);
                            }
                        }
                    });
                    if let Some(f) = gone {
                        self.detach(f);
                        self.view.focus_input = true;
                    }
                }
                self.notes(ui);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.add_space(9.0);
                    ui.add(Label::new(RichText::new(if terminal { "$" } else { ">" }).font(bold(t.text)).color(t.accent)).selectable(false));
                    let draft = self.drafts.entry(self.current.clone()).or_default();
                    // The caret is taller than its line, so every change scrolls a little and the soft edge would dim the text.
                    ui.spacing_mut().scroll.fade.strength = 0.0;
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
                        let kept = &mut self.view.draft_look;
                        let mut look = |ui: &Ui, text: &dyn egui::TextBuffer, width: f32| {
                            let text = text.as_str();
                            let key = egui::util::hash((text, terminal, t.ink, t.bg, t.muted, t.text.to_bits()));
                            if kept.as_ref().is_none_or(|(k, _)| *k != key) {
                                let plain = || egui::text::LayoutJob::simple(text.to_owned(), regular(t.text), t.ink, width);
                                *kept = Some((key, if terminal { plain() } else { said::draft(text) }));
                            }
                            let mut job = kept.as_ref().map(|(_, j)| j.clone()).unwrap_or_default();
                            job.wrap.max_width = width;
                            ui.fonts_mut(|f| f.layout_job(job))
                        };
                        let r = egui::TextEdit::multiline(draft)
                            .id(key)
                            .layouter(&mut look)
                            .hint_text(RichText::new(hint).color(t.muted))
                            // Tab completes a command while the list is open.
                            .lock_focus(!commands.is_empty() || terminal || ways)
                            .desired_rows(1)
                            .desired_width(f32::INFINITY)
                            .return_key(egui::KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter))
                            .frame(Frame::NONE)
                            .margin(Margin::ZERO)
                            .show(ui)
                            .response
                            .response;
                        self.view.typed |= r.changed();
                        if std::mem::take(&mut self.view.focus_input) {
                            r.request_focus();
                        }
                    });
                });
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::left_to_right(Align::Center), |ui| {
                    ui.set_min_height(28.0);
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if terminal {
                        self.terminal_place(ui);
                    } else {
                        self.add_menu(ui);
                        self.thinking_menu(ui);
                        self.web_switch(ui);
                        if self.view.mode == Mode::Chat && self.view.cmd {
                            self.cmd_switch(ui);
                        }
                        ui.add_space(4.0);
                        self.preset_menu(ui);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let empty = self.has_nothing();
                        let steer = !terminal && !empty && self.can_steer();
                        if busy {
                            if icon_button(Icon::Stop, "stop").kind(Kind::Normal).show(ui).clicked() {
                                self.stop();
                            }
                            if steer {
                                ui.add_space(4.0);
                                send |= icon_button(Icon::Send, "send").kind(Kind::Primary).show(ui).clicked();
                            }
                        } else {
                            let b = icon_button(Icon::Send, "send").kind(Kind::Primary).enabled(if own.is_some() { self.project().is_some() } else { self.can_send() && !empty });
                            send |= b.show(ui).clicked();
                        }
                        ui.add_space(6.0);
                        if self.view.mode == Mode::Code && !terminal {
                            self.way_menu(ui);
                            ui.add_space(6.0);
                        }
                        let hint = match (online, self.active.is_some() && !busy) {
                            _ if self.adding > 0 => "reading the file…",
                            _ if self.editing.is_some_and(|i| self.is_older(i)) => "editing: this goes on in a new chat, esc cancels",
                            _ if self.editing.is_some() => "editing: send replaces the last reply, esc cancels",
                            _ if terminal && self.project().is_none() => "choose a folder first",
                            _ if terminal && busy => "commands can run when this is done",
                            _ if terminal => "",
                            _ if steer && self.question().is_some_and(|q| q.tool == ASK) => "this answers the question",
                            _ if steer => "the model reads this before its next step",
                            (false, _) => "start the server to send",
                            _ if self.view.mode == Mode::Code && self.project().is_none() => "choose a folder first",
                            (_, true) => "another reply is being written, this one will wait",
                            _ => "",
                        };
                        ui.add(Label::new(RichText::new(hint).size(t.small).color(t.muted)).selectable(false).truncate());
                    });
                });
            });
            if !commands.is_empty() {
                let moved = std::mem::take(&mut self.view.mark_moved);
                run = run.or(command_list(&area.response, above, &commands, self.view.marked.0, moved, "tab to complete, up and down to move, enter to pick, esc to close"));
            } else if !options.is_empty() {
                let at = self.view.completion.as_ref().and_then(|c| c.at).unwrap_or(usize::MAX);
                option = command_list(&area.response, above, &options, at, true, "tab for the next one, enter to run, esc to close");
            }
        });
        self.use_terminal_keys(ui.ctx(), key, keys);
        if let Some(c) = self.view.completion.take_if(|_| option.is_some()) {
            self.set_draft(c.found.before + &c.found.options[option.unwrap_or(0)]);
        }
        if let Some(c) = tab.and_then(|i| commands.get(i)) {
            self.write_out(c);
        } else if let Some(c) = run.and_then(|i| commands.get(i)) {
            let ctx = ui.ctx().clone();
            self.run(&ctx, c);
        } else if send {
            self.send();
        }
    }

    /// What the agent wants to do, with the three answers.
    fn approval(&mut self, ui: &mut Ui) {
        let t = t();
        let Some(q) = self.question() else { return };
        if q.tool == ASK {
            return self.choose(ui);
        }
        let place = match q.outside {
            true => short(Path::new(&q.path)),
            false => q.name.clone(),
        };
        let offer = self.offered().into_iter().find(|o| o.name == q.tool);
        let (what, session) = match q.tool.as_str() {
            "bash" => ("run this command".to_owned(), "only this exact command"),
            web::SEARCH => ("search the web for".to_owned(), "every search"),
            web::READ => ("open this page".to_owned(), "every page of this site"),
            "write" if q.exists => (format!("replace {place}"), "every change inside this project"),
            "write" => (format!("create {place}"), "every change inside this project"),
            "edit" => (format!("change {place}"), "every change inside this project"),
            tool if !agent::is_own(tool) => match &offer {
                Some(o) => (format!("use “{}” of {}", o.tool.name, o.extension), "every use of this tool"),
                None => (format!("use {tool}"), "every use of this tool"),
            },
            tool => (format!("{tool} {place}"), "only this tool in this place"),
        };
        let mut notes: Vec<String> = offer.iter().map(|o| o.tool.about.clone()).collect();
        if q.helper {
            notes.push("for the helper".into());
        }
        if q.outside {
            notes.push("outside of the project".to_owned());
        }
        if q.tool == web::READ && !q.known {
            notes.push("nobody has named this address before".into());
        }
        if q.git {
            notes.push("inside git's own files, which can hold commands".into());
        }
        if q.tool == "write" && q.exists && q.before.is_none() {
            notes.push("the old content is too large to compare".into());
        }
        if self.failed_before(q) {
            notes.push("it failed in the sandbox, and would run without it now".into());
        }
        if let Some(s) = q.input["timeout"].as_f64() {
            notes.push(format!("ends after {s} s"));
        }
        let has_session = q.scope().is_some();
        let height = ui.ctx().content_rect().height() * 0.32;
        if q.lines.len() as f32 * t.text * t.line_height > height {
            notes.push(format!("{} lines, scroll to see all", q.lines.len()));
        }
        let mut answer = None;
        panel(t.raised, t.accent, Margin::symmetric(14, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            text(ui, format!("the model wants to {what}"), t.text, t.ink);
            if !notes.is_empty() {
                text(ui, notes.join(" · "), t.small, if q.outside || q.git { t.error } else { t.muted });
            }
            if !q.lines.is_empty() {
                ui.push_id(&q.id, |ui| markdown::diff_box(ui, &q.lines, height));
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if button("allow once").kind(Kind::Small).show(ui).clicked() {
                    answer = Some(Choice::Once);
                }
                if has_session {
                    let b = button("allow for this session").kind(Kind::Small).show(ui);
                    if b.on_hover_text(format!("{session}, until Huli closes")).clicked() {
                        answer = Some(Choice::Session);
                    }
                }
                if button("deny").kind(Kind::Small).show(ui).clicked() {
                    answer = Some(Choice::Deny);
                }
                if has_session {
                    ui.add_space(4.0);
                    let note = RichText::new(format!("session: {session}")).size(t.small).color(t.muted);
                    ui.add(Label::new(note).selectable(false).truncate());
                }
            });
        });
        ui.add_space(4.0);
        if let Some(answer) = answer {
            let id = q.id.clone();
            self.answer(&id, answer);
        }
    }

    /// A question of the model, with its choices. Another answer is written in the message box.
    fn choose(&mut self, ui: &mut Ui) {
        let t = t();
        let Some(q) = self.question().cloned() else { return };
        let choices = q.choices();
        if self.view.choice.0 != q.id {
            self.view.choice = (q.id.clone(), None);
        }
        let count = choices.len();
        let mut mark = self.view.choice.1;
        // The arrows and enter belong to the message box as soon as something is in it.
        let free = self.has_nothing() && ui.memory(|m| m.has_focus(Id::unique("message")));
        let [up, down, enter] = match free && count > 0 {
            true => [Key::ArrowUp, Key::ArrowDown, Key::Enter].map(|k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k))),
            false => [false; 3],
        };
        if up || down {
            mark = Some(mark.map_or(if down { 0 } else { count - 1 }, |m| (m + if down { 1 } else { count - 1 }) % count));
        }
        let mut picked = mark.filter(|_| enter);
        let mut skip = false;
        panel(t.raised, t.accent, Margin::symmetric(14, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            let height = ui.ctx().content_rect().height();
            ScrollArea::vertical().id_salt("question").max_height(height * 0.2).show(ui, |ui| text(ui, q.input["question"].as_str().unwrap_or_default(), t.text, t.ink));
            ScrollArea::vertical().id_salt("choices").max_height(height * 0.3).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for (i, choice) in choices.iter().enumerate() {
                    let width = ui.available_width();
                    let job = egui::text::LayoutJob::simple((*choice).to_owned(), regular(t.text), t.ink, width - 44.0);
                    let galley = ui.fonts_mut(|f| f.layout_job(job));
                    let (r, response) = ui.allocate_exact_size(vec2(width, galley.size().y + 10.0), Sense::click());
                    let on = mark == Some(i);
                    response.widget_info(|| WidgetInfo::selected(egui::Role::RadioButton, true, on, *choice));
                    let hot = on || response.hovered();
                    ui.painter().rect_filled(r, t.radius * 0.6, if hot { t.line } else { t.surface });
                    ui.painter().text(pos2(r.left() + 12.0, r.top() + 5.0), egui::Align2::LEFT_TOP, i + 1, regular(t.text), if hot { t.ink } else { t.accent });
                    ui.painter().galley(r.min + vec2(32.0, 5.0), galley, t.ink);
                    if on && (up || down) {
                        response.scroll_to_me(None);
                    }
                    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        picked = Some(i);
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                skip = button("skip").kind(Kind::Small).show(ui).on_hover_text("the model decides, and says what it took").clicked();
                let note = if count > 0 { "or write another answer below" } else { "write your answer below" };
                ui.add(Label::new(RichText::new(note).size(t.small).color(t.muted)).selectable(false).truncate());
            });
        });
        ui.add_space(4.0);
        self.view.choice.1 = mark;
        if let Some(choice) = picked.and_then(|i| choices.get(i)) {
            self.tell_model(Some((*choice).to_owned()));
        } else if skip {
            self.tell_model(None);
        }
    }

    /// Whether the plan of the open session waits for the user.
    fn plan_open(&self) -> bool {
        !self.is_busy() && self.current_chat().and_then(|c| c.plan.as_ref()).is_some_and(|p| p.is_draft() && !p.steps.is_empty())
    }

    /// The plan of the session: its steps to change and start, or how far it is.
    fn plan(&mut self, ui: &mut Ui) {
        let t = t();
        let (busy, asks, ready) = (self.is_busy(), self.question().is_some(), self.can_send());
        let Some(id) = self.current.clone() else { return };
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == id) else { return };
        let Some(plan) = &mut chat.plan else { return };
        let all = plan.steps.len();
        let title = match plan.done {
            None if busy => return,
            None if all == 0 => "no plan yet: write to go on planning".to_owned(),
            None => "the plan: change it here, or write what should be different".into(),
            Some(n) if n >= all && busy => "plan: checking the result".into(),
            Some(n) if busy => format!("plan: step {} of {all}", n + 1),
            Some(n) if n >= all => "plan: the last check did not finish".into(),
            Some(n) => format!("plan: paused at step {} of {all}", n + 1),
        };
        let height = ui.ctx().content_rect().height() * 0.3;
        let (mut save, mut start, mut skip, mut discard) = (false, false, false, false);
        panel(t.raised, if busy { t.line } else { t.accent }, Margin::symmetric(14, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            text(ui, title, t.small, if busy { t.muted } else { t.ink });
            // A question of the model needs the room.
            if !asks && all > 0 {
                ui.spacing_mut().scroll.fade.strength = 0.0; // as in the message box
                ScrollArea::vertical().id_salt(("plan", &id)).max_height(height).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    let mut gone = None;
                    for (i, step) in plan.steps.iter_mut().enumerate() {
                        ui.horizontal_top(|ui| match plan.done {
                            None => {
                                ui.add_sized(vec2(20.0, 20.0), Label::new(RichText::new(format!("{}", i + 1)).size(t.small).color(t.muted)));
                                let r = egui::TextEdit::multiline(step)
                                    .id(Id::unique(("step", &id, i)))
                                    .desired_rows(1)
                                    .desired_width(ui.available_width() - 34.0)
                                    .return_key(None)
                                    .frame(Frame::NONE)
                                    .margin(Margin::ZERO)
                                    .show(ui)
                                    .response
                                    .response;
                                save |= r.lost_focus();
                                if icon_button(Icon::Close, &format!("remove step {}", i + 1)).show(ui).clicked() {
                                    gone = Some(i);
                                }
                            }
                            Some(done) => {
                                let (r, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
                                let icon = Rect::from_center_size(r.center(), vec2(12.0, 12.0));
                                let color = match i.cmp(&done) {
                                    std::cmp::Ordering::Less => {
                                        Icon::Check.paint(ui.painter(), icon, t.added);
                                        t.muted
                                    }
                                    std::cmp::Ordering::Equal => {
                                        Icon::Right.paint(ui.painter(), icon, t.accent);
                                        t.ink
                                    }
                                    _ => t.muted,
                                };
                                let step = said::plain(step);
                                let label = RichText::new(step.as_str()).size(t.text).color(color);
                                ui.add(Label::new(label).selectable(false).truncate()).on_hover_text(step.as_str());
                            }
                        });
                    }
                    if let Some(i) = gone {
                        plan.steps.remove(i);
                        save = true;
                    }
                });
            }
            if busy {
                return;
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let draft = plan.is_draft();
                if !draft || all > 0 {
                    let b = button(if draft { "start" } else { "go on" }).kind(Kind::Small).enabled(ready);
                    start = b.show(ui).clicked();
                }
                if draft && all > 0 && button("add a step").kind(Kind::Small).show(ui).clicked() {
                    plan.steps.push(String::new());
                    ui.memory_mut(|m| m.request_focus(Id::unique(("step", &id, all))));
                }
                if !draft && button("skip this step").kind(Kind::Small).enabled(ready).show(ui).clicked() {
                    skip = true;
                }
                discard = button("discard").kind(Kind::Small).show(ui).clicked();
            });
        });
        ui.add_space(4.0);
        if save {
            self.disk.save(chat);
        }
        if discard {
            self.drop_plan();
        } else if start || skip {
            self.start_plan(skip);
        }
    }

    /// Moves the mark in the command list. Returns the line to complete with Tab, and the one
    /// picked with Enter.
    fn command_keys(&mut self, ui: &mut Ui, count: usize, focused: bool) -> [Option<usize>; 2] {
        if self.drafts.get(&self.current).is_some_and(|d| d.starts_with("/preset")) {
            self.watch_own(ui);
        }
        let draft = self.drafts.get(&self.current).map_or("", |d| d.as_str());
        if self.view.marked.1 != draft {
            if draft == "/" {
                self.disk.load_skills();
            }
            if mention(draft).is_some()
                && mention(&self.view.marked.1).is_none()
                && let Some(folder) = self.project()
            {
                self.disk.list(folder.clone());
            }
            self.view.marked = (0, draft.to_owned());
            self.view.mark_moved = true;
        }
        if self.view.dismissed.as_deref().is_some_and(|d| d != draft) {
            self.view.dismissed = None;
        }
        if count == 0 || !focused {
            return [None; 2];
        }
        let mark = &mut self.view.marked.0;
        let before = *mark;
        let keys = ui.input_mut(|i| {
            let up = i.consume_key(Modifiers::NONE, Key::ArrowUp);
            let down = i.consume_key(Modifiers::NONE, Key::ArrowDown);
            *mark = (*mark + usize::from(down) + if up { count - 1 } else { 0 }) % count;
            [Key::Tab, Key::Enter].map(|key| i.consume_key(Modifiers::NONE, key).then_some(*mark))
        });
        self.view.mark_moved |= *mark != before;
        keys
    }

    /// Takes the keys of a terminal while a command is typed: back, tab, up and down.
    fn terminal_keys(&mut self, ui: &mut Ui) -> [bool; 4] {
        let Some((_, command)) = self.terminal() else { return [false; 4] };
        let draft = self.drafts.get(&self.current);
        let recalled = self.view.recalled.as_ref().is_some_and(|r| Some(&r.2) == draft);
        let arrows = !command.contains('\n') || recalled || self.is_listing();
        ui.input_mut(|i| {
            // Shift+Tab first, because a plain Tab also matches it.
            let back = i.consume_key(Modifiers::SHIFT, Key::Tab);
            let tab = i.consume_key(Modifiers::NONE, Key::Tab);
            let up = arrows && i.consume_key(Modifiers::NONE, Key::ArrowUp);
            [back, tab, up, arrows && i.consume_key(Modifiers::NONE, Key::ArrowDown)]
        })
    }

    /// Whether the options for the last word are shown.
    fn is_listing(&self) -> bool {
        self.view.completion.as_ref().is_some_and(|c| Some(&c.draft) == self.drafts.get(&self.current))
    }

    /// Does what these keys are for. The message box had its turn before, because an input method
    /// finishes its word with the same key.
    fn use_terminal_keys(&mut self, ctx: &egui::Context, key: Id, [back, tab, up, down]: [bool; 4]) {
        let Some(end) = self.drafts.get(&self.current).map(|d| d.chars().count()) else { return };
        let caret = egui::text_edit::TextEditState::load(ctx, key).and_then(|s| s.cursor.char_range());
        let at_end = caret.is_none_or(|c| c.is_empty() && c.primary.index.0 >= end);
        match () {
            _ if (up || down) && self.is_listing() => self.complete(up),
            _ if up || down => self.recall(up),
            _ if (tab || back) && at_end => self.complete(back),
            _ => {}
        }
    }

    /// The options for the word being completed, while the text is still the same.
    fn options(&mut self) -> Vec<super::commands::Command> {
        let draft = self.drafts.get(&self.current);
        self.view.completion.take_if(|c| Some(&c.draft) != draft);
        let found = self.view.completion.iter().flat_map(|c| &c.found.options);
        found.map(|o| super::commands::Command::word(o.trim_end())).collect()
    }

    /// Where the command being typed runs, and whether the model gets its result.
    fn terminal_place(&mut self, ui: &mut Ui) {
        let t = t();
        let Some(folder) = self.project().map(|p| short(p)) else { return };
        let venv = self.venv().cloned();
        let share = self.terminal().is_some_and(|(mark, _)| mark == "!!");
        ui.add_space(9.0);
        let galley = elided(ui, &folder, regular(t.small), t.muted, ui.available_width() * 0.5);
        ui.add(Label::new(galley).selectable(false));
        if let Some(v) = venv {
            let name = v.file_name().unwrap_or_default().to_string_lossy();
            ui.add_space(6.0);
            let label = Label::new(RichText::new(format!("({name})")).size(t.small).color(t.accent)).selectable(false);
            ui.add(label).on_hover_text(format!("Commands use the Python and the programs of {}", short(&v)));
        }
        ui.add_space(8.0);
        if share_switch(ui, share).clicked() {
            self.share_draft();
        }
    }

    fn add_menu(&mut self, ui: &mut Ui) {
        let t = t();
        let r = icon_button(Icon::Plus, "add").show(ui);
        egui::Popup::menu(&r).gap(4.0).frame(panel(t.surface, t.line, Margin::same(4))).show(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (name, icon) in [("files", Icon::File), ("images", Icon::Picture)] {
                if button(name).icon(icon).kind(Kind::Row).width(120.0).enabled(!self.choosing).show(ui).clicked() {
                    self.choose_files(icon == Icon::Picture);
                    self.view.focus_input = true;
                    ui.close();
                }
            }
        });
    }

    fn thinking_menu(&mut self, ui: &mut Ui) {
        let t = t();
        let now = self.thinking();
        let label = format!("think {}", now.name());
        let kind = if now == Thinking::Off { Kind::Quiet } else { Kind::Dot };
        let r = icon_button(Icon::Light, &label).kind(kind).show(ui);
        let mut picked = None;
        egui::Popup::menu(&r).gap(4.0).frame(panel(t.surface, t.line, Margin::same(4))).show(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for level in self.levels() {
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

    /// How free the model is in Code mode, with a menu. "plan" is for the next message.
    fn way_menu(&mut self, ui: &mut Ui) {
        let t = t();
        let now = self.way();
        let kind = if now == Way::Access(Access::Ask) { Kind::Quiet } else { Kind::On };
        let name = now.name();
        let r = button(&name).named(&format!("mode {name}")).icon(now.icon()).kind(kind).color((now == Way::Access(Access::Full)).then_some(t.warning)).show(ui);
        let mut picked = None;
        egui::Popup::menu(&r).align(egui::RectAlign::TOP_END).gap(6.0).frame(panel(t.surface, t.line, Margin::same(4))).show(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let width = 440.0;
            let (head, _) = ui.allocate_exact_size(vec2(width, 24.0), Sense::hover());
            let put = |text, align: egui::Align2, at| ui.painter().text(at, align, text, regular(t.small), t.muted);
            put("mode", egui::Align2::LEFT_CENTER, head.left_center() + vec2(10.0, 0.0));
            put("shift+tab to switch", egui::Align2::RIGHT_CENTER, head.right_center() - vec2(10.0, 0.0));
            for way in Way::ALL {
                if way_row(ui, way, way.about(self.view.sandbox), width, way == now).clicked() {
                    picked = Some(way);
                    ui.close();
                }
            }
        });
        if let Some(way) = picked {
            self.set_way(way);
        }
    }

    fn way(&self) -> Way {
        if self.view.planning { Way::Plan } else { Way::Access(self.config.access) }
    }

    fn set_way(&mut self, way: Way) {
        self.view.planning = way == Way::Plan;
        self.view.focus_input = true;
        if let Way::Access(access) = way {
            self.set_access(access);
        }
    }

    /// Shift+Tab in the message box takes the next way. Full access has to be picked in the menu.
    fn way_keys(&mut self, ui: &mut Ui) {
        // Shift+Tab first, because a plain Tab also matches it.
        let [back, tab] = ui.input_mut(|i| [Modifiers::SHIFT, Modifiers::NONE].map(|m| i.consume_key(m, Key::Tab)));
        if back {
            self.set_way(match self.way() {
                Way::Access(Access::Ask) => Way::Plan,
                Way::Plan => Way::Access(Access::Auto),
                Way::Access(_) => Way::Access(Access::Ask),
            });
        } else if tab {
            ui.memory_mut(|m| m.move_focus(egui::FocusDirection::Next));
        }
    }

    /// What the model can do, and the skills it can use.
    fn tools_and_skills(&mut self, ui: &mut Ui) {
        self.watch_own(ui);
        let t = t();
        heading(ui, "tools");
        let access = self.config.access;
        let mut about = format!("what the model can do in code mode, with access {}. a chat only has the two for the web, cmd, and those of extensions", access.name());
        if access != Access::Full {
            about += ". the tools for files also ask when a file is outside of the project";
        }
        text(ui, about, t.small, t.muted);
        ui.add_space(6.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        for (name, about) in agent::ABOUT {
            let standing = rules::standing(name, &self.config, self.view.sandbox);
            let color = match (standing, name) {
                ("off", _) => t.muted,
                ("allowed", "bash" | "edit" | "write") if access == Access::Full => t.warning,
                _ => t.ink,
            };
            tool_row(ui, name, about, standing, color);
        }
        if self.view.cmd {
            let standing = rules::standing(CMD, &self.config, self.view.sandbox);
            let color = if standing == "off" { t.muted } else { t.ink };
            tool_row(ui, CMD, "runs commands and python without your files. only in a chat", standing, color);
        }
        for o in self.offered() {
            let standing = rules::standing(&o.name, &self.config, self.view.sandbox);
            tool_row(ui, &o.tool.name, &format!("{}: {}", o.extension, o.tool.about), standing, t.ink);
        }
        ui.spacing_mut().item_spacing.y = 6.0;
        divider(ui);
        heading(ui, "skills");
        let about = "instructions for one kind of task. type / and the name, then your question. in code mode the model can \
                     also choose one by itself";
        text(ui, about, t.small, t.muted);
        ui.add_space(6.0);
        let width = ui.available_width();
        let names = self.skills.all.iter().map(|s| s.name.chars().count()).max().unwrap_or(0);
        let names = (names as f32 * t.text * 0.6 + 2.0).min(width * 0.35);
        for s in &self.skills.all {
            let key = format!("skill {}", s.name);
            let open = self.view.tools_open.contains(&key);
            let note = format!("{} tokens", count(s.tokens()));
            if line(ui, [&s.name, &s.about, &note], names, width, open, true).clicked() {
                if open { self.view.tools_open.remove(&key) } else { self.view.tools_open.insert(key.clone()) };
            }
            if open {
                text(ui, s.about.as_str(), t.small, t.muted);
                panel(t.surface, t.line, Margin::symmetric(12, 8)).show(ui, |ui| {
                    ScrollArea::vertical().id_salt(&key).max_height(320.0).min_scrolled_height(320.0).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        text(ui, s.text(), t.small, t.ink);
                    });
                });
                ui.add_space(6.0);
            }
        }
        for (name, why) in &self.skills.broken {
            text(ui, format!("{name} can't be used: {why}"), t.small, t.warning);
        }
        if self.skills == Default::default() {
            text(ui, "none yet. a skill is a folder with a SKILL.md in it, and belongs here:", t.small, t.muted);
            text(ui, self.own_folder(Own::Skills).display().to_string(), t.small, t.ink);
        }
        ui.add_space(4.0);
        if button("open folder").icon(Icon::Folder).kind(Kind::Small).show(ui).clicked() {
            self.open_own(self.own_folder(Own::Skills));
        }
    }

    /// Where the skills and the presets come from.
    pub fn folder_settings(&mut self, ui: &mut Ui, c: &mut Config) {
        let mut wanted = None;
        let about = "more folders with skills, one in each line, for example those of another program. huli only reads them";
        several(ui, "skills", about, "only the folder above", &mut c.skill_folders);
        beside(ui, "", &mut |ui| {
            if button("add a folder").icon(Icon::Plus).kind(Kind::Small).enabled(!self.choosing).show(ui).clicked() {
                wanted = Some(Own::Skills);
            }
        });
        let own = self.paths.folders(&Config::default()).presets;
        field(ui, "presets", "the folder that your presets are read from and saved to", &mut |ui, w| {
            input(ui, &mut c.presets_folder, &short(&own), w - 86.0);
            if button("choose").kind(Kind::Small).enabled(!self.choosing).show(ui).clicked() {
                wanted = Some(Own::Presets);
            }
        });
        if let Some(own) = wanted {
            self.choose_own(own);
        }
    }

    /// The names of the pages, below each other. Those of extensions stand below "extensions".
    pub fn settings_pages(&mut self, ui: &mut Ui) {
        let t = t();
        ui.spacing_mut().item_spacing.y = 2.0;
        let mut all = Vec::new();
        for (page, name) in PAGES {
            let extensions = page == Page::Extensions;
            all.push((page, name.to_owned(), 0.0));
            if extensions {
                all.extend(self.with_settings().map(|e| (Page::Extension(e.id.clone()), e.name.clone(), 14.0)));
            }
        }
        for (page, name, inside) in all {
            let on = self.view.page == page;
            let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
            response.widget_info(|| WidgetInfo::selected(egui::Role::Tab, true, on, format!("{name} settings")));
            if on || response.hovered() {
                ui.painter().rect_filled(r, t.radius * 0.6, t.surface);
            }
            let color = if on || response.hovered() { t.ink } else { t.muted };
            let galley = elided(ui, &name, regular(t.text), color, r.width() - 20.0 - inside);
            ui.painter().galley(pos2(r.left() + 10.0 + inside, r.center().y - galley.size().y / 2.0).round(), galley, color);
            if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                self.view.page = page;
            }
        }
    }

    fn settings(&mut self, ui: &mut Ui) {
        let t = t();
        let Some(mut c) = self.view.settings.take() else { return };
        let (mut keep, mut again) = (true, false);
        // An extension that was turned off has no page any more.
        if matches!(&self.view.page, Page::Extension(id) if self.with_settings().all(|e| e.id != *id)) {
            self.view.page = Page::Extensions;
        }
        // They are in place of the chats, where those have a list.
        if !self.has_side() {
            let pages = Panel::left("settings_pages")
                .exact_size(PAGES_WIDTH)
                .resizable(false)
                .show_separator_line(false)
                .frame(Frame::new().fill(t.bg).inner_margin(Margin { left: 8, right: 8, top: 14, bottom: 0 }))
                .show(ui, |ui| ScrollArea::vertical().id_salt("settings_pages").show(ui, |ui| self.settings_pages(ui)))
                .response
                .rect;
            ui.painter().vline(pages.right(), pages.y_range(), Stroke::new(1.0, t.line));
        }
        Panel::bottom("settings_foot")
            .exact_size(50.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(t.bg).inner_margin(Margin::symmetric(0, 10)))
            .show(ui, |ui| {
                centered(ui, t.empty, |ui| {
                    ui.horizontal(|ui| {
                        let changed = c != self.config;
                        if button("save").icon(Icon::Check).enabled(changed).show(ui).clicked() {
                            self.set_config(c.clone());
                        }
                        if button("close").show(ui).clicked() {
                            keep = false;
                        }
                        if changed {
                            ui.add_space(6.0);
                            ui.add(Label::new(RichText::new("not saved yet").size(t.small).color(t.muted)).selectable(false));
                        }
                    });
                });
            });
        let page = self.view.page.clone();
        if page != Page::Server {
            // The next look asks again.
            self.arguments = None;
        }
        let own = matches!(page, Page::Tools | Page::Replies);
        if own && !self.view.skills_read {
            self.disk.load_skills();
        }
        self.view.skills_read = own && keep;
        ScrollArea::vertical().id_salt(("settings", &page)).auto_shrink(false).show(ui, |ui| {
            centered(ui, t.empty, |ui| {
                ui.add_space(12.0);
                match page {
                    Page::Look => {
                        heading(ui, "theme");
                        self.theme_settings(ui);
                        c.theme = self.config.theme.clone();
                        c.colors = self.config.colors.clone();
                        divider(ui);
                        heading(ui, "layout");
                        self.layout_settings(ui);
                        c.layout = self.config.layout.clone();
                        divider(ui);
                        heading(ui, "greeting");
                        field(ui, "your name", "for the line above a new chat. the model does not get it", &mut |ui, w| {
                            input(ui, &mut c.user_name, "none", w);
                        });
                        divider(ui);
                        heading(ui, "text");
                        self.letter_settings(ui);
                        c.letters = self.config.letters.clone();
                        ui.add_space(4.0);
                        text(ui, "for more sizes, and for colors in every theme, write this file:", t.small, t.muted);
                        text(ui, self.paths.theme().display().to_string(), t.small, t.ink);
                    }
                    Page::Replies => {
                        heading(ui, "presets");
                        self.preset_settings(ui, &c);
                        // One may have been chosen there.
                        (c.chat_preset, c.code_preset) = (self.config.chat_preset.clone(), self.config.code_preset.clone());
                        c.preset_thinking = self.config.preset_thinking.clone();
                        divider(ui);
                        reply_settings(ui, &mut c);
                    }
                    Page::Code => access_settings(ui, &mut c, self.view.sandbox),
                    Page::Tools => {
                        self.tools_and_skills(ui);
                        divider(ui);
                        heading(ui, "folders");
                        self.folder_settings(ui, &mut c);
                    }
                    Page::Extensions => {
                        self.extension_settings(ui);
                        c.extensions = self.config.extensions.clone();
                        c.extension_tools = self.config.extension_tools.clone();
                    }
                    Page::Extension(id) => self.settings_of(ui, &id),
                    Page::Server => {
                        heading(ui, "model");
                        self.model_settings(ui);
                        divider(ui);
                        heading(ui, "server");
                        field(ui, "program", "starts the server when none runs: rustingstrata, or your own script", &mut |ui, w| {
                            input(ui, &mut c.server_command, SERVER, w);
                        });
                        let about = "one in each line, such as a script for another model. change to them in the menu of the model";
                        several(ui, "other programs", about, "none", &mut c.other_servers);
                        if process::takes_model(&c) {
                            let mut choose = false;
                            field(ui, "model file", "a gguf file, for the next start. the first part, if it has several", &mut |ui, w| {
                                input(ui, &mut c.model_file, "none yet", w - 86.0);
                                choose = button("choose").kind(Kind::Small).enabled(!self.choosing).show(ui).clicked();
                            });
                            if choose {
                                self.choose_model(false);
                            }
                            field(ui, "context", "tokens the model can see at once. more needs more memory", &mut |ui, _| {
                                ui.add_sized(vec2(90.0, 24.0), egui::DragValue::new(&mut c.model_ctx).range(4096..=1 << 20).speed(256));
                            });
                        }
                        field(ui, "port", "of the server on this computer", &mut |ui, _| {
                            ui.add_sized(vec2(90.0, 24.0), egui::DragValue::new(&mut c.port).range(1..=65535));
                        });
                        started_with(ui, self.arguments(), &c);
                    }
                    Page::About => {
                        about_huli(ui);
                        ui.add_space(8.0);
                        if button("first steps").kind(Kind::Small).show(ui).on_hover_text("the page that a new user sees").clicked() {
                            again = true;
                        }
                    }
                }
                ui.add_space(16.0);
            });
        });
        if again {
            self.set_up();
        } else if keep {
            self.view.settings = Some(c);
        } else {
            self.view.focus_input = true;
        }
    }
}

/// What a tool does, and whether it asks.
fn tool_row(ui: &mut Ui, name: &str, about: &str, standing: &str, color: Color32) {
    let t = t();
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 25.0), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, format!("{name}: {about}, {standing}")));
    let standing = elided(ui, standing, regular(t.small), color, 150.0);
    // As far from the edges as the skills below.
    let r = r.shrink2(vec2(10.0, 0.0));
    let room = r.width() - 118.0 - standing.size().x - 12.0;
    let put = |x: f32, galley: std::sync::Arc<egui::Galley>, color| {
        ui.painter().galley(pos2(x, r.center().y - galley.size().y / 2.0).round(), galley, color);
    };
    put(r.left(), elided(ui, name, regular(t.text), t.ink, 112.0), t.ink);
    put(r.left() + 118.0, elided(ui, about, regular(t.small), t.muted, room), t.muted);
    put(r.right() - standing.size().x, standing, color);
}

/// The options that the running server was started with.
fn started_with(ui: &mut Ui, all: &[(String, String)], c: &Config) {
    if all.is_empty() {
        return;
    }
    let t = t();
    divider(ui);
    heading(ui, "started with");
    let from = match process::takes_model(c) {
        true => "the options of the running server".to_owned(),
        false => format!("the options of the running server. change them in {}", c.server_command.trim()),
    };
    text(ui, from, t.small, t.muted);
    ui.add_space(6.0);
    for (name, value) in all {
        ui.horizontal_top(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(130.0, 20.0), Sense::hover());
            let name = elided(ui, name, regular(t.small), t.muted, r.width());
            ui.painter().galley(r.left_top(), name, t.muted);
            // A long path goes on in the next line.
            ui.add(Label::new(RichText::new(value).size(t.small).color(t.ink)).wrap());
        });
    }
}

/// The version of Huli, and who made it.
fn about_huli(ui: &mut Ui) {
    let t = t();
    welcome(ui, 0.08, "huli", "chat and code with a model on your own computer");
    ui.add_space(22.0);
    let (author, email) = env!("CARGO_PKG_AUTHORS").split_once(" <").unwrap_or_default();
    let rows = [
        ("version", env!("CARGO_PKG_VERSION")),
        ("author", author),
        ("github", "HungLuuSB"),
        ("email", email.trim_end_matches('>')),
        ("license", env!("CARGO_PKG_LICENSE")),
    ];
    for (name, value) in rows {
        setting_in(ui, vec2(ui.available_width(), 26.0), name, &mut |ui| {
            text(ui, value, t.text, t.ink);
        });
    }
}

/// A line between two groups of settings.
pub fn divider(ui: &mut Ui) {
    ui.add_space(12.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0, t().line));
    ui.add_space(10.0);
}

/// A row of the settings with an explanation below its control, which gets its width.
pub fn field(ui: &mut Ui, name: &str, about: &str, add: &mut dyn FnMut(&mut Ui, f32)) {
    let t = t();
    let width = ui.available_width();
    setting_in(ui, vec2(width, 32.0), name, &mut |ui| add(ui, width - 136.0));
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(136.0);
        text(ui, about, t.small, t.muted);
    });
    ui.add_space(4.0);
}

/// A control of any height, with its name at the left.
pub fn beside(ui: &mut Ui, name: &str, add: &mut dyn FnMut(&mut Ui)) {
    let t = t();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let size = vec2(136.0, if name.is_empty() { 1.0 } else { 32.0 });
        ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_size(size);
            text(ui, name, t.small, t.muted);
        });
        ui.vertical(add);
    });
    ui.add_space(4.0);
}

/// A setting with one entry in each line.
pub fn several(ui: &mut Ui, name: &str, about: &str, hint: &str, value: &mut String) {
    let t = t();
    beside(ui, name, &mut |ui| {
        long_text(ui, value, hint, t.ink);
        text(ui, about, t.small, t.muted);
    });
}

/// A box for a text of several lines.
pub fn long_text(ui: &mut Ui, value: &mut String, hint: &str, color: Color32) {
    let t = t();
    panel(t.bg, t.line, Margin::symmetric(8, 6)).show(ui, |ui| {
        egui::TextEdit::multiline(value)
            .hint_text(RichText::new(hint).color(t.muted))
            .text_color(color)
            .desired_rows(3)
            .desired_width(f32::INFINITY)
            .frame(Frame::NONE)
            .margin(Margin::ZERO)
            .show(ui);
    });
}

fn reply_settings(ui: &mut Ui, c: &mut Config) {
    let t = t();
    heading(ui, "instructions");
    text(ui, "for every chat without a preset. short ones make replies start sooner. code mode has its own", t.small, t.muted);
    long_text(ui, &mut c.system_prompt, "", t.ink);
    divider(ui);
    heading(ui, "memory");
    let size = c.remembered().chars().count().div_ceil(4) as u64;
    let size = if size == 0 { String::new() } else { format!(". takes about {} tokens of the context", count(size)) };
    field(ui, "remember", &format!("the model gets these notes in every chat and session. only you write them{size}"), &mut |ui, _| {
        let options = [(true, "on".to_owned()), (false, "off".to_owned())];
        c.memory = choices(ui, c.memory, &options).unwrap_or(c.memory);
    });
    let hint = "one note in each line, or type /remember and a note in any chat";
    long_text(ui, &mut c.memories, hint, if c.memory { t.ink } else { t.muted });
    divider(ui);
    heading(ui, "web");
    let about = "the model may search the web and read pages, in chats and in code mode. searches and the addresses of \
                 pages go to exa.ai, a free service that also uses them to train its models";
    field(ui, "search", about, &mut |ui, _| {
        let options = [(true, "on".to_owned()), (false, "off".to_owned())];
        c.web = choices(ui, c.web, &options).unwrap_or(c.web);
    });
    let about = "the address of your own server, to search with it instead. huli then reads the pages itself";
    field(ui, "searxng", about, &mut |ui, w| {
        input(ui, &mut c.search_address, "none, for example http://127.0.0.1:8888", w);
    });
    divider(ui);
    heading(ui, "long work");
    let about = "summarizes the older messages when the context is this full. the chat stays visible";
    field(ui, "auto compact", about, &mut |ui, _| {
        let options = AUTO_COMPACT.map(|p| (p, percent(p)));
        c.auto_compact = choices(ui, c.auto_compact, &options).unwrap_or(c.auto_compact);
    });
    let about = "tells the desktop when a long reply is ready or the model asks, and this window is not in use";
    field(ui, "notify", about, &mut |ui, _| {
        let options = [(true, "on".to_owned()), (false, "off".to_owned())];
        c.notify = choices(ui, c.notify, &options).unwrap_or(c.notify);
    });
    divider(ui);
    heading(ui, "parameters");
    text(ui, "for every chat whose preset has no others. drag a number, or click to type. auto leaves it to the server", t.small, t.muted);
    parameters(ui, c);
    let d = Config::default();
    let own = (d.temperature, d.thinking_budget, d.sampling);
    let same = (c.temperature, c.thinking_budget, c.sampling.clone()) == own;
    if button("reset parameters").icon(Icon::Retry).kind(Kind::Small).enabled(!same).show(ui).clicked() {
        (c.temperature, c.thinking_budget, c.sampling) = own;
    }
}

/// What the agent may do without asking.
fn access_settings(ui: &mut Ui, c: &mut Config, sandbox: bool) {
    let t = t();
    heading(ui, "access");
    text(ui, "what the model may do in a project without asking you", t.small, t.muted);
    let auto = match sandbox {
        true => {
            "changes files of the project, and runs commands in a sandbox: without internet, and with write access \
             only to the project. asks about anything else"
        }
        false => "changes files of the project. commands still ask, because bubblewrap is not installed",
    };
    let full = "complete power over your account. the model can change or delete any of your files, run any command \
                and send anything to the internet, and you are not asked. one mistake, or a trick in a text it reads, \
                can cost you your data. use it only with backups";
    let all = [
        (Access::Ask, "reads the project, and asks before every change and command", t.muted),
        (Access::Auto, auto, t.muted),
        (Access::Full, full, t.warning),
    ];
    for (access, about, color) in all {
        if option(ui, &access.name(), about, color, c.access == access) {
            c.access = access;
        }
    }
    divider(ui);
    heading(ui, "rules for auto");
    field(ui, "always ask", "commands with one of these words, separated by commas", &mut |ui, w| {
        input(ui, &mut c.ask_first, "none", w);
    });
    field(ui, "no sandbox", "commands that need the internet, for example cargo fetch, npm install", &mut |ui, w| {
        input(ui, &mut c.run_freely, "none", w);
    });
    divider(ui);
    heading(ui, "after a change");
    let about = match sandbox {
        true => "looks for new errors after each change of the model, for example with cargo check in the sandbox, and tells it. that can take a few seconds",
        false => "looks for new errors after each change of the model, and tells it. only for single files, because bubblewrap is not installed",
    };
    field(ui, "find errors", about, &mut |ui, _| {
        let options = [(true, "on".to_owned()), (false, "off".to_owned())];
        c.check_changes = choices(ui, c.check_changes, &options).unwrap_or(c.check_changes);
    });
    divider(ui);
    heading(ui, "agent");
    field(ui, "program", "the pi coding agent", &mut |ui, w| {
        input(ui, &mut c.agent_command, "pi", w);
    });
    divider(ui);
    heading(ui, "editor");
    let about = "Huli has a simple editor. name your own one here, for example code, zed, or foot nvim, for a button that opens files there";
    field(ui, "your own", about, &mut |ui, w| {
        input(ui, &mut c.editor, "none", w);
    });
}

/// A choice with a longer explanation. Returns true when it was picked.
fn option(ui: &mut Ui, name: &str, about: &str, color: Color32, on: bool) -> bool {
    let t = t();
    let width = ui.available_width();
    let format = egui::TextFormat {
        font_id: regular(t.small),
        color,
        line_height: Some((t.small * t.line_height).round()),
        ..Default::default()
    };
    let mut job = egui::text::LayoutJob::single_section(about.to_owned(), format);
    job.wrap.max_width = width - 90.0;
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let (r, response) = ui.allocate_exact_size(vec2(width, galley.size().y + 16.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(egui::Role::RadioButton, true, on, format!("{name}: {about}")));
    let warns = color == t.warning;
    let line = match (on, warns) {
        (true, true) => t.warning,
        (true, _) => t.ink,
        _ if response.hovered() => t.muted,
        _ => t.line,
    };
    let fill = if on { t.surface } else { t.bg };
    ui.painter().rect(r, t.radius * 0.6, fill, Stroke::new(1.0, line), egui::StrokeKind::Inside);
    let ink = if warns { t.warning } else if on { t.ink } else { t.muted };
    let label = elided(ui, name, bold(t.text), ink, 60.0);
    ui.painter().galley((r.min + vec2(14.0, 8.0)).round(), label, ink);
    ui.painter().galley((r.min + vec2(76.0, 8.0)).round(), galley, color);
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// What the model reads. The server only says whether it reads pictures: some of these models
/// read videos too, others refuse them. It ignores sound without saying so.
fn inputs(images: bool) -> &'static str {
    if images { "text, pictures" } else { "text" }
}

/// A row of the settings: a name and its control.
pub fn setting(ui: &mut Ui, name: &str, add: &mut dyn FnMut(&mut Ui)) {
    let width = ui.available_width();
    setting_in(ui, vec2(width, 24.0), name, add);
}

/// The same with a fixed size, for taller controls and for several next to each other.
pub fn setting_in(ui: &mut Ui, size: egui::Vec2, name: &str, add: &mut dyn FnMut(&mut Ui)) {
    let t = t();
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_size(size);
        let (r, response) = ui.allocate_exact_size(vec2(130.0, 24.0), Sense::hover());
        response.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, name));
        ui.painter().text(r.left_center(), egui::Align2::LEFT_CENTER, name, regular(t.small), t.muted);
        add(ui);
    });
}

pub fn parameters(ui: &mut Ui, c: &mut Config) {
    let t = t();
    let about = |ui: &mut Ui, s: &str| {
        ui.add_space(6.0);
        ui.add(Label::new(RichText::new(s).size(t.small).color(t.muted)).selectable(false).truncate());
    };
    let size = vec2(90.0, 24.0);
    setting(ui, "temperature", &mut |ui| {
        ui.add_sized(size, egui::DragValue::new(&mut c.temperature).range(0.0..=2.0).speed(0.01).fixed_decimals(2));
        about(ui, "0 is predictable, higher is more varied");
    });
    let Sampling { top_p, top_k, min_p, repeat_penalty, presence_penalty, frequency_penalty, dry_multiplier, max_tokens, stop } =
        &mut c.sampling;
    let share = |ui: &mut Ui, name: &str, value: &mut f32, most: f32, note: &str| {
        setting(ui, name, &mut |ui| {
            ui.add_sized(size, auto(egui::DragValue::new(value).range(0.0..=most).speed(0.01), 2));
            about(ui, note);
        });
    };
    let number = |ui: &mut Ui, name: &str, value: &mut u32, most: u32, speed: f32, note: &str| {
        setting(ui, name, &mut |ui| {
            ui.add_sized(size, auto(egui::DragValue::new(value).range(0..=most).speed(speed), 0));
            about(ui, note);
        });
    };
    share(ui, "top p", top_p, 1.0, "only the likeliest words, up to this share together");
    number(ui, "top k", top_k, 1000, 0.2, "only this many of the likeliest words");
    share(ui, "min p", min_p, 1.0, "no words below this share of the likeliest one");
    share(ui, "repeat penalty", repeat_penalty, 2.0, "above 1 avoids recent words, 1.1 is usual");
    share(ui, "presence penalty", presence_penalty, 2.0, "avoids words that were used, 1.5 helps against loops");
    share(ui, "frequency penalty", frequency_penalty, 2.0, "avoids words more, the more often they were used");
    share(ui, "dry", dry_multiplier, 2.0, "avoids repeating whole passages, 0.8 is usual");
    number(ui, "longest reply", max_tokens, 65_536, 16.0, "in tokens, with the thinking");
    setting(ui, "thinking budget", &mut |ui| {
        notches(ui, "thinking budget", 200.0, &mut c.thinking_budget, &BUDGETS);
        ui.add_space(6.0);
        ui.add_sized(size, auto(egui::DragValue::new(&mut c.thinking_budget).range(0..=1_000_000).speed(16.0), 0));
        about(ui, "tokens to think with");
    });
    let width = ui.available_width();
    setting_in(ui, vec2(width, 32.0), "stop at", &mut |ui| {
        input(ui, stop, "none", 90.0 + 60.0);
        about(ui, "ends the reply before this text");
    });
}

/// The usual limits for thinking. The number next to the slider takes every other one.
const BUDGETS: [u32; 9] = [0, 512, 1024, 2048, 4096, 8192, 16_384, 32_768, 65_536];

/// A slider that stops only at these values. One between two of them is shown between their marks.
fn notches(ui: &mut Ui, name: &str, width: f32, value: &mut u32, all: &[u32]) {
    let t = t();
    let (r, response) = ui.allocate_exact_size(vec2(width, 24.0), Sense::click_and_drag());
    let last = all.len() - 1;
    let line = Rect::from_center_size(r.center(), vec2(r.width() - 12.0, 3.0));
    let x = |at: f32| line.left() + line.width() * at / last as f32;
    if let Some(p) = response.interact_pointer_pos().filter(|_| response.dragged() || response.clicked()) {
        *value = all[((p.x - line.left()) / line.width() * last as f32).round().clamp(0.0, last as f32) as usize];
        response.request_focus();
    }
    if response.has_focus() {
        let keys = egui::EventFilter { horizontal_arrows: true, ..Default::default() };
        ui.memory_mut(|m| m.set_focus_lock_filter(response.id, keys));
        let (less, more) = ui.input(|i| (i.key_pressed(Key::ArrowLeft), i.key_pressed(Key::ArrowRight)));
        if more {
            *value = all.iter().copied().find(|a| *a > *value).unwrap_or(*value);
        } else if less {
            *value = all.iter().rev().copied().find(|a| *a < *value).unwrap_or(*value);
        }
    }
    let now = between(*value, all);
    response.widget_info(|| WidgetInfo::slider(true, (*value).into(), name));
    let painter = ui.painter();
    painter.rect_filled(line, 1.5, t.muted.gamma_multiply(0.3));
    painter.rect_filled(Rect::from_min_max(line.min, pos2(x(now), line.bottom())), 1.5, t.accent);
    for at in 0..=last {
        let color = if at as f32 <= now { t.accent } else { t.muted.gamma_multiply(0.6) };
        painter.circle_filled(pos2(x(at as f32), line.center().y), 2.5, color);
    }
    painter.circle_filled(pos2(x(now), line.center().y), if response.hovered() || response.has_focus() { 6.5 } else { 5.5 }, t.accent);
    let p = ui.input(|i| i.pointer.hover_pos()).unwrap_or(r.center());
    let near = all[((p.x - line.left()) / line.width() * last as f32).round().clamp(0.0, last as f32) as usize];
    response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(if near == 0 { "auto".to_owned() } else { near.to_string() });
}

/// The place of a value among these, 1.5 in the middle of the second and the third.
fn between(value: u32, all: &[u32]) -> f32 {
    match all.iter().position(|a| *a >= value) {
        Some(at) if all[at] == value || at == 0 => at as f32,
        Some(at) => at as f32 - (all[at] - value) as f32 / (all[at] - all[at - 1]) as f32,
        None => all.len() as f32 - 1.0,
    }
}

/// Shows 0 as "auto".
fn auto(value: egui::DragValue<'_>, decimals: usize) -> egui::DragValue<'_> {
    value
        .custom_formatter(move |v, _| if v == 0.0 { "auto".into() } else { format!("{v:.decimals$}") })
        .custom_parser(|s| if s.trim() == "auto" { Some(0.0) } else { s.trim().parse().ok() })
}

/// A file of a message: a picture of this height, or a chip with its name. Returns true when
/// it was taken out.
fn file(
    ui: &mut Ui,
    f: &File,
    height: Option<f32>,
    removable: bool,
    thumbs: &mut HashMap<String, Option<egui::TextureHandle>>,
    wanted: &mut Vec<String>,
) -> bool {
    let t = t();
    let picture = f.kind == FileKind::Image && f.size.0 > 0 && f.size.1 > 0;
    let large = height.filter(|_| picture);
    let cross = if removable { 22.0 } else { 0.0 };
    let note = if f.tokens > 0 { format!("~{} tok", count(f.tokens.max(1))) } else { String::new() };
    let name = elided(ui, &f.name, regular(t.small), t.ink, 260.0);
    let note = elided(ui, &note, regular(t.small), t.muted, 100.0);
    let size = match large {
        Some(h) => vec2((h * f.size.0 as f32 / f.size.1 as f32).clamp(h * 0.4, h * 2.5), h).round(),
        None => vec2(30.0 + name.size().x + if f.tokens > 0 { 10.0 + note.size().x } else { 0.0 } + 9.0 + cross, 28.0),
    };
    let (r, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Image, true, &f.name));
    let p = ui.painter();
    p.rect(r, t.radius * 0.6, t.bg, Stroke::new(1.0, t.line), egui::StrokeKind::Inside);
    let icon = Rect::from_center_size(pos2(r.left() + 16.0, r.center().y), vec2(13.0, 13.0));
    if picture {
        match thumbs.get(&f.copy) {
            Some(Some(texture)) => {
                // Cut to the place, not squeezed.
                let place = if large.is_some() { r.shrink(1.0) } else { icon.expand(2.5) };
                let have = texture.resolution_vec2();
                let scale = (place.width() / have.x).max(place.height() / have.y);
                let uv = Rect::from_center_size(pos2(0.5, 0.5), place.size() / (have * scale));
                p.image(texture.id(), place, uv, Color32::WHITE);
            }
            Some(None) => {}
            None => {
                thumbs.insert(f.copy.clone(), None);
                wanted.push(f.copy.clone());
            }
        }
    } else {
        (if f.kind == FileKind::Text { Icon::File } else { Icon::Video }).paint(p, icon, t.muted);
    }
    if large.is_none() {
        let y = |g: &egui::Galley| r.center().y - g.size().y / 2.0;
        let after = r.left() + 40.0 + name.size().x;
        p.galley(pos2(r.left() + 30.0, y(&name)).round(), name, t.ink);
        p.galley(pos2(after, y(&note)).round(), note, t.muted);
    }
    let response = match thumbs.get(&f.copy) {
        // The chip's picture is tiny, so pointing at it shows more.
        Some(Some(texture)) if large.is_none() => response.on_hover_ui(|ui| {
            ui.add(egui::Image::new(texture).max_size(vec2(260.0, 260.0)));
        }),
        _ => response.on_hover_text(&f.name),
    };
    if !removable {
        return false;
    }
    let at = Rect::from_min_size(pos2(r.right() - 21.0, if large.is_some() { r.top() + 2.0 } else { r.center().y - 9.5 }), vec2(19.0, 19.0));
    let x = ui.interact(at, response.id.with("remove"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    x.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, format!("remove {}", f.name)));
    if large.is_some() {
        ui.painter().rect_filled(at, t.radius * 0.6, t.bg);
    }
    Icon::Close.paint(ui.painter(), at.shrink(3.5), if x.hovered() { t.ink } else { t.muted });
    x.clicked()
}

/// A line of a menu: a name, what it does, and a note at the right end.
pub fn line(ui: &mut Ui, [name, about, note]: [&str; 3], names: f32, width: f32, marked: bool, ready: bool) -> egui::Response {
    let t = t();
    let sense = if ready { Sense::click() } else { Sense::hover() };
    let (r, response) = ui.allocate_exact_size(vec2(width, 27.0), sense);
    response.widget_info(|| WidgetInfo::selected(egui::Role::MenuItem, ready, marked, name));
    if marked || ready && response.hovered() {
        ui.painter().rect_filled(r, t.radius * 0.6, t.line);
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

/// The start and the end of a long name, such as that of a branch.
fn short_name(name: &str) -> String {
    let all: Vec<char> = name.chars().collect();
    if all.len() <= 26 {
        return name.to_owned();
    }
    all[..14].iter().chain(['…'].iter()).chain(&all[all.len() - 11..]).collect()
}

/// How free the model is with the next message of a session.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    Access(Access),
    Plan,
}

impl Way {
    const ALL: [Self; 4] = [Self::Access(Access::Ask), Self::Plan, Self::Access(Access::Auto), Self::Access(Access::Full)];

    fn name(self) -> String {
        match self {
            Self::Access(a) => a.name(),
            Self::Plan => "plan".into(),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Access(Access::Ask) => Icon::Hand,
            Self::Plan => Icon::Plan,
            Self::Access(Access::Auto) => Icon::Shield,
            Self::Access(Access::Full) => Icon::Warning,
        }
    }

    fn about(self, sandbox: bool) -> &'static str {
        match self {
            Self::Access(Access::Ask) => "asks before every change and command",
            Self::Plan => "writes the steps first, and you can change them",
            Self::Access(Access::Auto) if sandbox => "works alone in the project, commands in a sandbox",
            Self::Access(Access::Auto) => "changes files alone, commands still ask",
            Self::Access(Access::Full) => "asks nothing. a mistake can cost you your files",
        }
    }
}

fn way_row(ui: &mut Ui, way: Way, about: &str, width: f32, on: bool) -> egui::Response {
    let t = t();
    let (r, response) = ui.allocate_exact_size(vec2(width, 44.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(egui::Role::MenuItem, true, on, way.name()));
    let p = ui.painter();
    if response.hovered() {
        p.rect_filled(r, t.radius * 0.6, t.line);
    }
    let full = way == Way::Access(Access::Full);
    let (ink, dim) = if full { (t.warning, t.warning) } else { (t.ink, t.muted) };
    let icon = |icon: Icon, x: f32, color| icon.paint(p, Rect::from_center_size(pos2(x, r.center().y), vec2(15.0, 15.0)), color);
    icon(way.icon(), r.left() + 18.0, if on || full { ink } else { t.muted });
    if on {
        icon(Icon::Check, r.right() - 16.0, ink);
    }
    for (text, size, color, y) in [(way.name().as_str(), t.text, ink, -9.0), (about, t.small, dim, 9.0)] {
        let galley = elided(ui, text, regular(size), color, width - 70.0);
        p.galley(pos2(r.left() + 38.0, r.center().y + y - galley.size().y / 2.0).round(), galley, color);
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// The commands next to the message box. Returns the clicked line.
fn command_list(area: &egui::Response, above: bool, commands: &[super::commands::Command], marked: usize, moved: bool, keys: &str) -> Option<usize> {
    let t = t();
    let width = area.rect.width() - 10.0;
    let mut picked = None;
    egui::Popup::from_response(area)
        .id(Id::unique("commands"))
        .open(true)
        .align(if above { egui::RectAlign::TOP_START } else { egui::RectAlign::BOTTOM_START })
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
                let most = if commands.iter().all(|c| c.about.is_empty()) { width - 50.0 } else { width * 0.4 };
                let names = (longest as f32 * t.text * 0.6).min(most);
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
                let keys = RichText::new(keys).size(t.label).color(t.muted);
                ui.add(Label::new(keys).selectable(false));
            });
        });
    picked
}

impl App {
    /// The themes as small previews, and the colors of the chosen one. These apply at once.
    pub fn theme_choice(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let columns = 4;
        let gap = 6.0;
        let width = ((ui.available_width() - gap * (columns - 1) as f32) / columns as f32).floor();
        let mut picked = None;
        for names in theme::NAMES.chunks(columns) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for name in names {
                    if preview(ui, name, &self.theme(name), width, *name == self.config.theme) {
                        picked = Some(*name);
                    }
                }
            });
        }
        if let Some(name) = picked {
            self.view.code = None;
            self.set_theme(&ctx, name);
        }
    }

    /// The themes, and the colors of the one that is chosen.
    fn theme_settings(&mut self, ui: &mut Ui) {
        self.theme_choice(ui);
        let ctx = ui.ctx().clone();
        let changed = self.config.colors.contains_key(&self.config.theme);
        ui.horizontal(|ui| {
            let open = self.view.customize;
            let icon = if open { Icon::Down } else { Icon::Right };
            if button("customize colors").icon(icon).kind(Kind::Quiet).show(ui).clicked() {
                self.view.customize = !open;
            }
            if changed && button("reset colors").icon(Icon::Retry).kind(Kind::Quiet).show(ui).clicked() {
                self.view.code = None;
                let mut config = self.config.clone();
                config.colors.remove(&config.theme);
                self.set_config(config);
                self.recolor(&ctx);
            }
        });
        if self.view.customize {
            let look = self.theme(&self.config.theme);
            for pair in theme::COLORS.chunks(2) {
                ui.horizontal(|ui| {
                    for (key, label) in pair {
                        self.color_setting(ui, key, label, look.color(key));
                    }
                });
            }
        }
        // Dragging in the picker changes a color many times, so wait for the end to save.
        if self.view.recolored && !ui.input(|i| i.pointer.any_down()) {
            self.view.recolored = false;
            self.disk.save_config(&self.config);
        }
    }

    /// A color: a picker, and its code to type or paste.
    fn color_setting(&mut self, ui: &mut Ui, key: &'static str, label: &str, now: Color32) {
        let mut color = now;
        let size = vec2(((ui.max_rect().width() - 6.0) / 2.0).floor(), 32.0);
        setting_in(ui, size, label, &mut |ui| {
            egui::color_picker::color_edit_button_srgba(ui, &mut color, egui::color_picker::Alpha::Opaque);
            let mut code = match &self.view.code {
                Some((k, text)) if *k == key => text.clone(),
                _ => theme::hex(now),
            };
            let r = input(ui, &mut code, "#rrggbb", 90.0);
            r.widget_info(|| WidgetInfo::labeled(egui::Role::TextInput, true, format!("{label} code")));
            if r.has_focus() {
                if r.changed()
                    && let Some(c) = theme::parse_color(&code)
                {
                    color = c;
                }
                self.view.code = Some((key, code));
            } else if r.lost_focus() {
                self.view.code = None;
            }
        });
        if color != now {
            let name = self.config.theme.clone();
            self.config.colors.entry(name).or_default().insert(key.into(), theme::hex(color));
            self.view.recolored = true;
            let ctx = ui.ctx().clone();
            self.recolor(&ctx);
        }
    }

    /// These apply at once.
    pub fn layout_choice(&mut self, ui: &mut Ui) {
        let mut l = self.config.layout.clone();
        let now = l.preset();
        let columns = Preset::ALL.len();
        let width = ((ui.available_width() - 6.0 * (columns - 1) as f32) / columns as f32).floor();
        ui.horizontal(|ui| {
            for p in Preset::ALL {
                if layout_preview(ui, *p, width, Some(*p) == now) {
                    l = l.with(*p);
                }
            }
        });
        if l != self.config.layout {
            let ctx = ui.ctx().clone();
            self.set_layout(&ctx, l);
        }
    }

    /// The font of the window, and its size. Each change shows at once.
    pub fn letter_settings(&mut self, ui: &mut Ui) {
        let t = t();
        self.find_fonts();
        let mut l = self.config.letters.clone();
        let now = if l.font.is_empty() { "the one of the theme" } else { &l.font }.to_owned();
        setting(ui, "font", &mut |ui| {
            let r = button(&now).trailing(Icon::Down).kind(Kind::Small).show(ui);
            egui::Popup::menu(&r).gap(4.0).frame(panel(t.surface, t.line, Margin::same(4))).show(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                    let all = self.view.fonts.iter().flatten().map(String::as_str);
                    for name in std::iter::once("").chain(all) {
                        let label = if name.is_empty() { "the one of the theme" } else { name };
                        if line(ui, [label, "", ""], 300.0, 340.0, *name == l.font, true).clicked() {
                            l.font = name.to_owned();
                            ui.close();
                        }
                    }
                });
            });
        });
        // What is chosen in theme.toml is not in the list, and then nothing is marked.
        let sizes = [12.0, 13.0, 14.0, 15.0, 16.0, 18.0].map(|s: f32| (s, s.to_string()));
        setting(ui, "text size", &mut |ui| l.size = choices(ui, t.text, &sizes).unwrap_or(l.size));
        let heights = [(1.35, "tight".to_owned()), (1.55, "normal".to_owned()), (1.8, "loose".to_owned())];
        setting(ui, "line height", &mut |ui| l.line_height = choices(ui, t.line_height, &heights).unwrap_or(l.line_height));
        if l != self.config.letters {
            let ctx = ui.ctx().clone();
            let mut config = self.config.clone();
            config.letters = l;
            self.set_config(config);
            self.recolor(&ctx);
            self.view.rearranged();
        }
    }

    fn layout_settings(&mut self, ui: &mut Ui) {
        self.layout_choice(ui);
        let mut l = self.config.layout.clone();
        ui.add_space(4.0);
        fn names<T: Copy + std::fmt::Debug>(all: &[T]) -> Vec<(T, String)> {
            all.iter().map(|v| (*v, format!("{v:?}").to_lowercase())).collect()
        }
        let row = setting;
        row(ui, "chats", &mut |ui| l.chats = choices(ui, l.chats, &names(Chats::ALL)).unwrap_or(l.chats));
        row(ui, "files", &mut |ui| l.files = choices(ui, l.files, &names(Files::ALL)).unwrap_or(l.files));
        let shown = [(true, "shown".to_owned()), (false, "hidden".to_owned())];
        row(ui, "info panel", &mut |ui| l.info = choices(ui, l.info, &shown).unwrap_or(l.info));
        row(ui, "message box", &mut |ui| l.input = choices(ui, l.input, &names(Input::ALL)).unwrap_or(l.input));
        row(ui, "messages", &mut |ui| l.messages = choices(ui, l.messages, &names(Messages::ALL)).unwrap_or(l.messages));
        row(ui, "panels", &mut |ui| l.panels = choices(ui, l.panels, &names(Panels::ALL)).unwrap_or(l.panels));
        row(ui, "corners", &mut |ui| l.corners = choices(ui, l.corners, &names(Corners::ALL)).unwrap_or(l.corners));
        row(ui, "text width", &mut |ui| l.width = choices(ui, l.width, &names(Width::ALL)).unwrap_or(l.width));
        row(ui, "status bar", &mut |ui| l.status = choices(ui, l.status, &names(Status::ALL)).unwrap_or(l.status));
        let sizes = [90, 100, 110, 125, 150].map(|p| (p, format!("{p}%")));
        row(ui, "size", &mut |ui| l.size = choices(ui, l.size, &sizes).unwrap_or(l.size));
        if l != self.config.layout {
            let ctx = ui.ctx().clone();
            self.set_layout(&ctx, l);
        }
    }
}

impl App {
    /// What the loaded model can do, and how it writes. The server keeps these, not Huli.
    fn model_settings(&mut self, ui: &mut Ui) {
        let t = t();
        let s = self.snapshot.clone();
        if !s.online() {
            text(ui, "shown while the server runs", t.small, t.muted);
            return;
        }
        setting(ui, "reads", &mut |ui| {
            text(ui, inputs(s.images), t.small, t.ink);
            if s.images {
                text(ui, "some models also video", t.small, t.muted);
            }
        });
        let Some(now) = s.mtp.filter(|_| !s.model_id.is_empty()) else { return };
        setting(ui, "mtp", &mut |ui| {
            if self.active.is_some() || self.reloading || self.unloading || matches!(s.state, State::Loading | State::Reading | State::Generating) {
                text(ui, format!("{}, can be changed when the model is free", mtp(now)), t.small, t.muted);
                return;
            }
            let mut options: Vec<_> = (0..=4).map(|n| (n, mtp(n))).collect();
            if now > 4 {
                options.push((now, mtp(now)));
            }
            if let Some(n) = choices(ui, now, &options).filter(|n| *n != now) {
                self.set_mtp(n);
            }
        });
        text(
            ui,
            "mtp guesses this many tokens ahead, which can make replies faster. a change loads the model again, \
             and lasts until the server restarts",
            t.small,
            t.muted,
        );
    }
}

fn mtp(n: u64) -> String {
    if n == 0 { "off".into() } else { n.to_string() }
}

/// A small drawing of a layout with its name. Returns true when it was picked.
fn layout_preview(ui: &mut Ui, preset: Preset, width: f32, on: bool) -> bool {
    let t = t();
    let l = store::Layout::default().with(preset);
    let (r, response) = ui.allocate_exact_size(vec2(width, 104.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(egui::Role::RadioButton, true, on, preset.name()));
    let p = ui.painter();
    let line = if on { t.ink } else if response.hovered() { t.muted } else { t.line };
    p.rect(r, t.radius * 0.6, t.bg, Stroke::new(1.0, line), egui::StrokeKind::Inside);
    let label = elided(ui, &preset.name(), regular(t.small), if on { t.ink } else { t.muted }, width - 16.0);
    p.galley(pos2(r.left() + 9.0, r.bottom() - 21.0).round(), label, t.ink);

    let round = if l.corners == Corners::Round { 3.0 } else { 0.0 };
    let tiles = l.panels == Panels::Tiles;
    let dim = t.muted.gamma_multiply(0.45);
    let fill = |r: Rect, c: Color32| p.rect_filled(r, round, c);
    let part = |r: Rect| match l.panels {
        Panels::Flat => fill(r, t.surface),
        _ => p.rect(r, round, if tiles { t.surface } else { t.bg }, Stroke::new(1.0, dim), egui::StrokeKind::Inside),
    };
    let lines = |r: Rect, n: usize, short: f32| {
        for i in 0..n {
            let w = r.width() * if i % 3 == 2 { short * 0.6 } else { short };
            fill(Rect::from_min_size(pos2(r.left(), r.top() + i as f32 * 6.0), vec2(w, 2.0)), dim);
        }
    };
    let mut rest = Rect::from_min_max(r.min + vec2(9.0, 9.0), pos2(r.right() - 9.0, r.bottom() - 27.0));
    let gap = if tiles { 3.0 } else { 0.0 };
    match l.chats {
        Chats::Left | Chats::Right => {
            let (side, other) = match l.chats {
                Chats::Left => rest.split_left_right_at_x(rest.left() + 26.0),
                _ => {
                    let (a, b) = rest.split_left_right_at_x(rest.right() - 26.0);
                    (b, a)
                }
            };
            part(side);
            let (rail, list) = match l.chats {
                Chats::Left => (side.left() + 4.0, side.with_min_x(side.left() + 4.0)),
                _ => (side.right() - 4.0, side.with_max_x(side.right() - 4.0)),
            };
            for i in 0..3 {
                fill(Rect::from_center_size(pos2(rail, side.top() + 6.0 + i as f32 * 6.0), vec2(2.0, 2.0)), if i == 0 { t.accent } else { dim });
            }
            lines(list.shrink(5.0), 5, 1.0);
            rest = other;
            if l.chats == Chats::Left { rest.min.x += gap } else { rest.max.x -= gap }
        }
        Chats::Top => {
            let (top, other) = rest.split_top_bottom_at_y(rest.top() + 9.0);
            part(top);
            for i in 0..3 {
                fill(Rect::from_min_size(top.min + vec2(4.0 + i as f32 * 20.0, 3.5), vec2(15.0, 2.0)), if i == 0 { t.accent } else { dim });
            }
            rest = other;
            rest.min.y += gap;
        }
        Chats::Hidden => {}
    }
    if l.files != Files::Hidden {
        let (files, other) = match l.files {
            Files::Left => rest.split_left_right_at_x(rest.left() + 24.0),
            _ => {
                let (a, b) = rest.split_left_right_at_x(rest.right() - 24.0);
                (b, a)
            }
        };
        part(files);
        for (i, inside) in [0.0, 4.0, 4.0, 0.0, 0.0].into_iter().enumerate() {
            let start = files.min + vec2(5.0 + inside, 5.0 + i as f32 * 6.0);
            fill(Rect::from_min_size(start, vec2(files.width() - 10.0 - inside, 2.0)), dim);
        }
        rest = other;
        if l.files == Files::Left { rest.min.x += gap } else { rest.max.x -= gap }
    }
    part(rest);
    let page = rest.shrink(5.0);
    let page = Rect::from_center_size(page.center(), vec2(page.width() * [0.6, 0.85, 1.0, 1.0][l.width as usize], page.height()));
    let y = match l.input {
        Input::Top => page.top(),
        Input::Center => page.center().y - 5.0,
        Input::Bottom => page.bottom() - 10.0,
    };
    let place = Rect::from_min_size(pos2(page.left(), y), vec2(page.width(), 10.0));
    p.rect(place, round, t.bg, Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
    if l.input != Input::Center {
        let text = if l.input == Input::Top { page.with_min_y(page.top() + 16.0) } else { page };
        match l.messages {
            Messages::Bubbles => {}
            Messages::Boxes => {
                p.rect(text.with_max_y(text.top() + 10.0).with_min_x(text.left() + text.width() * 0.45), round, t.bg, Stroke::new(1.0, dim), egui::StrokeKind::Inside);
                p.rect(Rect::from_min_size(text.min + vec2(0.0, 14.0), vec2(text.width(), 16.0)), round, t.bg, Stroke::new(1.0, dim), egui::StrokeKind::Inside);
            }
            Messages::Compact => lines(text, 5, 0.9),
            Messages::Plain => {
                fill(Rect::from_min_max(pos2(text.left() + text.width() * 0.45, text.top()), pos2(text.right(), text.top() + 7.0)), dim);
                lines(text.translate(vec2(3.0, 13.0)), 3, 0.8);
            }
        }
    } else if l.messages == Messages::Bubbles {
        fill(Rect::from_min_size(pos2(page.right() - 24.0, page.top()), vec2(24.0, 8.0)), t.accent.gamma_multiply(0.6));
        fill(Rect::from_min_size(pos2(page.left(), page.top() + 11.0), vec2(34.0, 8.0)), dim);
    }
    response.on_hover_text(about_layout(preset)).on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// A theme's name in its own colors. Returns true when it was picked.
fn preview(ui: &mut Ui, name: &str, look: &theme::Theme, width: f32, on: bool) -> bool {
    let t = t();
    let (r, response) = ui.allocate_exact_size(vec2(width, 44.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
    let p = ui.painter();
    let line = if on { t.ink } else if response.hovered() { t.muted } else { t.line };
    p.rect(r, t.radius * 0.6, look.bg, Stroke::new(1.0, line), egui::StrokeKind::Inside);
    let galley = elided(ui, name, regular(t.small), look.ink, width - 18.0);
    p.galley((r.min + vec2(9.0, 6.0)).round(), galley, look.ink);
    let colors = [look.accent, look.code_keyword, look.code_string, look.code_number, look.code_function, look.muted];
    for (i, c) in colors.into_iter().enumerate() {
        p.rect_filled(Rect::from_min_size(pos2(r.left() + 9.0 + i as f32 * 14.0, r.bottom() - 15.0), vec2(10.0, 6.0)), 0.0, c);
    }
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// A centered column of at most `width`, with room at the sides.
pub fn centered<R>(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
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

pub fn heading(ui: &mut Ui, s: &str) {
    let t = t();
    let format = |color| egui::TextFormat { font_id: bold(16.0), color, ..Default::default() };
    let mut job = egui::text::LayoutJob::default();
    job.append(s, 0.0, format(t.accent));
    ui.add(Label::new(job).selectable(false));
}

/// The start of a new chat, this share of the height from the top.
pub fn welcome(ui: &mut Ui, down: f32, title: &str, about: &str) {
    let t = t();
    centered(ui, t.empty, |ui| {
        ui.add_space((ui.available_height() * down).round());
        ui.vertical_centered(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
            fox(ui.painter(), r);
            ui.add_space(10.0);
            ui.add(Label::new(RichText::new(title).font(bold(16.0)).color(t.accent)).selectable(false));
            ui.add(Label::new(RichText::new(about).size(t.small).color(t.muted)).selectable(false));
        });
    });
}

pub fn time(m: &Message) -> String {
    Local.timestamp_opt(m.at, 0).single().map(|d| d.format("%H:%M").to_string()).unwrap_or_default()
}

/// Draws a question. Returns true when "edit" was clicked.
fn user_message(
    ui: &mut Ui,
    m: &Message,
    shape: Messages,
    can_edit: bool,
    thumbs: &mut HashMap<String, Option<egui::TextureHandle>>,
    wanted: &mut Vec<String>,
) -> bool {
    let t = t();
    // Dense lines go over the whole width. Every other message is a box at the right, as wide as its text.
    let dense = shape == Messages::Compact;
    let frame = match shape {
        Messages::Boxes => panel(t.surface, t.line, Margin::symmetric(14, 9)),
        Messages::Plain => panel(t.surface, t.surface, Margin::symmetric(14, 9)),
        Messages::Bubbles => {
            let fill = t.bg.lerp_to_gamma(t.accent, 0.16);
            panel(fill, fill, Margin::symmetric(14, 9))
        }
        Messages::Compact => Frame::new(),
    };
    let room = ui.available_width();
    let edges = frame.total_margin().sum().x;
    let parts = said::parts(&m.text);
    let width = match dense {
        false => {
            let most = (room * 0.8 - edges).floor();
            let wide = |p: &Said| match p {
                Said::Text(job) => ui.fonts_mut(|f| f.layout_job(job.clone())).size().x,
                // With its edges, and room for its name and the button.
                Said::Code { text, .. } => text.lines().map(|l| elided(ui, l, regular(t.text), t.ink, most).size().x + 28.0).fold(180.0, f32::max),
            };
            let longest = parts.iter().map(wide).fold(0.0, f32::max);
            if m.files.is_empty() { (longest + 2.0).ceil().clamp(20.0, most) } else { most }
        }
        true => room,
    };
    let r = ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        if !dense {
            ui.add_space(room - width - edges);
        }
        frame.show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_width(width);
                if !m.files.is_empty() {
                    let alone = m.files.len() == 1;
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        for f in &m.files {
                            file(ui, f, alone.then_some(130.0), false, thumbs, wanted);
                        }
                    });
                    ui.add_space(4.0);
                }
                if m.text.is_empty() {
                    return;
                }
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if dense {
                        let prompt = egui::TextFormat {
                            font_id: bold(t.text),
                            color: t.accent,
                            line_height: Some((t.text * t.line_height).round()),
                            ..Default::default()
                        };
                        ui.add(Label::new(egui::text::LayoutJob::single_section(">".into(), prompt)).selectable(false));
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 8.0;
                        for (i, part) in parts.into_iter().enumerate() {
                            match part {
                                Said::Text(job) => _ = ui.add(Label::new(job).wrap()),
                                Said::Code { lang, text } => markdown::code(ui, i, &lang, &text),
                            }
                        }
                    });
                });
            });
        })
    });
    let r = r.inner;
    let area = r.response.rect;
    r.response.on_hover_text(time(m));
    // Next to the box, or over the end of the line, only while the pointer is here.
    let end = if dense { area.right() - 7.0 } else { area.left() - 6.0 };
    let place = Rect::from_min_max(pos2(end - 56.0, area.top() + 7.0), pos2(end, area.top() + 31.0));
    if !ui.rect_contains_pointer(if dense { area } else { area.with_min_x(place.left()) }) {
        return false;
    }
    let mut side = ui.new_child(egui::UiBuilder::new().id_salt("actions").max_rect(place).layout(Layout::right_to_left(Align::Center)));
    if dense {
        side.painter().rect_filled(place.with_min_x(end - if can_edit { 50.0 } else { 25.0 }), 0.0, t.surface);
    }
    side.spacing_mut().item_spacing.x = 2.0;
    if !m.text.is_empty() && icon_button(Icon::Copy, "copy message").show(&mut side).clicked() {
        side.ctx().copy_text(m.text.clone());
    }
    can_edit && icon_button(Icon::Edit, "edit message").show(&mut side).clicked()
}

#[derive(Clone, Copy)]
struct Style<'a> {
    /// The project of a session.
    folder: Option<&'a Path>,
    shape: Messages,
    last: bool,
    live: bool,
    /// When the tools of this reply began to run.
    since: Option<Instant>,
    retry: bool,
    /// Which answer to the question this is, and how many there are.
    answers: (usize, usize),
    /// Whether a new chat can go on from here.
    branch: bool,
    /// Whether its changes can be undone, or done again.
    undo: bool,
    redo: bool,
}

/// What the user clicked at a reply.
enum Asked {
    Retry,
    Answer(usize),
    Branch,
    Undo { redo: bool, force: bool },
    /// Leave the files as they are.
    Keep,
    /// What this turn has changed in a file.
    Show(String, usize),
}

/// Asks before undo replaces what somebody else wrote into a file.
fn ask_to_replace(ui: &mut Ui, files: &[String], redo: bool) -> Option<bool> {
    let t = t();
    let mut answer = None;
    ui.add_space(6.0);
    panel(t.raised, t.accent, Margin::symmetric(14, 10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 6.0;
        text(ui, format!("changed since then, by you or a program: {}", files.join(", ")), t.text, t.ink);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if button(if redo { "redo anyway" } else { "undo anyway" }).kind(Kind::Small).show(ui).clicked() {
                answer = Some(true);
            }
            if button("keep them").kind(Kind::Small).show(ui).clicked() {
                answer = Some(false);
            }
        });
    });
    answer
}

/// Draws a reply. Returns what was clicked.
fn reply(
    ui: &mut Ui,
    m: &Message,
    blocks: &[Block],
    (open, tools_open, notes): (&mut bool, &mut HashSet<String>, &mut Notes),
    mut trail: Option<&mut Trail>,
    style: Style<'_>,
) -> Option<Asked> {
    let t = t();
    let Style { folder, shape, last, live, since, retry: can_retry, answers, branch, undo, redo } = style;
    let mut asked = None;
    let frame = match shape {
        Messages::Boxes => panel(t.raised, t.line, Margin::symmetric(14, 9)),
        Messages::Bubbles => panel(t.raised, t.raised, Margin::symmetric(14, 9)),
        Messages::Plain => Frame::new().inner_margin(Margin::symmetric(15, 0)),
        Messages::Compact => Frame::new().inner_margin(Margin { left: 15, ..Margin::ZERO }),
    };
    // Actions and numbers show on the last reply, and on others under the pointer.
    let hot = last || undo || redo || ui.rect_contains_pointer(ui.available_rect_before_wrap());
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 8.0;
        if let Some(t) = &mut trail {
            t.x = ui.max_rect().left() - 9.0;
        }
        if !m.thinking.is_empty() {
            thinking(ui, m, open, live && m.text.is_empty() && m.tools.is_empty() && m.think_ms == 0, trail.as_deref_mut());
        }
        if !blocks.is_empty() {
            if let Some(trail) = &mut trail {
                let y = ui.cursor().top() + (t.text * t.line_height / 2.0).round();
                trail.dot(ui, y, t.muted, true);
            }
            ui.scope(|ui| markdown::show(ui, blocks));
        }
        if !m.tools.is_empty() {
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for tool in &m.tools {
                    ui.push_id(&tool.id, |ui| tool_card(ui, tool, folder, since, tools_open, notes, trail.as_deref_mut()));
                }
            });
        }
        if let Some(e) = &m.error {
            panel(t.error.gamma_multiply(0.08), t.error, Margin::symmetric(10, 8)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                text(ui, e, t.text, t.error);
            });
        }
        if let Some(c) = &m.changed {
            asked = changed_files(ui, c, tools_open).map(|path| Asked::Show(path, c.turn));
        }
        // Dense lines leave no room for actions on older replies.
        let dense = shape == Messages::Compact && !last && !undo && !redo;
        let between = !m.tools.is_empty() && !last;
        if live || dense || between || (m.text.is_empty() && m.tokens == 0 && !m.stopped && !can_retry && answers.1 == 1 && m.changed.is_none()) {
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
                asked = Some(Asked::Retry);
            }
            let about = "go on from here in a new chat. this one stays as it is";
            if branch && button("branch").icon(Icon::Branch).kind(Kind::Quiet).show(ui).on_hover_text(about).clicked() {
                asked = Some(Asked::Branch);
            }
            if let (at, count @ 2..) = answers {
                ui.add_space(4.0);
                if icon_button(Icon::Left, "earlier answer").enabled(at > 0).show(ui).clicked() {
                    asked = Some(Asked::Answer(at - 1));
                }
                text(ui, format!("{}/{count}", at + 1), t.small, t.muted);
                if icon_button(Icon::Right, "later answer").enabled(at + 1 < count).show(ui).clicked() {
                    asked = Some(Asked::Answer(at + 1));
                }
            }
            for (can, name, icon) in [(undo, "undo", Icon::Undo), (redo, "redo", Icon::Redo)] {
                let files = m.changed.as_ref().map_or(String::new(), |c| c.files.join(", "));
                let about = match name {
                    "undo" => format!("puts these files back as they were: {files}. what commands did stays"),
                    _ => format!("brings the changes back: {files}"),
                };
                if can && button(name).icon(icon).kind(Kind::Quiet).show(ui).on_hover_text(about).clicked() {
                    asked = Some(Asked::Undo { redo: name == "redo", force: false });
                }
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
            let all: u64 = m.times.iter().map(|(_, ms)| ms).sum();
            if all >= 1000 {
                facts.push(format!("{} in all", clock(all / 1000)));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let r = ui.add(Label::new(RichText::new(facts.join(" · ")).size(t.small).color(t.muted)).truncate());
                if all > 0 {
                    r.on_hover_text(spent(&m.times));
                }
            });
        });
    });
    asked
}

/// The dots next to the steps of an answer, with a line between them.
#[derive(Default)]
struct Trail {
    x: f32,
    /// The places of the dots in the message that is drawn now.
    dots: Vec<f32>,
}

impl Trail {
    /// A step that is not done yet is only a ring.
    fn dot(&mut self, ui: &Ui, y: f32, color: Color32, done: bool) {
        let at = pos2(self.x, y);
        match done {
            true => ui.painter().circle_filled(at, 3.0, color),
            false => ui.painter().circle_stroke(at, 3.0, Stroke::new(1.5, color)),
        };
        self.dots.push(y);
    }

    /// The same for a line that opens: under the pointer, the dot says which way.
    fn handle(&mut self, ui: &Ui, row: &egui::Response, open: bool, color: Color32, done: bool) {
        let y = row.rect.center().y;
        if row.hovered() {
            let icon = if open { Icon::Down } else { Icon::Right };
            icon.paint(ui.painter(), Rect::from_center_size(pos2(self.x, y), vec2(11.0, 11.0)), t().ink);
            self.dots.push(y);
        } else {
            self.dot(ui, y, color, done);
        }
    }

    fn line(&self, ui: &Ui, from: Option<f32>, to: f32) {
        if let Some(from) = from.filter(|f| to - f > 14.0) {
            let t = t();
            ui.painter().vline(self.x, from + 7.0..=to - 7.0, Stroke::new(1.0, t.line.lerp_to_gamma(t.muted, 0.4)));
        }
    }
}

/// Whether the answer that a message belongs to has more than its text.
fn with_steps(messages: &[Message]) -> Vec<bool> {
    let mut out = Vec::with_capacity(messages.len());
    for turn in messages.chunk_by(|_, b| b.role != Role::User) {
        let has = turn.iter().any(|m| m.role == Role::Assistant && !(m.tools.is_empty() && m.thinking.is_empty()));
        out.extend(turn.iter().map(|m| has && m.role == Role::Assistant));
    }
    out
}

/// What a tool was asked to do, in a few words, and the language of its output.
fn describe(tool: &Tool, folder: Option<&Path>) -> (String, String) {
    let get = |key: &str| tool.args[key].as_str().unwrap_or_default();
    let path = Path::new(get("path"));
    let path = folder.and_then(|f| path.strip_prefix(f).ok()).unwrap_or(path).display().to_string();
    let path = if path.is_empty() { "." } else { path.as_str() };
    match tool.name.as_str() {
        "read" => {
            let lines = match (tool.args["offset"].as_u64(), tool.args["limit"].as_u64()) {
                (from, Some(n)) => format!(":{}-{}", from.unwrap_or(1), from.unwrap_or(1) + n.max(1) - 1),
                (Some(from), None) => format!(":{from}-"),
                _ => String::new(),
            };
            let language = Path::new(path).extension().map(|e| e.to_string_lossy().into_owned());
            (format!("{path}{lines}"), language.unwrap_or_default())
        }
        "grep" | "find" => {
            let place = if path == "." { String::new() } else { format!(" in {path}") };
            let only = if get("glob").is_empty() { String::new() } else { format!(" ({})", get("glob")) };
            (format!("{}{place}{only}", get("pattern")), String::new())
        }
        "ls" | "edit" => (path.to_owned(), String::new()),
        "write" => {
            let language = Path::new(path).extension().map(|e| e.to_string_lossy().into_owned());
            (path.to_owned(), language.unwrap_or_default())
        }
        "bash" | RUN | CMD => (get("command").to_owned(), String::new()),
        HELPER => (get("task").to_owned(), String::new()),
        ASK => (get("question").to_owned(), String::new()),
        web::SEARCH => (get("query").to_owned(), String::new()),
        web::READ => (get("url").to_owned(), String::new()),
        "" => (tool.args.to_string(), String::new()),
        // One of an extension.
        _ => (agent::input_of(&tool.args).replace('\n', ", "), String::new()),
    }
}

/// A tool and what it is asked to do, in one line.
pub fn summary_of(tool: &Tool, folder: Option<&Path>) -> String {
    let what = describe(tool, folder).0;
    format!("{} {}", name_of(tool), what.lines().next().unwrap_or_default())
}

pub fn name_of(tool: &Tool) -> &str {
    match tool.name.as_str() {
        web::SEARCH => "search",
        web::READ => "open",
        ASK => "asks",
        name => name,
    }
}

/// Lines of a running command that show without opening it.
const LIVE: usize = 8;

/// Marks a tool whose box has another size since the last frame.
const RESIZED: &str = "resized ";

/// One use of a tool: a line that opens to show what came back.
fn tool_card(ui: &mut Ui, tool: &Tool, folder: Option<&Path>, since: Option<Instant>, shown: &mut HashSet<String>, notes: &mut Notes, trail: Option<&mut Trail>) {
    let t = t();
    let (what, language) = describe(tool, folder);
    let name = name_of(tool);
    // What the user ran shows by itself, and closes with a click.
    let open = shown.contains(&tool.id) != (tool.name == RUN);
    // There is nothing to read in a picture, so a click shows it.
    let is_picture = |path: &str| path.rsplit_once('.').is_some_and(|(_, e)| IMAGES.iter().any(|i| e.eq_ignore_ascii_case(i)));
    let picture = tool.args["path"].as_str().map(|p| p.trim_start_matches('@')).filter(|p| tool.name == "read" && tool.done && !tool.failed && is_picture(p));
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, open, format!("{name} {what}{}", if tool.given { ", in context" } else { "" })));
    let p = ui.painter();
    let start = if let Some(trail) = trail {
        let color = match () {
            _ if tool.failed && !tool.output.ends_with("stopped") || tool.denied => t.error,
            _ if tool.errors > 0 => t.warning,
            _ => t.lit(),
        };
        trail.handle(ui, &response, open, color, tool.done);
        0.0
    } else {
        if response.hovered() || open {
            p.rect_filled(r, t.radius * 0.6, t.surface);
        }
        let icon = Rect::from_center_size(pos2(r.left() + 12.0, r.center().y), vec2(11.0, 11.0));
        (if open { Icon::Down } else { Icon::Right }).paint(p, icon, t.muted);
        26.0
    };
    let ran = since.filter(|_| !tool.done && matches!(tool.name.as_str(), "bash" | RUN | HELPER | CMD)).map_or(0, |s| s.elapsed().as_secs());
    if ran > 0 {
        ui.ctx().request_repaint_after(Duration::from_secs(1));
    }
    let changes = if tool.name == "edit" && tool.done && !tool.failed { diff::read(&tool.output) } else { Vec::new() };
    let changed = |sign| changes.iter().filter(|l| l.0 == sign).count();
    let written = tool.args["content"].as_str().filter(|_| tool.name == "write" && tool.done && !tool.failed);
    let (note, color) = match () {
        _ if ran > 0 => (duration(ran * 1000), t.muted),
        _ if !tool.done => ("…".to_owned(), t.muted),
        _ if tool.denied => ("denied".into(), t.error),
        _ if tool.failed && tool.output.ends_with("stopped") => ("stopped".into(), t.muted),
        _ if !changes.is_empty() => (format!("+{} -{}", changed('+'), changed('-')), t.muted),
        _ if tool.name == ASK && !tool.failed => (String::new(), t.muted),
        _ if tool.failed => ("failed".into(), t.error),
        _ if picture.is_some() => ("picture".into(), t.muted),
        _ => match written.map_or(tool.lines, |w| w.lines().count()) {
            1 => ("1 line".into(), t.muted),
            n => (format!("{n} lines"), t.muted),
        },
    };
    let note = if tool.given { format!("in context · {note}") } else { note };
    let (note, color) = match tool.errors {
        0 if tool.check.is_empty() => (note, color),
        0 => (format!("errors repaired · {note}"), t.added),
        1 => (format!("1 new error · {note}"), t.warning),
        n => (format!("{n} new errors · {note}"), t.warning),
    };
    let put = |text: &str, font, color, x: f32, room: f32| {
        let galley = elided(ui, text, font, color, room);
        let width = galley.size().x;
        p.galley(pos2(x, r.center().y - galley.size().y / 2.0).round(), galley, color);
        width
    };
    let end = note.chars().count() as f32 * t.small * 0.62;
    put(&note, regular(t.small), color, r.right() - end - 10.0, end + 4.0);
    let x = r.left() + start;
    let x = x + put(name, regular(t.small), t.accent, x, 260.0) + 9.0;
    let room = r.right() - end - 24.0 - x;
    // A command that does not fit here has a box of its own.
    let command = what.trim();
    let long = matches!(tool.name.as_str(), "bash" | CMD) && (command.contains('\n') || elided(ui, command, regular(t.small), t.ink, room).elided);
    let answered = tool.name == ASK && tool.done && !tool.failed;
    if !long && !answered {
        put(what.lines().next().unwrap_or_default(), regular(t.small), t.ink, x, room);
    }
    let mut clicked = response.on_hover_cursor(CursorIcon::PointingHand).clicked();
    if let Some(path) = picture {
        if clicked {
            notes.picture = Some(folder.and_then(|f| Path::new(path).strip_prefix(f).ok()).map_or_else(|| path.to_owned(), |p| p.display().to_string()));
        }
        return;
    }
    if answered {
        clicked |= answer_box(ui, tool, &what, open).clicked();
    }
    if long && !open {
        clicked |= markdown::first_lines(ui, "bash", command, "show the whole command").clicked();
        ui.add_space(4.0);
    }
    if clicked {
        if !shown.remove(&tool.id) {
            shown.insert(tool.id.clone());
        }
        ui.memory_mut(|m| m.request_focus(Id::unique("message")));
    }
    if answered {
        return;
    }
    let output = if tool.output.is_empty() { "nothing" } else { tool.output.trim_end() };
    let resized = format!("{RESIZED}{}", tool.id);
    if shown.remove(&resized) {
        ui.scroll_to_rect_animation(r, None, egui::style::ScrollAnimation::none());
    }
    let key = format!("tall {}", tool.id);
    let tall = shown.contains(&key);
    let height = if tall { f32::INFINITY } else { 320.0 };
    if open && !tool.check.is_empty() {
        // The last line of it only tells the model how to go on.
        let found = tool.check.trim_matches(['[', ']']).split("\nIf this change has more parts").next().unwrap_or_default();
        Frame::new().inner_margin(Margin { left: 26, right: 10, top: 2, bottom: 2 }).show(ui, |ui| {
            text(ui, found, t.small, if tool.errors > 0 { t.warning } else { t.muted });
        });
    }
    if open && long {
        ui.push_id("program", |ui| markdown::code_box(ui, "bash", command, height, false));
        ui.add_space(4.0);
    }
    // The box, and what its button copies.
    let ((place, more), copied) = match () {
        _ if open && !changes.is_empty() => (notes.diff(ui, &what, &changes, height), ""),
        _ if open && tool.done && (tool.name == HELPER || web::is_web(&tool.name) || !agent::is_own(&tool.name) && tool.name != RUN && tool.name != CMD) => {
            // Text, not code: its lines are broken.
            let lines: Vec<diff::Line> = output.lines().map(|l| (' ', l.to_owned())).collect();
            (markdown::diff_box(ui, &lines, height), tool.output.as_str())
        }
        _ if open && tool.done => {
            let language = if tool.failed { "" } else { &language };
            (markdown::code_box(ui, language, written.unwrap_or(output), height, false), written.unwrap_or(&tool.output))
        }
        // What a running command says shows by itself: its last lines, or all of it.
        _ if !tool.done && !tool.output.is_empty() => {
            let last = output.rmatch_indices('\n').nth(LIVE - 1).map_or(output, |(i, _)| &output[i + 1..]);
            let text = if open || tall { output } else { last };
            let (place, more) = markdown::code_box(ui, "", text, height, true);
            ((place, more || text.len() < output.len()), "")
        }
        _ => return,
    };
    if markdown::corner(ui, place, copied, (more || tall).then_some(tall)) {
        if !shown.remove(&key) {
            shown.insert(key);
        }
        shown.insert(resized);
        ui.ctx().request_repaint();
    }
}

/// A question of the model with the answer of the user. Opened, it has the other choices too.
fn answer_box(ui: &mut Ui, tool: &Tool, question: &str, open: bool) -> egui::Response {
    let t = t();
    let skipped = tool.output == agent::SKIPPED;
    let answer = if skipped { "skipped, so the model decided" } else { tool.output.trim() };
    let all = tool.args["choices"].as_array().into_iter().flatten().filter_map(|c| c.as_str()).map(str::trim).filter(|c| !c.is_empty());
    let mut lines: Vec<&str> = all.filter(|c| open || *c == answer).collect();
    if !lines.contains(&answer) {
        lines.push(answer);
    }
    let shown = panel(t.surface, t.line, Margin::symmetric(13, 9)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 4.0;
        let words = |ui: &mut Ui, s: &str, color| {
            let format = egui::TextFormat { font_id: regular(t.text), color, line_height: Some((t.text * t.line_height).round()), ..Default::default() };
            ui.add(Label::new(egui::text::LayoutJob::single_section(s.to_owned(), format)).selectable(false).wrap()).rect
        };
        words(ui, question.trim(), t.ink);
        for line in lines {
            let chosen = line == answer;
            ui.horizontal_top(|ui| {
                ui.add_space(22.0);
                let r = words(ui, line, if chosen && !skipped { t.lit() } else { t.muted });
                if chosen {
                    let at = pos2(r.left() - 20.0, r.top() + t.text * t.line_height / 2.0);
                    Icon::Check.paint(ui.painter(), Rect::from_center_size(at, vec2(13.0, 13.0)), if skipped { t.muted } else { t.accent });
                }
            });
        }
    });
    let row = shown.response.interact(Sense::click());
    row.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, open, "show the other choices"));
    row.on_hover_cursor(CursorIcon::PointingHand)
}

/// What happens now, with a bar when its end is known.
fn progress_line(ui: &mut Ui, p: &Progress) {
    let t = t();
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    let tools = match p.used {
        0 => String::new(),
        1 => "1 tool used · ".into(),
        n => format!("{n} tools used · "),
    };
    let time = format!("{tools}{}", clock(p.time.as_secs()));
    let facts = p.facts.iter().map(|f| format!(" · {f}")).collect::<String>();
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, format!("{}{facts}", p.what)));
    response.on_hover_text(spent(&p.times));
    let y = r.top() + 9.0;
    let put = |x: f32, g: std::sync::Arc<egui::Galley>| {
        let width = g.size().x;
        ui.painter().galley(pos2(x, y - g.size().y / 2.0).round(), g, t.muted);
        width
    };
    let time = elided(ui, &time, regular(t.small), t.muted, r.width() * 0.5);
    let room = r.width() - time.size().x - 44.0;
    put(r.right() - 14.0 - time.size().x, time);
    let what = put(r.left() + 14.0, elided(ui, &p.what, regular(t.small), t.ink, room));
    put(r.left() + 14.0 + what, elided(ui, &facts, regular(t.small), t.muted, room - what));
    if let Some(part) = p.part {
        let bar = Rect::from_min_max(pos2(r.left(), r.bottom() - 2.0), r.max);
        ui.painter().rect_filled(bar, 0.0, t.line);
        ui.painter().rect_filled(bar.with_max_x(bar.left() + bar.width() * part), 0.0, t.accent);
    }
    // The clock goes on also when nothing else changes.
    ui.ctx().request_repaint_after(Duration::from_secs(1));
}

/// Always there, and wide enough to drag.
pub fn show_scroll_bars(ui: &mut Ui) {
    let t = t();
    let scroll = &mut ui.spacing_mut().scroll;
    *scroll = egui::style::ScrollStyle { bar_width: 10.0, bar_inner_margin: 0.0, handle_min_length: 28.0, ..egui::style::ScrollStyle::solid() };
    scroll.fade.strength = 0.0;
    let v = ui.visuals_mut();
    v.extreme_bg_color = t.raised;
    v.widgets.inactive.bg_fill = t.muted.gamma_multiply(0.45);
    v.widgets.hovered.bg_fill = t.muted;
    v.widgets.active.bg_fill = t.accent;
}

/// A line of a file in its colors. The words that were found have another background.
fn line_job(p: &tree::Page, line: usize, found: &[(std::ops::Range<usize>, bool)]) -> egui::text::LayoutJob {
    let t = t();
    let mut job = egui::text::LayoutJob::default();
    let mut add = |range: std::ops::Range<usize>, color, background| {
        if !range.is_empty() {
            let look = egui::TextFormat { background, ..egui::TextFormat::simple(regular(t.text), color) };
            job.append(&p.text[range], 0.0, look);
        }
    };
    for (range, token) in &p.lines[line] {
        let (mut from, color) = (range.start, markdown::color(*token));
        for (f, marked) in found.iter().filter(|(f, _)| f.start < range.end && f.end > range.start) {
            let (start, end) = (f.start.max(range.start), f.end.min(range.end));
            add(from..start, color, Color32::TRANSPARENT);
            match marked {
                true => add(start..end, t.accent_ink, t.accent),
                false => add(start..end, color, t.accent.gamma_multiply(0.35)),
            }
            from = end;
        }
        add(from..range.end, color, Color32::TRANSPARENT);
    }
    job
}

/// The box to find words in a file, drawn from the right. Returns something when the mark has moved.
fn find_box(ui: &mut Ui, f: &mut Find, text: &str, top: usize) -> Option<()> {
    let t = t();
    let next = icon_button(Icon::Down, "next").show(ui).clicked();
    let count = f.found.as_ref().map_or(0, Vec::len);
    let label = match count {
        _ if f.words.is_empty() => String::new(),
        0 => "not found".into(),
        n => format!("{} of {n}", f.at + 1),
    };
    ui.add(Label::new(RichText::new(label).size(t.small).color(t.muted)).selectable(false));
    let r = input(ui, &mut f.words, "find in this file", 200.0);
    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    let back = enter && ui.input(|i| i.modifiers.shift);
    if std::mem::take(&mut f.begin) || enter || next {
        r.request_focus();
    }
    if r.changed() || f.found.is_none() {
        let found = tree::find(text, &f.words);
        // The first one from here on, or the same one when only the file has changed.
        f.at = match r.changed() {
            true => found.iter().position(|(line, _)| *line >= top).unwrap_or(0),
            false => f.at.min(found.len().saturating_sub(1)),
        };
        f.found = Some(found);
        return r.changed().then_some(());
    }
    if count == 0 || !(enter || next) {
        return None;
    }
    f.at = (f.at + if back { count - 1 } else { 1 }) % count;
    Some(())
}

fn weight(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} bytes"),
        1024..1_048_576 => format!("{} KB", bytes.div_ceil(1024)),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

/// A picture that fits into the window. A click on a larger one shows it in its real size, or not any more.
fn picture(ui: &mut Ui, path: &str, texture: &egui::TextureHandle, (w, h): (u32, u32), clear: bool, full: &mut bool) {
    let t = t();
    panel(t.surface, t.line, Margin::same(1)).show(ui, |ui| {
        let room = ui.available_size();
        ui.set_min_size(room);
        // One pixel of it on one pixel of the screen.
        let real = vec2(w as f32, h as f32) / ui.ctx().pixels_per_point();
        let share = ((room.x - 24.0) / real.x).min((room.y - 24.0) / real.y);
        let larger = share < 1.0;
        show_scroll_bars(ui);
        let size = if larger && !*full { real * share.max(0.01) } else { real };
        ScrollArea::both().id_salt(("picture", path)).auto_shrink(false).show(ui, |ui| {
            let (place, _) = ui.allocate_exact_size(size.max(room - vec2(1.0, 1.0)), Sense::hover());
            let r = Rect::from_center_size(place.center(), size);
            let response = ui.interact(r, ui.scope_id().with("picture"), Sense::click());
            response.widget_info(|| WidgetInfo::labeled(egui::Role::Image, true, path));
            let seen = r.intersect(ui.clip_rect());
            if clear && seen.is_positive() {
                checks(ui, r, seen);
            }
            ui.painter().image(texture.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            if larger {
                let (cursor, about) = match *full {
                    true => (CursorIcon::ZoomOut, "click to see all of it"),
                    false => (CursorIcon::ZoomIn, "click for its real size"),
                };
                if response.on_hover_cursor(cursor).on_hover_text(about).clicked() {
                    *full = !*full;
                }
            }
        });
    });
}

/// Gray squares behind a picture, so that dark and light parts of it both show.
fn checks(ui: &Ui, all: Rect, seen: Rect) {
    const SIDE: f32 = 10.0;
    ui.painter().rect_filled(seen, 0.0, Color32::from_gray(150));
    let mut mesh = egui::Mesh::default();
    let count = |from: f32, to: f32| (((from) / SIDE).floor() as i32, (to / SIDE).ceil() as i32);
    let (top, bottom) = count(seen.top() - all.top(), seen.bottom() - all.top());
    let (left, right) = count(seen.left() - all.left(), seen.right() - all.left());
    for y in top..bottom {
        for x in (left..right).filter(|x| (x + y) % 2 == 0) {
            let at = all.min + vec2(x as f32, y as f32) * SIDE;
            mesh.add_colored_rect(Rect::from_min_size(at, vec2(SIDE, SIDE)).intersect(seen), Color32::from_gray(110));
        }
    }
    ui.painter().add(mesh);
}

/// Whether the model gets the result of the user's own command.
fn share_switch(ui: &mut Ui, on: bool) -> egui::Response {
    let (label, kind, about) = match on {
        true => ("context on", Kind::On, "The model gets this result with your next message."),
        false => ("context off", Kind::Quiet, "The model does not get this result. Click to add it to your next message."),
    };
    button(label).kind(kind).show(ui).on_hover_text(about)
}

/// The line between the messages that are summarized and those that are still sent.
fn summary(ui: &mut Ui, s: &str, open: &mut bool) {
    let t = t();
    ui.horizontal(|ui| {
        let icon = if *open { Icon::Down } else { Icon::Right };
        if button("the messages above are summarized").icon(icon).kind(Kind::Quiet).show(ui).clicked() {
            *open = !*open;
        }
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 12.0), Sense::hover());
        ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0, t.line));
    });
    if *open {
        Frame::new().inner_margin(Margin { left: 16, right: 12, top: 0, bottom: 0 }).show(ui, |ui| {
            text(ui, s, t.small, t.muted);
        });
    }
}

fn thinking(ui: &mut Ui, m: &Message, open: &mut bool, live: bool, trail: Option<&mut Trail>) {
    let t = t();
    let label = match (live, m.think_ms) {
        (true, _) => "thinking…".to_owned(),
        (_, 0) => "thinking".to_owned(),
        (_, ms) => format!("thought for {}", duration(ms)),
    };
    let (r, row) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
    row.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, *open, label.as_str()));
    let color = if row.hovered() { t.ink } else { t.muted };
    ui.painter().text(r.left_center(), egui::Align2::LEFT_CENTER, &label, regular(t.small), color);
    if let Some(trail) = trail {
        trail.handle(ui, &row, *open, t.muted, !live);
    }
    if row.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        *open = !*open;
    }
    if *open {
        ScrollArea::vertical().id_salt("thinking").max_height(320.0).min_scrolled_height(320.0).stick_to_bottom(live).show(ui, |ui| {
            Frame::new().inner_margin(Margin { left: 0, right: 12, top: 0, bottom: 0 }).show(ui, |ui| {
                ui.set_width(ui.available_width());
                text(ui, m.thinking.trim(), t.small, t.muted);
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_between_two_marks_is_shown_between_them() {
        for (value, at) in [(0, 0.0), (256, 0.5), (512, 1.0), (3072, 3.5), (65_536, 8.0), (1_000_000, 8.0)] {
            assert_eq!(between(value, &BUDGETS), at, "{value}");
        }
    }
}
