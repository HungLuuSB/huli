//! The window's state and what happens on each event. Drawing is in `view`.

mod commands;
mod view;

use crate::process;
use crate::server::{self, Options, Poller, Request, Snapshot, State, Update};
use crate::skills::Skill;
use crate::store::{Chat, Config, Disk, Message, Paths, Role, expand, title};
use eframe::egui;
use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

pub enum Event {
    Server(Snapshot),
    /// The server Huli started has ended, with a message if that was unexpected.
    ServerExited(Option<String>),
    Unloaded(Option<String>),
    Chat(u64, Update),
    ChatsLoaded(Vec<Chat>),
    Skills(Vec<Skill>),
    Problem(String),
}

/// How the background threads reach the window.
#[derive(Clone)]
pub struct Events {
    tx: Sender<Event>,
    ctx: egui::Context,
}

impl Events {
    pub fn send(&self, e: Event) {
        // Tokens come faster than anyone reads: 20 redraws a second are enough.
        let soon = matches!(e, Event::Chat(_, Update::Text(_) | Update::Thinking(_)));
        if self.tx.send(e).is_ok() {
            match soon {
                true => self.ctx.request_repaint_after(Duration::from_millis(50)),
                false => self.ctx.request_repaint(),
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Chat,
    Code,
}

/// The reply being written.
struct Active {
    id: u64,
    chat: String,
    _request: Request,
    sent: Instant,
    first: Option<Instant>,
    /// Pieces received so far, for the live speed.
    tokens: u64,
}

pub struct App {
    events: Events,
    inbox: Receiver<Event>,
    paths: Paths,
    config: Config,
    snapshot: Snapshot,
    poller: Poller,
    interval: Duration,

    // Dropped in this order: end the reply, then the server, then finish writing.
    active: Option<Active>,
    server: Option<process::Server>,
    disk: Disk,

    stopping: bool,
    unloading: bool,
    next_id: u64,
    /// Chats whose last message waits for the current reply to end.
    waiting: VecDeque<String>,
    chats: Vec<Chat>,
    current: Option<String>,
    drafts: HashMap<Option<String>, String>,
    skills: Vec<Skill>,
    problem: Option<String>,
    view: view::ViewState,
}

impl App {
    pub fn new(ctx: &egui::Context, paths: Paths, config: Config, problem: Option<String>) -> Self {
        let (tx, inbox) = channel();
        let events = Events { tx, ctx: ctx.clone() };
        Self {
            poller: Poller::start(config.port, events.clone()),
            disk: Disk::start(paths.clone(), events.clone()),
            interval: Duration::ZERO,
            events,
            inbox,
            paths,
            config,
            snapshot: Snapshot::default(),
            active: None,
            server: None,
            stopping: false,
            unloading: false,
            next_id: 0,
            waiting: VecDeque::new(),
            chats: Vec::new(),
            current: None,
            drafts: HashMap::new(),
            skills: Vec::new(),
            problem,
            view: view::ViewState::default(),
        }
    }

    /// Handles everything the background threads reported.
    pub fn update(&mut self) {
        while let Ok(e) = self.inbox.try_recv() {
            match e {
                Event::Server(s) => self.snapshot = s,
                Event::ServerExited(problem) => {
                    self.server = None;
                    self.stopping = false;
                    if problem.is_some() {
                        self.problem = problem;
                    }
                    self.poll_now();
                }
                Event::Unloaded(problem) => {
                    self.unloading = false;
                    if let Some(p) = problem {
                        self.problem = Some(format!("unload failed: {p}"));
                    }
                    self.poll_now();
                }
                Event::ChatsLoaded(saved) => {
                    let known: Vec<_> = self.chats.iter().map(|c| c.id.clone()).collect();
                    self.chats.extend(saved.into_iter().filter(|c| !known.contains(&c.id)));
                }
                Event::Skills(s) => self.skills = s,
                Event::Problem(p) => self.problem = Some(p),
                Event::Chat(id, u) if self.active.as_ref().is_some_and(|a| a.id == id) => self.reply(u),
                Event::Chat(..) => {}
            }
        }
    }

    fn poll_now(&self) {
        self.poller.every(self.interval.max(Duration::from_millis(500)));
    }

    /// Asks for the status often while something happens, and rarely otherwise.
    fn set_polling(&mut self, focused: bool) {
        let busy = self.active.is_some() || self.server.is_some() && !self.snapshot.online() || self.unloading;
        let interval = Duration::from_millis(match (busy, focused) {
            (true, _) => 500,
            (_, true) => 2_000,
            _ => 10_000,
        });
        if interval != self.interval {
            self.interval = interval;
            self.poller.every(interval);
        }
    }

    fn chat_mut(&mut self, id: &str) -> Option<&mut Chat> {
        self.chats.iter_mut().find(|c| c.id == id)
    }

    fn current_chat(&self) -> Option<&Chat> {
        let id = self.current.as_deref()?;
        self.chats.iter().find(|c| c.id == id)
    }

    fn is_active(&self, id: &str) -> bool {
        self.active.as_ref().is_some_and(|a| a.chat == id)
    }

    fn is_waiting(&self, id: &str) -> bool {
        self.waiting.iter().any(|w| w == id)
    }

    /// Whether the open chat is being answered or waits for that.
    fn is_busy(&self) -> bool {
        self.current.as_deref().is_some_and(|id| self.is_active(id) || self.is_waiting(id))
    }

    fn can_send(&self) -> bool {
        self.snapshot.online() && !self.is_busy()
    }

    /// Sends the draft of the open chat, or queues it behind the current reply.
    fn send(&mut self) {
        let text = self.drafts.get(&self.current).map(|d| d.trim().to_owned()).unwrap_or_default();
        if text.is_empty() || !self.can_send() {
            return;
        }
        self.drafts.remove(&self.current);
        let id = match self.current_chat() {
            Some(c) => c.id.clone(),
            None => {
                let c = Chat::new(&text);
                let id = c.id.clone();
                self.chats.insert(0, c);
                self.current = Some(id.clone());
                id
            }
        };
        let mut message = Message::new(Role::User, text);
        message.prompt = self.with_skill(&message.text).unwrap_or_default();
        let Some(chat) = self.chat_mut(&id) else { return };
        chat.messages.push(message);
        self.touch(&id);
        self.ask(id);
    }

    /// Asks again for the last message, after its reply failed or was stopped.
    fn retry(&mut self) {
        let Some(id) = self.current.clone().filter(|_| self.can_send()) else { return };
        let Some(chat) = self.chat_mut(&id) else { return };
        if chat.messages.last().is_some_and(|m| m.role == Role::Assistant) {
            chat.messages.pop();
        }
        if chat.messages.last().is_some_and(|m| m.role == Role::User) {
            self.ask(id);
        }
    }

    fn ask(&mut self, id: String) {
        self.view.follow = true;
        self.view.focus_input = true;
        self.waiting.push_back(id);
        self.next();
    }

    /// Starts the first waiting request, if no reply is being written.
    fn next(&mut self) {
        if self.active.is_some() {
            return;
        }
        while let Some(id) = self.waiting.pop_front() {
            let options = Options {
                port: self.config.port,
                model: self.snapshot.model.clone(),
                system: self.config.system_prompt.clone(),
                temperature: self.config.temperature,
                thinking: self.config.thinking,
                thinking_budget: self.config.thinking_budget,
            };
            let Some(chat) = self.chats.iter_mut().find(|c| c.id == id) else { continue };
            let body = server::body(&options, &chat.messages).to_string();
            chat.messages.push(Message::new(Role::Assistant, String::new()));
            self.next_id += 1;
            self.active = Some(Active {
                id: self.next_id,
                chat: id,
                _request: Request::start(self.next_id, options.port, body, self.events.clone()),
                sent: Instant::now(),
                first: None,
                tokens: 0,
            });
            return;
        }
    }

    fn reply(&mut self, u: Update) {
        let Some(a) = &mut self.active else { return };
        let Some(m) = self.chats.iter_mut().find(|c| c.id == a.chat).and_then(|c| c.messages.last_mut()) else { return };
        if matches!(u, Update::Text(_) | Update::Thinking(_)) {
            a.tokens += 1;
            if a.first.is_none() {
                a.first = Some(Instant::now());
                m.ttft_ms = a.sent.elapsed().as_millis() as u64;
            }
        }
        match u {
            Update::Thinking(s) => m.thinking += &s,
            Update::Text(s) => {
                if m.text.is_empty() && !m.thinking.is_empty() {
                    m.think_ms = a.first.map_or(0, |t| t.elapsed().as_millis() as u64);
                }
                m.text += &s;
            }
            Update::Done(s) => {
                m.tokens = s.tokens;
                m.context = s.context;
                m.per_second = s.per_second;
                m.cut = s.cut;
                self.finish();
            }
            Update::Failed(e) => {
                m.error = Some(e);
                self.finish();
            }
        }
    }

    /// The running reply ended, whatever the reason.
    fn finish(&mut self) {
        let Some(a) = self.active.take() else { return };
        if let Some(chat) = self.chat_mut(&a.chat)
            && let Some((m, earlier)) = chat.messages.split_last_mut()
        {
            if m.tokens == 0 {
                m.tokens = a.tokens;
            }
            if m.context == 0 && m.tokens > 0 {
                // The server reports this only at the end, so estimate it here.
                let before = earlier.iter().rev().find(|m| m.context > 0).map_or(0, |m| m.context);
                let asked = earlier.last().map_or(0, |m| m.text.chars().count() as u64 / 4);
                m.context = before + asked + m.tokens;
            }
            if let Some(first) = a.first {
                let s = first.elapsed().as_secs_f32();
                if m.per_second == 0.0 && s > 0.0 {
                    m.per_second = a.tokens as f32 / s;
                }
                if m.think_ms == 0 && !m.thinking.is_empty() {
                    m.think_ms = (s * 1000.0) as u64;
                }
            }
        }
        self.touch(&a.chat);
        self.next();
    }

    /// Stops the reply of the open chat, or takes its message back from the queue.
    fn stop(&mut self) {
        let Some(id) = self.current.clone() else { return };
        self.view.focus_input = true;
        if self.is_active(&id) {
            if let Some(m) = self.chat_mut(&id).and_then(|c| c.messages.last_mut()) {
                m.stopped = true;
            }
            self.finish();
        } else if self.is_waiting(&id) {
            self.waiting.retain(|w| *w != id);
            let Some(chat) = self.chat_mut(&id) else { return };
            let Some(m) = chat.messages.pop() else { return };
            if chat.messages.is_empty() {
                self.delete(&id);
            } else {
                self.touch(&id);
            }
            let draft = self.drafts.entry(self.current.clone()).or_default();
            if draft.trim().is_empty() {
                *draft = m.text;
            }
        }
    }

    /// Moves a chat to the top of the list and saves it.
    fn touch(&mut self, id: &str) {
        if let Some(i) = self.chats.iter().position(|c| c.id == id) {
            let mut c = self.chats.remove(i);
            c.updated = chrono::Local::now().timestamp();
            self.disk.save(&c);
            self.chats.insert(0, c);
        }
    }

    fn rename(&mut self, id: &str, name: &str) {
        let name = title(name);
        if let Some(i) = self.chats.iter().position(|c| c.id == id) {
            self.chats[i].title = name;
            self.disk.save(&self.chats[i]);
        }
    }

    fn delete(&mut self, id: &str) {
        self.waiting.retain(|w| w != id);
        self.chats.retain(|c| c.id != id);
        self.disk.delete(id);
        self.drafts.remove(&Some(id.to_owned()));
        if self.current.as_deref() == Some(id) {
            self.open(None);
        }
        if self.is_active(id) {
            self.active = None;
            self.next();
        }
    }

    fn open(&mut self, id: Option<String>) {
        self.current = id;
        self.view.opened();
    }

    fn start_server(&mut self) {
        if self.server.is_none() && !self.snapshot.online() {
            self.problem = None;
            self.server = Some(process::Server::start(
                expand(&self.config.server_command),
                self.config.port,
                self.paths.data.join("server.log"),
                self.events.clone(),
            ));
        }
    }

    fn stop_server(&mut self) {
        if let Some(s) = &self.server {
            s.stop();
            self.stopping = true;
        }
    }

    fn unload(&mut self) {
        self.unloading = true;
        server::unload(self.config.port, self.events.clone());
    }

    fn set_config(&mut self, config: Config) {
        if config.port != self.config.port {
            self.poller = Poller::start(config.port, self.events.clone());
            self.interval = Duration::ZERO;
            self.snapshot = Snapshot::default();
        }
        self.config = config;
        self.disk.save_config(&self.config);
    }

    /// What the reply is waiting for, before its first token.
    fn progress(&self) -> String {
        let s = &self.snapshot;
        match s.state {
            State::Loading | State::Unloaded => "loading the model…".into(),
            State::Reading if s.reading.1 > 0 => format!("reading the message, {} of {} tokens…", s.reading.0, s.reading.1),
            State::Generating if self.active.as_ref().is_some_and(|a| a.sent.elapsed().as_secs() >= 2) => {
                "waiting: the server is answering another program…".into()
            }
            _ => "reading the message…".into(),
        }
    }
}

impl Drop for App {
    /// Keeps what was written so far when the window closes.
    fn drop(&mut self) {
        self.waiting.clear();
        if let Some(a) = &self.active {
            let id = a.chat.clone();
            if let Some(m) = self.chat_mut(&id).and_then(|c| c.messages.last_mut()) {
                m.stopped = true;
            }
            self.finish();
        }
    }
}

impl eframe::App for App {
    /// Also runs while the window is hidden, so replies continue there.
    fn logic(&mut self, _ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.update();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }
}
