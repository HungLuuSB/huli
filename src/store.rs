//! Saved chats and settings. One thread does all disk work.

use crate::edit::Unsaved;
use crate::app::{Event, Events};
use crate::extensions;
use crate::files::File;
use crate::notes::Note;
use crate::plan::Plan;
use crate::presets;
use crate::skills;
use crate::tasks::{Errand, Queue};
use crate::theme::{self, Changes};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Message {
    pub role: Role,
    pub text: String,
    /// What was sent instead of the text, when a skill was used.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub prompt: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<File>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub thinking: String,
    pub think_ms: u64,
    /// What the model did after writing this, in a session.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<Tool>,
    /// Unix time in seconds.
    pub at: i64,
    pub tokens: u64,
    pub per_second: f32,
    /// Time from sending to the first token.
    pub ttft_ms: u64,
    /// What the whole answer took, by what happened, in milliseconds. Only its last message has it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub times: Vec<(String, u64)>,
    /// Context taken by the conversation up to and including this reply.
    pub context: u64,
    pub stopped: bool,
    pub cut: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The files that the agent changed up to here since the question.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed: Option<Changed>,
    /// Earlier or later answers to this question, which "retry" has made. The one that is shown is not here.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub answers: Vec<Vec<Message>>,
    /// The place of the shown one among them.
    #[serde(skip_serializing_if = "is_first")]
    pub answer: usize,
}

fn is_first(at: &usize) -> bool {
    *at == 0
}

/// What the agent changed in one turn, which the user can take back.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Changed {
    /// The place of the question in the session. It names the folder with the copies.
    pub turn: usize,
    pub files: Vec<String>,
    /// How many lines came and went in each of them, once they were counted.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<Option<(usize, usize)>>,
    pub undone: bool,
    /// The model does not know yet that this was undone, or done again.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub news: bool,
}

impl Changed {
    /// Itself, if the model does not know its state yet. From now on it does.
    fn told(&mut self) -> Option<&Self> {
        std::mem::take(&mut self.news).then_some(self)
    }
}

impl Default for Message {
    fn default() -> Self {
        Self::new(Role::User, String::new())
    }
}

impl Message {
    /// Whether it is a command that the user ran.
    pub fn is_command(&self) -> bool {
        self.role == Role::User && !self.tools.is_empty()
    }

    /// About how much context it takes.
    pub fn estimate(&self) -> u64 {
        let tools: usize = self.tools.iter().map(|t| t.output.chars().count() + 60).sum();
        let text = if self.prompt.is_empty() { &self.text } else { &self.prompt };
        let files: u64 = self.files.iter().map(|f| if f.tokens > 0 { f.tokens } else { 1000 }).sum();
        (text.chars().count() + self.thinking.chars().count() + tools) as u64 / 4 + files
    }

    pub fn new(role: Role, text: String) -> Self {
        Self {
            role,
            text,
            prompt: String::new(),
            files: Vec::new(),
            thinking: String::new(),
            think_ms: 0,
            tools: Vec::new(),
            at: chrono::Local::now().timestamp(),
            tokens: 0,
            per_second: 0.0,
            ttft_ms: 0,
            times: Vec::new(),
            context: 0,
            stopped: false,
            cut: false,
            error: None,
            changed: None,
            answers: Vec::new(),
            answer: 0,
        }
    }
}

/// One use of a tool, such as reading a file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tool {
    pub id: String,
    pub name: String,
    pub args: serde_json::Value,
    pub output: String,
    /// Lines of the whole output, which is kept only up to a limit.
    pub lines: usize,
    pub failed: bool,
    /// The user did not allow it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub denied: bool,
    pub done: bool,
    /// For a command of the user: the model gets the result with the next message.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub share: bool,
    /// The model has got it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub given: bool,
    /// What the check after a change has found, as the model got it, and how many new errors that are.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub check: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub errors: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// A conversation: a chat, or a session of the agent when it has a folder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Chat {
    pub id: String,
    pub title: String,
    pub updated: i64,
    pub messages: Vec<Message>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compact: Option<Compact>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<Plan>,
    /// The name of its preset. Nothing is the settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    /// Its last reply was complete while something else was open.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unread: bool,
    /// It stays at the top of the list.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    /// It works on a task from the queue, in a copy of the project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub errand: Option<Errand>,
}

/// What is written in a message box and not sent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Unsent {
    /// Its chat. Nothing for a new chat, and an empty id for a new session.
    #[serde(default)]
    pub chat: Option<String>,
    pub text: String,
    #[serde(default)]
    pub files: Vec<File>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<Note>,
}

/// A summary that is sent instead of the first messages.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Compact {
    pub summary: String,
    /// The first message that is still sent as it is.
    pub from: usize,
    /// How many messages there were when it was made.
    pub seen: usize,
    /// About how much context the chat took afterwards.
    pub context: u64,
}

impl Chat {
    pub fn new(first: &str) -> Self {
        let now = chrono::Local::now();
        Self {
            id: format!("{}-{:09}", now.format("%Y%m%d-%H%M%S"), now.timestamp_subsec_nanos()),
            title: title(first),
            updated: now.timestamp(),
            messages: Vec::new(),
            folder: None,
            compact: None,
            plan: None,
            preset: None,
            unread: false,
            pinned: false,
            errand: None,
        }
    }

    /// The project of a session, also when it works in a copy of it.
    pub fn project(&self) -> Option<&PathBuf> {
        self.errand.as_ref().map(|e| &e.project).or(self.folder.as_ref())
    }

    /// A new chat with this many of the messages. Both have the same copies of the files.
    pub fn branch(&self, count: usize) -> Self {
        let mut new = Self::new("");
        new.title = self.title.clone();
        new.messages = self.messages.iter().take(count).cloned().collect();
        // A summary that was made later would tell of what is not there.
        new.compact = self.compact.clone().filter(|c| c.seen <= new.messages.len());
        new.preset = self.preset.clone();
        new
    }

    /// Names a session that began with a command of the user after its first question. A name that
    /// the user gave stays.
    pub fn name_after_question(&mut self) {
        let of_command = self.messages.first().is_some_and(|m| m.is_command() && title(&m.text) == self.title);
        let question = self.messages.iter().find(|m| m.role == Role::User && !m.is_command() && !m.text.trim().is_empty());
        if let Some(m) = question.filter(|_| of_command) {
            self.title = title(m.text.strip_prefix("/plan ").unwrap_or(&m.text));
        }
    }

    /// The messages that are sent as they are.
    pub fn sent(&self) -> &[Message] {
        &self.messages[self.compact.as_ref().map_or(0, |c| c.from).min(self.messages.len())..]
    }

    fn last_question(&self) -> Option<usize> {
        self.messages.iter().rposition(|m| m.role == Role::User)
    }

    /// Takes the answer to the last question away, so that the next one can take its place.
    pub fn put_away(&mut self) {
        let Some(at) = self.last_question() else { return };
        let old = self.messages.split_off(at + 1);
        let q = &mut self.messages[at];
        if has_text(&old) {
            q.answers.insert(q.answer.min(q.answers.len()), old);
        }
        q.answer = q.answers.len();
        self.changed(at);
    }

    /// Which answer to the last question is shown, and how many there are.
    pub fn answers(&self) -> (usize, usize) {
        self.last_question().map_or((0, 1), |at| (self.messages[at].answer, self.messages[at].answers.len() + 1))
    }

    /// Shows another answer to the last question. One without text, such as a failed one, is not kept.
    pub fn show_answer(&mut self, mut to: usize) {
        let Some(at) = self.last_question() else { return };
        let now = self.messages[at].answer;
        if to == now || to > self.messages[at].answers.len() {
            return;
        }
        let old = self.messages.split_off(at + 1);
        let q = &mut self.messages[at];
        if has_text(&old) {
            q.answers.insert(now.min(q.answers.len()), old);
        } else if to > now {
            to -= 1;
        }
        q.answer = to;
        let shown = q.answers.remove(to);
        self.messages.extend(shown);
        self.changed(at);
    }

    /// The newest turn that can be undone, or with `redo` the one that was undone last. Turns are
    /// taken back one after the other, so that their files fit together.
    pub fn changed_last(&self, redo: bool) -> Option<usize> {
        let changed = |i: &usize| self.messages[*i].changed.is_some();
        let undone = |i: &usize| self.messages[*i].changed.as_ref().is_some_and(|c| c.undone);
        let newest = (0..self.messages.len()).rev().filter(changed).find(|i| !undone(i));
        match redo {
            false => newest,
            true => (newest.map_or(0, |i| i + 1)..self.messages.len()).find(undone),
        }
    }

    /// What the model has to know about changes that were undone or done again since it wrote.
    pub fn news(&mut self) -> String {
        let news = self.messages.iter_mut().filter_map(|m| m.changed.as_mut()?.told());
        news.map(|c| {
            let what = if c.undone { "undid your changes to these files. They are as before" } else { "brought back your changes to these files" };
            format!("\n\n[The user {what}: {}]", c.files.join(", "))
        })
        .collect()
    }

    /// The context the chat takes, and whether that is only an estimate.
    pub fn context(&self) -> (u64, bool) {
        let seen = self.compact.as_ref().map_or(0, |c| c.seen).min(self.messages.len());
        match (self.messages[seen..].iter().rev().find(|m| m.context > 0), &self.compact) {
            (Some(m), _) => (m.context, m.stopped || m.error.is_some()),
            (None, Some(c)) => (c.context, true),
            _ => (0, false),
        }
    }

    /// Messages from this one on change or go away. A summary that covers them goes too.
    pub fn changed(&mut self, from: usize) {
        match &mut self.compact {
            Some(c) if from < c.from => self.compact = None,
            Some(c) => c.seen = c.seen.min(from),
            None => {}
        }
    }
}

fn has_text(answer: &[Message]) -> bool {
    answer.iter().any(|m| !m.text.is_empty())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Chat,
    Code,
}

/// The mode that was open last.
pub fn last_mode(paths: &Paths) -> Mode {
    match fs::read_to_string(paths.mode()) {
        Ok(s) if s.trim() == "code" => Mode::Code,
        _ => Mode::Chat,
    }
}

/// A chat's first title: the start of its first message.
pub fn title(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("new chat");
    let mut t: String = line.chars().take(60).collect();
    if line.chars().count() > 60 {
        t.push('…');
    }
    t
}

impl Config {
    /// This one with what was changed from `base` to `draft`, and nothing else of them.
    pub fn with_changes(&self, base: &Self, draft: &Self) -> Self {
        let table = |c: &Self| toml::Table::try_from(c).unwrap_or_default();
        let (base, draft, mut all) = (table(base), table(draft), table(self));
        for key in base.keys().chain(draft.keys()).filter(|k| base.get(*k) != draft.get(*k)) {
            match draft.get(key) {
                Some(v) => drop(all.insert(key.clone(), v.clone())),
                None => drop(all.remove(key)),
            }
        }
        all.try_into().unwrap_or_else(|_| self.clone())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Port of the model server on this computer.
    pub port: u16,
    /// Program that starts the model server: RustingStrata, or a script.
    pub server_command: String,
    /// More of them to change to, one in each line.
    pub other_servers: String,
    /// The model and the context RustingStrata starts with. A script has its own.
    pub model_file: String,
    pub model_ctx: u32,
    /// The agent for Code mode.
    pub agent_command: String,
    /// Opens files. Empty is the one of the environment.
    pub editor: String,
    pub access: Access,
    /// Commands that ask also in auto mode, separated by commas.
    pub ask_first: String,
    /// Commands that auto mode runs without the sandbox, separated by commas.
    pub run_freely: String,
    /// Look for new errors after each change of a file.
    pub check_changes: bool,
    /// Whether the model may search the web and read pages.
    pub web: bool,
    /// Whether the model of a chat may run commands in a sandbox of their own.
    pub cmd: bool,
    /// The user's own SearXNG server to search with, instead of exa.ai.
    pub search_address: String,
    pub system_prompt: String,
    /// Whether the model gets `memories`, the notes of the user for every chat and session.
    pub memory: bool,
    pub memories: String,
    pub temperature: f32,
    pub thinking: Thinking,
    /// Thinking tokens at most. 0 leaves the server's own limit.
    pub thinking_budget: u32,
    /// How full the context gets, in percent, before older messages are summarized. 0 is never.
    pub auto_compact: u32,
    /// Tell the desktop when a long reply is ready and the window is not in use.
    pub notify: bool,
    /// What the greeting calls the user. Only the window shows it.
    pub user_name: String,
    /// The name of the color theme.
    pub theme: String,
    /// More folders with skills, one in each line.
    pub skill_folders: String,
    /// Where the presets are. Empty is the folder in the settings of Huli.
    pub presets_folder: String,
    /// The extensions that are turned on, by their folders.
    pub extensions: Vec<String>,
    /// Their tools that the model may use, each as its folder, a slash and its name.
    pub extension_tools: Vec<String>,
    pub letters: Letters,
    pub sampling: Sampling,
    pub layout: Layout,
    /// Only the icons of the sidebar are shown.
    pub side_closed: bool,
    /// The presets of new chats and sessions. Empty is the one for the model, or none.
    pub chat_preset: String,
    pub code_preset: String,
    /// What the user chose instead of the thinking that a preset asks for.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub preset_thinking: BTreeMap<String, Thinking>,
    /// Changed colors, by theme.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub colors: BTreeMap<String, Changes>,
}

/// More parameters for the model. 0 or an empty text leaves the server's own value.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sampling {
    pub top_p: f32,
    pub top_k: u32,
    pub min_p: f32,
    pub repeat_penalty: f32,
    pub presence_penalty: f32,
    pub frequency_penalty: f32,
    pub dry_multiplier: f32,
    pub max_tokens: u32,
    pub stop: String,
}

/// The text of the window. 0 and an empty name leave it to the theme.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Letters {
    pub font: String,
    pub size: f32,
    pub line_height: f32,
}

/// How the window is arranged.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    /// Where the chats are.
    #[serde(alias = "sidebar")]
    pub chats: Chats,
    /// Where the files of the project are, in Code mode.
    pub files: Files,
    /// A panel at the bottom with numbers about the chat and the model.
    #[serde(rename = "info_panel")]
    pub info: bool,
    /// Where the message box is.
    pub input: Input,
    pub messages: Messages,
    pub panels: Panels,
    pub corners: Corners,
    pub width: Width,
    pub status: Status,
    /// Size of everything, in percent.
    pub size: u32,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            chats: Chats::Left,
            files: Files::Right,
            info: false,
            input: Input::Bottom,
            messages: Messages::Plain,
            panels: Panels::Lines,
            corners: Corners::Square,
            width: Width::Normal,
            status: Status::Short,
            size: 100,
        }
    }
}

impl Layout {
    /// This layout in the style of a preset. The size stays, and which panels are shown and where.
    pub fn with(&self, preset: Preset) -> Self {
        let chats = if self.chats == Chats::Top { Chats::Left } else { self.chats };
        let normal = Self { size: self.size, chats, files: self.files, info: self.info, ..Self::default() };
        match preset {
            Preset::Normal => normal,
            Preset::Full => Self { messages: Messages::Boxes, width: Width::Wide, status: Status::Full, ..normal },
            Preset::Tiles => Self { input: Input::Center, panels: Panels::Tiles, ..normal },
            Preset::Terminal => Self { chats: Chats::Top, messages: Messages::Compact, width: Width::Full, ..normal },
            Preset::Soft => Self {
                input: Input::Center,
                messages: Messages::Bubbles,
                panels: Panels::Tiles,
                corners: Corners::Round,
                status: Status::Hidden,
                ..normal
            },
        }
    }

    /// The preset that looks like this, if any.
    pub fn preset(&self) -> Option<Preset> {
        Preset::ALL.iter().copied().find(|p| self.with(*p) == *self)
    }
}

macro_rules! choice {
    ($name:ident: $($option:ident),+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "lowercase")]
        pub enum $name { $($option),+ }

        impl $name {
            pub const ALL: &[Self] = &[$(Self::$option),+];

            pub fn name(self) -> String {
                format!("{self:?}").to_lowercase()
            }
        }
    };
}

// How long the model reasons before it answers. Every model has only some of these.
choice!(Thinking: Off, Minimal, Low, Medium, High, Xhigh, Max);
// What the agent may do without asking.
choice!(Access: Ask, Auto, Full);
choice!(Preset: Normal, Full, Tiles, Terminal, Soft);
choice!(Chats: Left, Right, Top, Hidden);
choice!(Files: Left, Right, Hidden);
choice!(Input: Bottom, Center, Top);
choice!(Messages: Plain, Boxes, Bubbles, Compact);
choice!(Panels: Lines, Flat, Tiles);
choice!(Corners: Square, Round);
choice!(Width: Narrow, Normal, Wide, Full);
choice!(Status: Short, Full, Hidden);

impl Thinking {
    /// Offered as long as the server does not say what the model has.
    pub const COMMON: &[Self] = &[Self::Off, Self::Low, Self::High, Self::Xhigh];

    /// The level with a name of the server.
    pub fn named(name: &str) -> Option<Self> {
        let name = if name == "none" { "off" } else { name };
        Self::ALL.iter().copied().find(|l| l.name() == name)
    }

    /// The closest level that a model has, the lower one of two. It only becomes "off"
    /// when the model has nothing else.
    pub fn closest(self, levels: &[Self]) -> Self {
        let far = |l: &Self| (self != Self::Off && *l == Self::Off, (*l as i32 - self as i32).abs(), *l as i32);
        levels.iter().copied().min_by_key(far).unwrap_or(self)
    }
}

/// The model server's own program.
pub const SERVER: &str = "rustingstrata";
/// The script that older versions of Huli started when nothing else was set.
const OLD_SERVER: &str = "~/.local/bin/qwenrs";

impl Config {
    /// What the model is told of the user's notes, after its instructions.
    pub fn remembered(&self) -> String {
        match self.memories.trim() {
            notes if self.memory && !notes.is_empty() => format!("\n\nThe user asked you to remember this in every conversation:\n{notes}"),
            _ => String::new(),
        }
    }

    /// Adds a note.
    pub fn remember(&mut self, note: &str) {
        let notes = self.memories.trim_end();
        let gap = if notes.is_empty() { "" } else { "\n" };
        self.memories = format!("{notes}{gap}- {note}");
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            port: 8080,
            server_command: SERVER.into(),
            other_servers: String::new(),
            model_file: String::new(),
            model_ctx: 32768,
            agent_command: "pi".into(),
            editor: String::new(),
            access: Access::Ask,
            ask_first: "rm, rmdir, mv, shred, truncate, sudo, dd".into(),
            run_freely: String::new(),
            check_changes: true,
            web: false,
            cmd: false,
            search_address: String::new(),
            system_prompt: "You are Huli, a helpful assistant. Answer clearly and to the point.".into(),
            memory: true,
            memories: String::new(),
            temperature: 0.7,
            thinking: Thinking::Off,
            thinking_budget: 0,
            auto_compact: 80,
            notify: true,
            user_name: String::new(),
            theme: theme::NAMES[0].into(),
            skill_folders: String::new(),
            presets_folder: String::new(),
            extensions: Vec::new(),
            extension_tools: Vec::new(),
            letters: Letters::default(),
            sampling: Sampling::default(),
            layout: Layout::default(),
            side_closed: false,
            chat_preset: String::new(),
            code_preset: String::new(),
            preset_thinking: BTreeMap::new(),
            colors: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Paths {
    pub config: PathBuf,
    pub data: PathBuf,
}

impl Paths {
    /// `~/.config/huli` and `~/.local/share/huli`, or where the XDG variables point.
    pub fn from_env() -> Self {
        let dir = |var: &str, fallback: &str| {
            std::env::var_os(var)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| expand(fallback))
                .join("huli")
        };
        Self { config: dir("XDG_CONFIG_HOME", "~/.config"), data: dir("XDG_DATA_HOME", "~/.local/share") }
    }

    pub fn theme(&self) -> PathBuf {
        self.config.join("theme.toml")
    }

    fn unsent(&self) -> PathBuf {
        self.data.join("unsent.json")
    }

    fn edits(&self) -> PathBuf {
        self.data.join("edits.json")
    }

    fn queue(&self) -> PathBuf {
        self.data.join("queue.json")
    }

    /// Where the copies for a task are.
    pub fn copy(&self, id: &str) -> PathBuf {
        self.data.join("tasks").join(id)
    }

    fn mode(&self) -> PathBuf {
        self.data.join("mode")
    }

    /// Where the presets and the skills are with these settings.
    pub fn folders(&self, c: &Config) -> Folders {
        let more = c.skill_folders.lines().map(str::trim).filter(|l| !l.is_empty()).map(expand);
        let presets = match c.presets_folder.trim() {
            "" => self.config.join("presets"),
            own => expand(own),
        };
        // An extension can bring skills. They are there while it is turned on.
        let brought = c.extensions.iter().map(|id| self.config.join("extensions").join(id).join("skills")).filter(|f| f.is_dir());
        Folders { skills: std::iter::once(self.config.join("skills")).chain(more).chain(brought).collect(), presets }
    }

    /// Whether Huli was never used here.
    pub fn is_new(&self) -> bool {
        !self.settings().exists() && !self.chats().exists()
    }

    fn settings(&self) -> PathBuf {
        self.config.join("config.toml")
    }

    /// Copies of the files that were added to messages.
    pub fn files(&self) -> PathBuf {
        self.data.join("files")
    }

    fn chats(&self) -> PathBuf {
        self.data.join("chats")
    }

    /// What the agent keeps: its settings, and its own record of every session.
    pub fn agent(&self) -> PathBuf {
        self.data.join("agent")
    }

    /// Copies of the files that the agent changed in a session, for undo.
    pub fn undo(&self, id: &str) -> PathBuf {
        self.data.join("undo").join(id)
    }

    pub fn session(&self, id: &str) -> PathBuf {
        self.agent().join("sessions").join(format!("{id}.jsonl"))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Folders {
    /// The first one belongs to Huli.
    pub skills: Vec<PathBuf>,
    pub presets: PathBuf,
}

/// Replaces a leading `~/` with the home folder.
pub fn expand(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(path),
    }
}

/// Reads the settings. A broken file gives the defaults and a message.
pub fn load_config(paths: &Paths) -> (Config, Option<String>) {
    match fs::read_to_string(paths.settings()) {
        Ok(text) => match toml::from_str::<Config>(&text) {
            Ok(mut c) => {
                if c.server_command == OLD_SERVER && !expand(OLD_SERVER).exists() {
                    c.server_command = SERVER.into();
                }
                (c, None)
            }
            Err(e) => (Config::default(), Some(format!("config.toml: {}", e.message()))),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => (Config::default(), None),
        Err(e) => (Config::default(), Some(format!("config.toml: {e}"))),
    }
}

enum Job {
    Save(Box<Chat>),
    Delete(String),
    /// Copies of files that no message needs any more.
    Remove(Vec<String>),
    Config(Box<Config>),
    Mode(Mode),
    Unsent(Vec<Unsent>),
    Edits(Vec<Unsaved>),
    Queue(Box<Queue>),
    /// Reads the skills and the presets, and tells when something has changed.
    Skills,
    Preset(Box<presets::Preset>),
    RemovePreset(PathBuf),
    /// The files of a project.
    List(PathBuf),
}

pub struct Disk {
    jobs: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
}

impl Disk {
    /// Starts the thread, which first sends all saved chats.
    pub fn start(paths: Paths, mut folders: Folders, events: Events) -> Self {
        let (tx, rx) = channel::<Job>();
        let thread = std::thread::spawn(move || {
            let (chats, problems) = load_chats(&paths.chats());
            events.send(Event::ChatsLoaded(chats));
            events.send(Event::Unsent(load_unsent(&paths)));
            events.send(Event::Edits(fs::read(paths.edits()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()));
            match fs::read(paths.queue()).map(|b| serde_json::from_slice(&b)) {
                Ok(Ok(queue)) => events.send(Event::Queue(queue)),
                Ok(Err(e)) => events.send(Event::Problem(format!("the saved tasks cannot be read: {e}"))),
                Err(_) => {}
            }
            if let Some(p) = problems {
                events.send(Event::Problem(p));
            }
            let (mut known, mut extensions) = (None, None);
            let mut own = |f: &Folders| {
                let (skills, presets) = (skills::load(&f.skills), presets::load(&f.presets));
                if known.as_ref() != Some(&(skills.clone(), presets.clone())) {
                    known = Some((skills.clone(), presets.clone()));
                    events.send(Event::Skills(skills));
                    events.send(Event::Presets(presets));
                }
                let now = extensions::load(&paths.config.join("extensions"));
                if extensions.as_ref() != Some(&now) {
                    extensions = Some(now.clone());
                    events.send(Event::Extensions(now));
                }
            };
            own(&folders);
            for job in rx {
                let result = match &job {
                    Job::Skills => {
                        own(&folders);
                        Ok(())
                    }
                    Job::Preset(p) => p.save(&folders.presets).inspect(|()| own(&folders)),
                    Job::RemovePreset(file) => remove(file).inspect(|()| own(&folders)),
                    Job::Save(c) => serde_json::to_vec_pretty(c)
                        .map_err(io::Error::other)
                        .and_then(|b| write(&paths.chats().join(format!("{}.json", c.id)), &b)),
                    Job::Delete(id) => {
                        let _ = fs::remove_dir_all(paths.undo(id));
                        remove(&paths.chats().join(format!("{id}.json"))).and(remove(&paths.session(id)))
                    }
                    Job::List(folder) => {
                        events.send(Event::Listed(folder.clone(), list(folder)));
                        Ok(())
                    }
                    Job::Remove(copies) => copies.iter().try_for_each(|c| {
                        let _ = fs::remove_dir_all(paths.files().join(crate::files::tables_of(c)));
                        remove(&paths.files().join(c))
                    }),
                    Job::Config(c) => {
                        let now = paths.folders(c);
                        if now != folders {
                            folders = now;
                            own(&folders);
                        }
                        toml::to_string_pretty(c).map_err(io::Error::other).and_then(|s| write(&paths.settings(), s.as_bytes()))
                    }
                    Job::Unsent(all) => {
                        serde_json::to_vec_pretty(all).map_err(io::Error::other).and_then(|b| write(&paths.unsent(), &b))
                    }
                    Job::Edits(all) if all.is_empty() => remove(&paths.edits()),
                    Job::Edits(all) => serde_json::to_vec(all).map_err(io::Error::other).and_then(|b| write(&paths.edits(), &b)),
                    Job::Queue(all) => serde_json::to_vec_pretty(all).map_err(io::Error::other).and_then(|b| write(&paths.queue(), &b)),
                    Job::Mode(m) => write(&paths.mode(), if *m == Mode::Code { b"code\n" } else { b"chat\n" }),
                };
                if let Err(e) = result {
                    let what = match job {
                        Job::Save(_) => "save the chat",
                        Job::Queue(_) => "save the tasks",
                        Job::Edits(_) => "keep the changes that are not saved",
                        Job::Unsent(_) => "save the text that is not sent",
                        Job::Delete(_) => "delete the chat",
                        Job::Remove(_) => "delete the copy of a file",
                        Job::Config(_) | Job::Mode(_) => "save the settings",
                        Job::Preset(_) => "save the preset",
                        Job::RemovePreset(_) => "delete the preset",
                        Job::Skills | Job::List(_) => "read the folder",
                    };
                    events.send(Event::Problem(format!("cannot {what}: {e}")));
                }
            }
        });
        Self { jobs: Some(tx), thread: Some(thread) }
    }

    fn send(&self, job: Job) {
        if let Some(tx) = &self.jobs {
            let _ = tx.send(job);
        }
    }

    pub fn save(&self, chat: &Chat) {
        self.send(Job::Save(Box::new(chat.clone())));
    }

    pub fn delete(&self, id: &str) {
        self.send(Job::Delete(id.to_owned()));
    }

    pub fn remove(&self, files: &[File]) {
        if !files.is_empty() {
            self.send(Job::Remove(files.iter().map(|f| f.copy.clone()).collect()));
        }
    }

    pub fn save_preset(&self, preset: presets::Preset) {
        self.send(Job::Preset(Box::new(preset)));
    }

    pub fn remove_preset(&self, file: PathBuf) {
        self.send(Job::RemovePreset(file));
    }

    /// Reads the skills and presets again, so that edited ones are up to date.
    pub fn load_skills(&self) {
        self.send(Job::Skills);
    }

    pub fn list(&self, folder: PathBuf) {
        self.send(Job::List(folder));
    }

    pub fn save_config(&self, config: &Config) {
        self.send(Job::Config(Box::new(config.clone())));
    }

    pub fn save_unsent(&self, all: Vec<Unsent>) {
        self.send(Job::Unsent(all));
    }

    pub fn save_edits(&self, all: Vec<Unsaved>) {
        self.send(Job::Edits(all));
    }

    pub fn save_queue(&self, queue: &Queue) {
        self.send(Job::Queue(Box::new(queue.clone())));
    }

    pub fn save_mode(&self, mode: Mode) {
        self.send(Job::Mode(mode));
    }
}

impl Drop for Disk {
    /// Waits until everything is written.
    fn drop(&mut self) {
        self.jobs.take();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The files of a project, sorted, without those that git ignores.
pub fn list(folder: &Path) -> Vec<String> {
    let out = Command::new("fd")
        .args(["--type", "f", "--hidden", "--exclude", ".git", "--strip-cwd-prefix", "--max-results", "20000"])
        .current_dir(folder)
        .stderr(Stdio::null())
        .output();
    let mut files: Vec<String> =
        out.map(|o| String::from_utf8_lossy(&o.stdout).lines().map(str::to_owned).collect()).unwrap_or_default();
    files.sort_unstable();
    files
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Writes a private file, replacing the old one only once the new one is complete.
pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().ok_or_else(|| io::Error::other("no folder"))?;
    fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let tmp = path.with_extension("tmp");
    let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    fs::rename(tmp, path)
}

/// What was not sent when Huli closed, with the files that are still there.
fn load_unsent(paths: &Paths) -> Vec<Unsent> {
    let saved = fs::read(paths.unsent()).ok().and_then(|b| serde_json::from_slice::<Vec<Unsent>>(&b).ok());
    let mut all = saved.unwrap_or_default();
    all.iter_mut().for_each(|u| u.files.retain(|f| paths.files().join(&f.copy).is_file()));
    all
}

fn load_chats(dir: &Path) -> (Vec<Chat>, Option<String>) {
    let mut chats: Vec<Chat> = Vec::new();
    let mut broken = Vec::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let chat = fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Chat>(&b).ok());
        match chat {
            // The id names the file, so it has to match it.
            Some(c) if path.file_stem().is_some_and(|s| s == c.id.as_str()) => chats.push(c),
            _ => broken.push(entry.file_name().to_string_lossy().into_owned()),
        }
    }
    chats.iter_mut().for_each(Chat::name_after_question);
    chats.sort_by_key(|c| std::cmp::Reverse(c.updated));
    let problem = (!broken.is_empty())
        .then(|| format!("{} saved chat(s) cannot be read and were left alone: {}", broken.len(), broken.join(", ")));
    (chats, problem)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thinking_fits_the_model() {
        use Thinking::*;
        let some = [Off, Low, Medium, Max];
        assert_eq!([Off, Minimal, Low, High, Xhigh, Max].map(|l| l.closest(&some)), [Off, Low, Low, Medium, Max, Max]);
        assert_eq!(Off.closest(&[Low, High]), Low, "a model that always thinks");
        assert_eq!(High.closest(&[Off]), Off, "a model that never thinks");
        assert_eq!(Medium.closest(&[]), Medium, "nothing known about the model");
        assert_eq!((Thinking::named("none"), Thinking::named("xhigh"), Thinking::named("0.5")), (Some(Off), Some(Xhigh), None));
    }

    #[test]
    fn settings_survive_a_round_trip_and_missing_keys() {
        let mut c = Config::default();
        c.layout.chats = Chats::Right;
        c.colors.entry("nord".into()).or_default().insert("accent".into(), "#ffffff".into());
        assert_eq!(toml::from_str::<Config>(&toml::to_string_pretty(&c).unwrap()).unwrap(), c);
        let c: Config = toml::from_str("port = 9\n[layout]\nsidebar = \"right\"\nwidth = \"wide\"").unwrap();
        assert_eq!((c.port, c.layout.width, c.layout.status), (9, Width::Wide, Status::Short));
        assert_eq!(c.layout.chats, Chats::Right, "its name in older files");
    }

    #[test]
    fn presets_differ_and_keep_the_size() {
        let own = Layout { size: 125, messages: Messages::Compact, ..Default::default() };
        assert_eq!(own.preset(), None);
        for p in Preset::ALL {
            let l = own.with(*p);
            assert_eq!((l.preset(), l.size), (Some(*p), 125), "two presets may not be the same");
            // Hiding or moving a panel is no other style.
            let moved = Layout { files: Files::Hidden, info: true, ..l.clone() };
            assert_eq!((moved.preset(), moved.with(Preset::Full).files), (Some(*p), Files::Hidden));
        }
        assert_eq!(Layout { chats: Chats::Right, ..Default::default() }.preset(), Some(Preset::Normal));
    }

    #[test]
    fn a_summary_replaces_messages_until_they_change() {
        let mut c = Chat::new("a");
        for i in 0..6 {
            let mut m = Message::new(if i % 2 == 0 { Role::User } else { Role::Assistant }, i.to_string());
            m.context = if i % 2 == 0 { 0 } else { 1000 * i };
            c.messages.push(m);
        }
        assert_eq!((c.sent().len(), c.context()), (6, (5000, false)));
        c.compact = Some(Compact { summary: "s".into(), from: 4, seen: 6, context: 300 });
        assert_eq!((c.sent()[0].text.as_str(), c.context()), ("4", (300, true)));
        c.changed(4);
        assert!(c.compact.is_some(), "only sent messages changed");
        c.changed(2);
        assert_eq!((c.compact.is_none(), c.sent().len()), (true, 6));
    }

    #[test]
    fn titles_come_from_the_first_line() {
        assert_eq!(title("\n  hello fox \nmore"), "hello fox");
        assert_eq!(title(&"x".repeat(70)).chars().count(), 61);
        assert_eq!(title("  "), "new chat");
    }

    #[test]
    fn a_question_keeps_its_other_answers() {
        let say = |role, text: &str| Message::new(role, text.into());
        let mut c = Chat::new("q");
        c.messages = vec![say(Role::User, "q"), say(Role::Assistant, "one")];
        let texts = |c: &Chat| c.messages.iter().map(|m| m.text.clone()).collect::<Vec<_>>();
        assert_eq!(c.answers(), (0, 1));
        c.put_away();
        c.messages.push(say(Role::Assistant, "two"));
        c.put_away();
        c.messages.push(say(Role::Assistant, "three"));
        assert_eq!(c.answers(), (2, 3));
        for (to, text) in [(0, "one"), (2, "three"), (1, "two")] {
            c.show_answer(to);
            assert_eq!((texts(&c), c.answers()), (vec!["q".into(), text.to_owned()], (to, 3)));
        }
        // A new answer is the last one, and one that failed goes when another is shown.
        c.put_away();
        assert_eq!(c.answers(), (3, 4));
        c.messages.push(say(Role::Assistant, ""));
        c.show_answer(1);
        assert_eq!((texts(&c), c.answers()), (vec!["q".into(), "two".to_owned()], (1, 3)));
        c.show_answer(9);
        assert_eq!(c.answers(), (1, 3));
    }

    #[test]
    fn a_session_is_named_after_its_first_question() {
        let mut c = Chat::new("!cat s");
        let mut ran = Message::new(Role::User, "!cat s".into());
        ran.tools.push(Tool::default());
        c.messages.push(ran);
        c.name_after_question();
        assert_eq!(c.title, "!cat s");
        c.messages.push(Message::new(Role::User, "/plan a den".into()));
        let mut own = Chat { title: "foxes".into(), ..c.clone() };
        c.name_after_question();
        own.name_after_question();
        assert_eq!((c.title.as_str(), own.title.as_str()), ("a den", "foxes"));
        c.messages.push(Message::new(Role::User, "and more".into()));
        c.name_after_question();
        assert_eq!(c.title, "a den");
    }

    #[test]
    fn chats_survive_a_round_trip_and_broken_files_stay() {
        let dir = std::env::temp_dir().join(format!("huli-store-{}", std::process::id()));
        let mut c = Chat::new("hi");
        c.messages.push(Message::new(Role::User, "hi".into()));
        write(&dir.join(format!("{}.json", c.id)), &serde_json::to_vec(&c).unwrap()).unwrap();
        write(&dir.join("bad.json"), b"{").unwrap();
        let (chats, problem) = load_chats(&dir);
        assert_eq!(chats, [c]);
        assert!(problem.unwrap().contains("bad.json"));
        assert!(dir.join("bad.json").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
