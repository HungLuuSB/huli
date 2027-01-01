//! Commands typed into the message box, such as "/new".

use super::App;
use crate::server::State;
use crate::store::{Access, Corners, Preset, Role, Thinking};
use crate::theme;
use eframe::egui;

#[derive(Clone, PartialEq)]
enum Action {
    New,
    Think,
    Level(Thinking),
    Themes,
    Theme(&'static str),
    Layouts,
    Layout(Preset),
    Presets,
    Preset(String),
    Plan,
    Tasks,
    Web,
    Python,
    Compact,
    AutoCompacts,
    AutoCompact(u32),
    Add,
    Retry,
    Undo(bool),
    Remember,
    Context,
    Go,
    Commit,
    Copy,
    Unload,
    Settings,
    Tools,
    /// Puts the skill's name into the message box, to be followed by a question.
    Skill(String),
    /// A command of an extension, and whether a text follows.
    Extension(String, String, bool),
    /// Completes the name of a file of the project.
    File(String),
}

const ALL: [(&str, &str, Action); 25] = [
    ("/new", "start a new chat", Action::New),
    ("/clear", "start over with an empty context, this chat stays in the list", Action::New),
    ("/go", "find a chat, a file or a command by its name, also with ctrl+k", Action::Go),
    ("/thinking", "choose how long the model thinks", Action::Think),
    ("/preset", "choose who the model is: instructions and parameters under one name", Action::Presets),
    ("/plan", "in code mode: make a plan first, and start it when you agree", Action::Plan),
    ("/tasks", "in code mode: let the model do several things alone, each in its own copy of the project", Action::Tasks),
    ("/web", "let the model search the web, or not any more", Action::Web),
    ("/python", "let the model of a chat calculate with Python, or not any more", Action::Python),
    ("/theme", "choose the colors", Action::Themes),
    ("/layout", "choose where things are", Action::Layouts),
    ("/add", "add files or pictures", Action::Add),
    ("/context", "see what fills the context, and how much came from the cache", Action::Context),
    ("/compact", "summarize the older messages, to make room", Action::Compact),
    ("/autocompact", "do that by itself when the context is this full", Action::AutoCompacts),
    ("/retry", "ask for the last reply again", Action::Retry),
    ("/undo", "in code mode: take back what the model changed in the files", Action::Undo(false)),
    ("/redo", "bring back what you undid", Action::Undo(true)),
    ("/commit", "in code mode: save the changes in git, with a message that the model can write", Action::Commit),
    ("/remember", "add a note about you that the model gets in every chat", Action::Remember),
    ("/copy", "copy the last reply", Action::Copy),
    ("/unload", "free the video memory", Action::Unload),
    ("/tools", "see what the model can do, and what it has to ask for", Action::Tools),
    ("/skills", "see your skills and their instructions", Action::Tools),
    ("/settings", "open the settings", Action::Settings),
];

/// Whether Huli has a command with this name.
pub fn is_own(name: &str) -> bool {
    ALL.iter().any(|(own, ..)| own.strip_prefix('/') == Some(name))
}

pub struct Command {
    pub name: String,
    pub about: String,
    /// Shown at the right end.
    pub note: String,
    /// Whether it can be used right now.
    pub ready: bool,
    action: Action,
}

impl Command {
    /// A line that only shows a word.
    pub fn word(word: &str) -> Self {
        Self { name: word.into(), about: String::new(), note: String::new(), ready: true, action: Action::File(word.into()) }
    }
}

/// The choices for compacting by itself, in percent of the context. 0 is never.
pub const AUTO_COMPACT: [u32; 6] = [0, 50, 60, 70, 80, 90];

/// Splits a text before an unfinished "@name" at its end.
pub fn mention(draft: &str) -> Option<(&str, &str)> {
    let start = draft.rfind(char::is_whitespace).map_or(0, |i| i + draft[i..].chars().next().map_or(0, char::len_utf8));
    let (before, word) = draft.split_at(start);
    Some((before, word.strip_prefix('@')?))
}

pub fn percent(p: u32) -> String {
    if p == 0 { "off".into() } else { p.to_string() + "%" }
}

pub fn about_layout(preset: Preset) -> &'static str {
    match preset {
        Preset::Normal => "lines between the parts",
        Preset::Full => "boxes, and all numbers below",
        Preset::Tiles => "separate panels with gaps",
        Preset::Terminal => "tabs on top, dense lines",
        Preset::Soft => "round panels and bubbles",
    }
}

pub fn about_access(access: Access) -> &'static str {
    match access {
        Access::Ask => "asks before every change and command",
        Access::Auto => "works alone in the project, by your rules",
        Access::Full => "complete power, asks nothing",
    }
}

pub fn about(level: Thinking) -> &'static str {
    match level {
        Thinking::Off => "answers at once",
        Thinking::Minimal => "hardly any thought",
        Thinking::Low => "a short thought first",
        Thinking::Medium => "some more thought",
        Thinking::High => "a long thought",
        Thinking::Xhigh => "longer, for hard questions",
        Thinking::Max => "as much as the model can",
    }
}

impl App {
    /// The commands that fit what is typed so far. Empty for a normal message, also
    /// for one that starts with a path like "/etc".
    pub fn commands(&self) -> Vec<Command> {
        let Some(draft) = self.drafts.get(&self.current) else { return Vec::new() };
        if self.view.dismissed.as_ref() == Some(draft) {
            return Vec::new();
        }
        if self.terminal().is_some() {
            return Vec::new();
        }
        if !draft.starts_with('/') {
            return self.mentions(draft);
        }
        let typed = draft.to_lowercase();
        if let Some(level) = typed.strip_prefix("/thinking ").or_else(|| typed.strip_prefix("/think ")) {
            let fits = self.levels().iter().filter(|l| l.name().starts_with(level.trim()));
            return fits
                .map(|l| Command {
                    name: format!("/thinking {}", l.name()),
                    about: about(*l).into(),
                    note: if *l == self.thinking() { "now".into() } else { String::new() },
                    ready: true,
                    action: Action::Level(*l),
                })
                .collect();
        }
        if let Some(name) = typed.strip_prefix("/preset ") {
            let now = self.preset_name();
            let fits = self.preset_lines().into_iter().filter(|[n, ..]| n.to_lowercase().contains(name.trim()));
            return fits
                .map(|[name, about, note]| Command {
                    note: if name == now { "now".into() } else { note },
                    action: Action::Preset(name.clone()),
                    name: format!("/preset {name}"),
                    about,
                    ready: true,
                })
                .collect();
        }
        if let Some(name) = typed.strip_prefix("/theme ") {
            let fits = theme::NAMES.into_iter().filter(|n| n.starts_with(name.trim()));
            return fits
                .map(|n| Command {
                    name: format!("/theme {n}"),
                    about: if self.theme(n).is_light() { "light".into() } else { "dark".into() },
                    note: if n == self.config.theme { "now".into() } else { String::new() },
                    ready: true,
                    action: Action::Theme(n),
                })
                .collect();
        }
        if let Some(name) = typed.strip_prefix("/layout ") {
            let now = self.config.layout.preset();
            let fits = Preset::ALL.iter().filter(|p| p.name().starts_with(name.trim()));
            return fits
                .map(|p| Command {
                    name: format!("/layout {}", p.name()),
                    about: about_layout(*p).into(),
                    note: if Some(*p) == now { "now".into() } else { String::new() },
                    ready: true,
                    action: Action::Layout(*p),
                })
                .collect();
        }
        if let Some(share) = typed.strip_prefix("/autocompact ") {
            let fits = AUTO_COMPACT.iter().map(|p| (*p, percent(*p))).filter(|(_, name)| name.starts_with(share.trim()));
            return fits
                .map(|(p, name)| Command {
                    name: format!("/autocompact {name}"),
                    about: if p == 0 { "only with /compact".into() } else { format!("when {p}% of the context is used") },
                    note: if p == self.config.auto_compact { "now".into() } else { String::new() },
                    ready: true,
                    action: Action::AutoCompact(p),
                })
                .collect();
        }
        self.all_commands().into_iter().filter(|c| c.name.starts_with(&typed)).collect()
    }

    /// The own commands, and the skills.
    pub fn all_commands(&self) -> Vec<Command> {
        let own = ALL.iter().map(|(name, about, action)| Command {
            name: (*name).into(),
            about: (*about).into(),
            note: String::new(),
            ready: self.ready(action),
            action: action.clone(),
        });
        let skills = self.skills.all.iter().map(|s| Command {
            name: format!("/{}", s.name),
            about: s.about.clone(),
            note: format!("skill, {} tokens", super::view::count(s.tokens())),
            ready: true,
            action: Action::Skill(s.name.clone()),
        });
        let skills = skills.filter(|s| ALL.iter().all(|(name, ..)| *name != s.name));
        let more = self.extension_commands().into_iter().map(|(e, c)| Command {
            name: format!("/{}", c.name),
            about: c.about.clone(),
            note: e.name.clone(),
            ready: true,
            action: Action::Extension(e.id.clone(), c.name.clone(), c.text),
        });
        own.chain(skills).chain(more).collect()
    }

    /// The files of the project that fit an unfinished "@name" at the end of the text.
    fn mentions(&self, draft: &str) -> Vec<Command> {
        let (Some((_, name)), Some(project)) = (mention(draft), self.project()) else { return Vec::new() };
        let Some((_, files)) = self.listed.as_ref().filter(|(folder, _)| folder == project) else { return Vec::new() };
        let name = name.to_lowercase();
        let rank = |path: &str| {
            let path = path.to_lowercase();
            let file = path.rsplit('/').next().unwrap_or(&path);
            match () {
                _ if file.starts_with(&name) => Some(0),
                _ if file.contains(&name) => Some(1),
                _ if path.contains(&name) => Some(2),
                _ => None,
            }
        };
        let mut fits: Vec<(u8, &String)> = files.iter().filter_map(|f| Some((rank(f)?, f))).collect();
        fits.sort_by_key(|(rank, f)| (*rank, f.len()));
        fits.into_iter()
            .take(50)
            .map(|(_, f)| Command {
                name: f.clone(),
                about: String::new(),
                note: String::new(),
                ready: true,
                action: Action::File(f.clone()),
            })
            .collect()
    }

    /// The agent reads its skills itself, and only needs the name.
    pub fn skill_call(&self, text: &str) -> Option<String> {
        self.with_skill(text)?;
        let rest = text.strip_prefix('/')?;
        Some(format!("/skill:{}", rest.strip_prefix("skill:").unwrap_or(rest)))
    }

    /// The text to send for a message that starts with a skill's name.
    pub fn with_skill(&self, text: &str) -> Option<String> {
        let rest = text.strip_prefix('/')?;
        let rest = rest.strip_prefix("skill:").unwrap_or(rest);
        let (name, question) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        Some(self.skills.all.iter().find(|s| s.name == name)?.prompt(question.trim()))
    }

    fn last_reply(&self) -> Option<&str> {
        let m = self.current_chat()?.messages.iter().rev().find(|m| m.role == Role::Assistant)?;
        Some(m.text.as_str()).filter(|t| !t.is_empty())
    }

    pub fn can_unload(&self) -> bool {
        self.snapshot.state == State::Idle && self.active.is_none() && !self.unloading
    }

    fn ready(&self, action: &Action) -> bool {
        match action {
            Action::Retry => self.can_retry() && self.current_chat().is_some_and(|c| !c.messages.is_empty()),
            Action::Undo(redo) => self.can_undo(*redo),
            Action::Copy => self.last_reply().is_some(),
            Action::Commit => self.can_commit(),
            Action::Plan => self.view.mode == super::Mode::Code,
            Action::Compact => self.can_send() && self.can_compact(),
            Action::Unload => self.can_unload(),
            _ => true,
        }
    }

    /// The text that a command puts into the message box, when something has to follow it.
    fn start(&self, command: &Command) -> Option<String> {
        match &command.action {
            Action::Think => Some("/thinking ".to_owned()),
            Action::Presets => Some("/preset ".to_owned()),
            Action::Plan => Some("/plan ".to_owned()),
            Action::Remember => Some("/remember ".to_owned()),
            Action::Themes => Some("/theme ".to_owned()),
            Action::Layouts => Some("/layout ".to_owned()),
            Action::AutoCompacts => Some("/autocompact ".to_owned()),
            Action::Skill(name) => Some(format!("/{name} ")),
            Action::Extension(_, name, true) => Some(format!("/{name} ")),
            Action::File(path) => {
                let draft = self.drafts.get(&self.current).map_or("", |d| d.as_str());
                mention(draft).map(|(before, _)| format!("{before}@{path} "))
            }
            _ => None,
        }
    }

    /// Whether something has to follow this command in the message box.
    pub fn goes_on(&self, command: &Command) -> bool {
        self.start(command).is_some()
    }

    /// Completes what is typed to this command, without running it.
    pub fn write_out(&mut self, command: &Command) {
        self.set_draft(self.start(command).unwrap_or_else(|| command.name.clone()));
    }

    pub fn run(&mut self, ctx: &egui::Context, command: &Command) {
        if !command.ready {
            return;
        }
        self.view.focus_input = true;
        if let Some(start) = self.start(command) {
            return self.set_draft(start);
        }
        self.drafts.remove(&self.current);
        match command.action.clone() {
            Action::Preset(name) => self.choose_preset(&name),
            Action::New => self.open(None),
            Action::Level(level) => self.set_thinking(level),
            Action::Theme(name) => self.set_theme(ctx, name),
            Action::Layout(p) => self.set_layout(ctx, self.config.layout.with(p)),
            Action::Web => self.set_web(!self.config.web),
            Action::Python => self.set_python(!self.config.python),
            Action::Compact => self.compact(String::new()),
            Action::Context => self.view.usage = true,
            Action::Commit => self.toggle_commit(),
            Action::Tasks => self.toggle_tasks(),
            Action::Go => {
                self.view.jumping = Some(Default::default());
                self.view.focus_input = false; // the box takes the cursor
            }
            Action::AutoCompact(p) => {
                let mut config = self.config.clone();
                config.auto_compact = p;
                self.set_config(config);
            }
            Action::Extension(id, name, _) => self.command_extension(&id, &name, ""),
            Action::Add => self.choose_files(),
            Action::Retry => self.retry(),
            Action::Undo(redo) => self.undo(redo, false),
            Action::Copy => {
                if let Some(text) = self.last_reply() {
                    ctx.copy_text(text.to_owned());
                }
            }
            Action::Unload => self.unload(),
            Action::Settings => self.open_settings(),
            Action::Tools => {
                self.open_settings();
                self.view.page = super::view::Page::Tools;
            }
            Action::Think | Action::Presets | Action::Plan | Action::Remember | Action::Themes | Action::Layouts | Action::AutoCompacts | Action::Skill(_) | Action::File(_) => {}
        }
    }

    pub fn set_theme(&mut self, ctx: &egui::Context, name: &str) {
        let mut config = self.config.clone();
        config.theme = name.to_owned();
        self.set_config(config);
        self.recolor(ctx);
    }

    pub fn set_layout(&mut self, ctx: &egui::Context, layout: crate::store::Layout) {
        let mut config = self.config.clone();
        config.layout = layout;
        self.set_config(config);
        self.recolor(ctx);
        self.view.rearranged();
    }

    /// Applies the theme and the changes to it.
    pub fn recolor(&mut self, ctx: &egui::Context) {
        let changes = self.config.colors.get(&self.config.theme).cloned().unwrap_or_default();
        if let Some(p) = theme::select(ctx, &self.config.theme, &changes, self.config.layout.corners == Corners::Round, &self.config.letters) {
            self.problem = Some(p);
        }
    }

    /// A theme as it would look, with the changes to it.
    pub fn theme(&self, name: &str) -> theme::Theme {
        theme::named(name, self.config.colors.get(name).unwrap_or(&Default::default())).0
    }

    /// How long the model can think.
    pub fn levels(&self) -> &[Thinking] {
        if self.snapshot.levels.is_empty() { Thinking::COMMON } else { &self.snapshot.levels }
    }

    /// The chosen level, or the closest one the model has.
    pub fn thinking(&self) -> Thinking {
        self.level(self.preset()).closest(&self.snapshot.levels)
    }

    pub fn set_thinking(&mut self, level: Thinking) {
        let mut config = self.config.clone();
        match self.preset().filter(|p| p.thinking.is_some()) {
            Some(p) => drop(config.preset_thinking.insert(p.name.clone(), level)),
            None => config.thinking = level,
        }
        self.set_config(config);
        self.view.focus_input = true;
    }
}

#[cfg(test)]
mod tests {
    use super::mention;

    #[test]
    fn mentions_are_at_the_end() {
        assert_eq!(mention("look at @src/a"), Some(("look at ", "src/a")));
        assert_eq!(mention("@"), Some(("", "")));
        assert_eq!(mention("ä\u{3000}@x"), Some(("ä\u{3000}", "x")));
        assert_eq!(mention("me@home"), None);
        assert_eq!(mention("@done "), None);
    }
}
