//! Commands typed into the message box, such as "/new".

use super::{App, Mode};
use crate::server::State;
use crate::store::{Role, Thinking};
use crate::theme;
use eframe::egui;

#[derive(Clone, PartialEq)]
enum Action {
    New,
    Think,
    Level(Thinking),
    Themes,
    Theme(&'static str),
    Add,
    Retry,
    Copy,
    Unload,
    Settings,
    /// Puts the skill's name into the message box, to be followed by a question.
    Skill(String),
}

const ALL: [(&str, &str, Action); 9] = [
    ("/new", "start a new chat", Action::New),
    ("/clear", "start over with an empty context, this chat stays in the list", Action::New),
    ("/thinking", "choose how long the model thinks", Action::Think),
    ("/theme", "choose the colors", Action::Themes),
    ("/add", "add files or pictures", Action::Add),
    ("/retry", "ask for the last reply again", Action::Retry),
    ("/copy", "copy the last reply", Action::Copy),
    ("/unload", "free the video memory", Action::Unload),
    ("/settings", "open the settings", Action::Settings),
];

pub struct Command {
    pub name: String,
    pub about: String,
    /// Shown at the right end.
    pub note: String,
    /// Whether it can be used right now.
    pub ready: bool,
    action: Action,
}

pub fn about(level: Thinking) -> &'static str {
    match level {
        Thinking::Off => "answers at once",
        Thinking::Low => "a short thought first",
        Thinking::High => "the server's normal amount",
        Thinking::Xhigh => "the longest, for hard questions",
    }
}

impl App {
    /// The commands that fit what is typed so far. Empty for a normal message, also
    /// for one that starts with a path like "/etc".
    pub fn commands(&self) -> Vec<Command> {
        let Some(draft) = self.drafts.get(&self.current).filter(|d| d.starts_with('/')) else { return Vec::new() };
        if self.view.dismissed.as_ref() == Some(draft) {
            return Vec::new();
        }
        let typed = draft.to_lowercase();
        if let Some(level) = typed.strip_prefix("/thinking ").or_else(|| typed.strip_prefix("/think ")) {
            let fits = Thinking::ALL.iter().filter(|l| l.name().starts_with(level.trim()));
            return fits
                .map(|l| Command {
                    name: format!("/thinking {}", l.name()),
                    about: about(*l).into(),
                    note: if *l == self.config.thinking { "now".into() } else { String::new() },
                    ready: true,
                    action: Action::Level(*l),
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
        let own = ALL.iter().map(|(name, about, action)| Command {
            name: (*name).into(),
            about: (*about).into(),
            note: String::new(),
            ready: self.ready(action),
            action: action.clone(),
        });
        let skills = self.skills.iter().map(|s| Command {
            name: format!("/{}", s.name),
            about: s.about.clone(),
            note: format!("skill, {:.1}k tokens", s.tokens() as f32 / 1000.0),
            ready: true,
            action: Action::Skill(s.name.clone()),
        });
        let skills = skills.filter(|s| ALL.iter().all(|(name, ..)| *name != s.name));
        own.chain(skills).filter(|c| c.name.starts_with(&typed)).collect()
    }

    /// The text to send for a message that starts with a skill's name.
    pub fn with_skill(&self, text: &str) -> Option<String> {
        let rest = text.strip_prefix('/')?;
        let rest = rest.strip_prefix("skill:").unwrap_or(rest);
        let (name, question) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        Some(self.skills.iter().find(|s| s.name == name)?.prompt(question.trim()))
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
            Action::Retry => self.can_send() && self.current_chat().is_some_and(|c| !c.messages.is_empty()),
            Action::Copy => self.last_reply().is_some(),
            Action::Unload => self.can_unload(),
            _ => true,
        }
    }

    pub fn run(&mut self, ctx: &egui::Context, command: &Command) {
        if !command.ready {
            return;
        }
        self.view.focus_input = true;
        let start = match &command.action {
            Action::Think => Some("/thinking ".to_owned()),
            Action::Themes => Some("/theme ".to_owned()),
            Action::Skill(name) => Some(format!("/{name} ")),
            _ => None,
        };
        if let Some(start) = start {
            self.drafts.insert(self.current.clone(), start);
            self.view.cursor_to_end = true;
            return;
        }
        self.drafts.remove(&self.current);
        match command.action {
            Action::New => {
                self.view.mode = Mode::Chat;
                self.open(None);
            }
            Action::Level(level) => self.set_thinking(level),
            Action::Theme(name) => self.set_theme(ctx, name),
            Action::Add => self.choose_files(),
            Action::Retry => self.retry(),
            Action::Copy => {
                if let Some(text) = self.last_reply() {
                    ctx.copy_text(text.to_owned());
                }
            }
            Action::Unload => self.unload(),
            Action::Settings => self.view.settings = Some(self.config.clone()),
            Action::Think | Action::Themes | Action::Skill(_) => {}
        }
    }

    pub fn set_theme(&mut self, ctx: &egui::Context, name: &str) {
        let mut config = self.config.clone();
        config.theme = name.to_owned();
        self.set_config(config);
        self.recolor(ctx);
    }

    /// Applies the theme and the changes to it.
    pub fn recolor(&mut self, ctx: &egui::Context) {
        let changes = self.config.colors.get(&self.config.theme).cloned().unwrap_or_default();
        if let Some(p) = theme::select(ctx, &self.config.theme, &changes) {
            self.problem = Some(p);
        }
    }

    /// A theme as it would look, with the changes to it.
    pub fn theme(&self, name: &str) -> theme::Theme {
        theme::named(name, self.config.colors.get(name).unwrap_or(&Default::default())).0
    }

    pub fn set_thinking(&mut self, level: Thinking) {
        let mut config = self.config.clone();
        config.thinking = level;
        self.set_config(config);
        self.view.focus_input = true;
    }
}
