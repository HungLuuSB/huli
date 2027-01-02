//! The window's state and what happens on each event. Drawing is in `view`.

mod commands;
mod commit;
mod extension;
mod jump;
mod preset;
mod queue;
mod rail;
mod setup;
mod tabs;
mod view;
mod write;

use crate::agent::{self, Agent, Answer, Question, Task};
use crate::cmd::{self, CMD};
use crate::complete::{self, Found};
use crate::edit::Unsaved;
use crate::editor;
use crate::extensions::{Extensions, Offer, Running};
use crate::files::{self, File, Source};
use crate::git::{self, Branch, Change, Git};
use crate::notes::{self, Note};
use crate::plan::{self, Plan};
use crate::presets::Presets;
use crate::process;
use crate::rules;
use crate::server::{self, Options, Poller, Request, Snapshot, State, Update};
use crate::shell::{self, Shell};
use crate::skills::Skills;
use crate::store::{Access, Chat, Compact, Config, Corners, Disk, Message, Mode, Paths, Role, Sampling, Thinking, Tool, Unsent, expand, last_mode, list, title};
use crate::tasks;
use crate::theme;
use crate::tree;
use crate::undo;
use crate::usage;
use crate::web;
use eframe::egui;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

pub enum Event {
    Server(Snapshot),
    /// The server Huli started has ended, with a message if that was unexpected.
    ServerExited(Option<String>),
    /// What the running server was started with.
    Arguments(Option<Vec<(String, String)>>),
    Unloaded(Option<String>),
    /// The model was loaded again with other options.
    Reloaded(Option<String>),
    /// The file dialog closed, for this chat's draft.
    Chosen(Draft, Vec<PathBuf>),
    /// The model that was chosen, and whether the server waits for it to start.
    Model(Option<PathBuf>, bool),
    /// A file is ready to be sent, or cannot be used.
    Added(Draft, Result<File, String>),
    /// A small version of a kept picture.
    Thumbnail(String, Option<egui::ColorImage>),
    /// A picture that an extension shows.
    Picture(String, Option<egui::ColorImage>),
    Chat(u64, Update),
    Agent(u64, agent::Update),
    /// What a tool for the web brought: the number of the reply, of the question, and the text.
    Web(u64, String, Result<String, String>),
    /// The files of a project.
    Listed(PathBuf, Vec<String>),
    /// What git knows about a project.
    Git(PathBuf, Git, Option<Branch>, Vec<Change>),
    /// Every file of a project that is not committed.
    Uncommitted(PathBuf, Vec<Change>),
    /// The changes for a commit, as text for the model.
    Described(PathBuf, String),
    Committed(PathBuf, Result<(), String>),
    /// A file of a project, to read it.
    Page(PathBuf, String, Option<PathBuf>, Instant, Result<view::Shown, String>),
    /// How many lines came and went in the files of a turn.
    Counted(String, usize, Vec<Option<(usize, usize)>>),
    /// The virtual environment of a project.
    Venv(PathBuf, Option<PathBuf>),
    /// What the end of this command can become.
    Completed(String, Found),
    /// The dialog for a project folder closed.
    Folder(Option<PathBuf>),
    /// A folder for skills, or for presets.
    OwnFolder(Own, Option<PathBuf>),
    /// A folder for an extension, and the button that asked for it.
    Picked(String, String, Option<PathBuf>),
    /// The fonts to choose from.
    Fonts(Vec<String>),
    ChatsLoaded(Vec<Chat>),
    /// What was in the message boxes when Huli closed.
    Unsent(Vec<Unsent>),
    /// Changes in files that were not saved when Huli closed.
    Edits(Vec<Unsaved>),
    /// A file was saved with this text, or it has another text from somebody else.
    Saved(PathBuf, String, Result<Option<String>, String>),
    Skills(Skills),
    Presets(Presets),
    Extensions(Extensions),
    /// The changes of this turn of a session were undone, or done again.
    Undone(String, usize, Result<undo::Outcome, String>),
    Problem(String),
    /// What a command of the user puts out: its chat, its number there, and the output.
    Shell(String, String, shell::Output),
    /// The tasks that waited when Huli closed.
    Queue(tasks::Queue),
    /// Whether tasks can work in a project, and the command that most likely tests it.
    About(PathBuf, bool, String),
    /// The copy of a project for a task, with the commit it was made from.
    Copied(String, PathBuf, Result<(PathBuf, String), String>),
    /// What the check of a task puts out.
    Checked(u64, String, shell::Output),
    /// The files that a task has changed, and those that still have two versions in them.
    Touched(String, Vec<tasks::Touched>, Vec<String>),
    /// A copy has the newest files of its project, with the changes of the task in them.
    Renewed(String, PathBuf, Result<(String, tasks::Clashes), String>),
    /// The result of a task was taken over into the project.
    Kept(String, Result<tasks::Kept, String>),
}

/// The chat a draft belongs to. `None` is the new chat, and an empty id the new session.
type Draft = Option<String>;

/// How the background threads reach the window.
#[derive(Clone)]
pub struct Events {
    tx: Sender<Event>,
    ctx: egui::Context,
}

impl Events {
    pub fn send(&self, e: Event) {
        // Tokens come faster than anyone reads: 20 redraws a second are enough.
        let soon = matches!(
            e,
            Event::Chat(_, Update::Text(_) | Update::Thinking(_) | Update::Calling(_))
                | Event::Shell(_, _, shell::Output { failed: None, .. })
                | Event::Checked(_, _, shell::Output { failed: None, .. })
                | Event::Agent(_, agent::Update::Text(_) | agent::Update::Thinking(_) | agent::Update::Piece | agent::Update::Output(..))
        );
        if self.tx.send(e).is_ok() {
            match soon {
                true => self.ctx.request_repaint_after(Duration::from_millis(50)),
                false => self.ctx.request_repaint(),
            }
        }
    }
}

/// The reply being written.
struct Active {
    id: u64,
    chat: String,
    work: Work,
    started: Instant,
    /// How long each part of it took, up to `counted`.
    times: Vec<(&'static str, Duration)>,
    counted: Instant,
    /// When the model got something to answer: the question, or what a tool returned.
    sent: Instant,
    first: Option<Instant>,
    /// When the last piece of the reply came.
    heard: Instant,
    /// Pieces received so far, for the live speed.
    tokens: u64,
    /// The tool the model writes a task for.
    calling: String,
    /// How many tools it has used.
    used: usize,
    /// Set while a summary is written instead of a reply.
    summary: Option<Summary>,
    /// The place of the question in the chat.
    turn: Option<usize>,
    part: Part,
    /// The agent was told to stop and has not ended yet.
    stopping: bool,
    /// What the agent wants to do and may not yet.
    questions: VecDeque<Question>,
    /// Uses of tools that run in the sandbox.
    sandboxed: HashSet<String>,
    /// Searches that run. Dropping them ends them.
    web: Vec<web::Running>,
    helper: Option<Helper>,
    /// Tasks for the helpers after it. The server answers one request at a time.
    tasks: VecDeque<Question>,
    /// What the user wrote meanwhile, and the model has not got yet.
    steers: VecDeque<Message>,
}

impl Active {
    /// The time of each part, in milliseconds.
    fn spent(&self) -> Vec<(String, u64)> {
        self.times.iter().map(|(what, time)| ((*what).to_owned(), time.as_millis() as u64)).collect()
    }
}

/// A second agent, which works on one task of the first one.
struct Helper {
    id: u64,
    agent: Agent,
    /// The task, as the question it answers.
    task: Question,
    /// Its last message.
    text: String,
    error: Option<String>,
    /// What it does, to show it.
    steps: Vec<String>,
    /// What it found in the web.
    found: String,
}

/// What the user can answer to a question of the agent.
#[derive(Clone, Copy, PartialEq)]
enum Choice {
    Once,
    Session,
    Deny,
}

impl Active {
    /// How long it has been thinking. Never 0, which means that nobody measured it: the thoughts and
    /// the answer can arrive together.
    fn thought(&self) -> u64 {
        self.first.map_or(0, |t| (self.heard.saturating_duration_since(t).as_millis() as u64).max(1))
    }

    /// Whether the thoughts have ended without a word: some servers send a tool only when all of it is written.
    fn is_silent(&self) -> bool {
        self.first.is_some() && self.heard.elapsed() > Duration::from_secs(2)
    }

    /// Another piece of the reply came.
    fn count(&mut self, m: &mut Message) {
        self.tokens += 1;
        self.heard = Instant::now();
        if self.first.is_none() {
            self.first = Some(Instant::now());
            m.ttft_ms = self.sent.elapsed().as_millis() as u64;
        }
    }
}

/// What the user has own folders for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Own {
    Skills,
    Presets,
}

/// What happens in the open chat until its reply is complete.
struct Progress {
    what: String,
    facts: Vec<String>,
    /// How much of it is done, from 0 to 1, when its end is known.
    part: Option<f32>,
    used: usize,
    time: Duration,
    times: Vec<(String, u64)>,
}

enum Work {
    /// Dropping it ends the reply.
    Chat { _request: Request },
    Agent(Agent),
}

struct Summary {
    text: String,
    /// The first message that is not covered by it.
    from: usize,
}

/// A chat whose turn has not come yet.
struct Waiting {
    chat: String,
    /// Only make a summary, with this wish for it.
    compact: Option<String>,
    part: Part,
}

/// What a request has to do with the plan of its session.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    None,
    /// The model makes the plan, and may change nothing.
    Planning,
    /// It does one step.
    Step,
    /// It works alone on a task from the queue.
    Task,
    /// It reads, and writes down when such a task is done.
    Goal,
    /// It starts fresh, can only read, and says whether that is so.
    Judge,
}

impl Part {
    /// Whether this belongs to a task from the queue, where nobody can be asked.
    fn is_task(self) -> bool {
        matches!(self, Part::Task | Part::Goal | Part::Judge)
    }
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
    /// Commands of the user that run, by session.
    shells: HashMap<String, Shell>,
    server: Option<process::Server>,
    /// What the running server was started with, once the settings asked for it.
    arguments: Option<Vec<(String, String)>>,
    disk: Disk,

    stopping: bool,
    /// Another server starts once this one has ended.
    restart: bool,
    unloading: bool,
    /// Loading the model again with other options.
    reloading: bool,
    next_id: u64,
    /// Chats whose last message waits for the current reply to end.
    waiting: VecDeque<Waiting>,
    chats: Vec<Chat>,
    current: Draft,
    /// What is open in the other mode.
    other: Draft,
    /// The project for a new session.
    folder: Option<PathBuf>,
    /// The files of a project, to mention them.
    listed: Option<(PathBuf, Vec<String>)>,
    /// The project that git was asked about, and its answer.
    git: Option<(PathBuf, Option<Git>)>,
    /// The branch that is checked out in it.
    branch: Option<Branch>,
    /// What is not committed in it.
    changes: Vec<Change>,
    commit: Option<commit::Commit>,
    /// The virtual environment that commands in this project use.
    venv: Option<(PathBuf, PathBuf)>,
    focused: bool,
    drafts: HashMap<Draft, String>,
    /// Files to send with the drafts.
    attached: HashMap<Draft, Vec<File>>,
    /// Notes on changed lines, to send with the drafts.
    notes: HashMap<Draft, Vec<Note>>,
    /// What the disk has of the drafts, once it was read, and when that was last compared.
    unsent: Option<Vec<Unsent>>,
    /// The files that the user changes here, and what the disk has of those changes.
    edits: HashMap<PathBuf, write::Edit>,
    kept_edits: Option<Vec<Unsaved>>,
    compared: Instant,
    /// Files being read.
    adding: usize,
    /// Files are being put back.
    undoing: bool,
    choosing: bool,
    /// What was open before a session of a task: the mode, its chat, and the one of the other mode.
    away: Option<(Mode, Draft, Draft)>,
    /// Settings that were left without saving: as they were, and as they are wanted.
    unsaved: Option<(Config, Config)>,
    /// The message of the open chat that the draft will replace.
    editing: Option<usize>,
    /// What the user allowed in each session, until Huli closes.
    allowed: HashMap<String, HashSet<String>>,
    /// Commands that failed in the sandbox, by session.
    failed: HashMap<String, HashSet<String>>,
    /// Sessions that were deleted while their agent worked, by its number.
    deleted: HashMap<u64, String>,
    skills: Skills,
    presets: Presets,
    /// What the extensions do for the model right now.
    calls: Vec<extension::Call>,
    extensions: Extensions,
    /// Those that are turned on, by their folders.
    running: BTreeMap<String, Running>,
    problem: Option<String>,
    /// Something that went well, shown for a moment.
    said: Option<(Cow<'static, str>, Instant)>,
    tasks: queue::Tasks,
    view: view::ViewState,
}

impl App {
    pub fn new(ctx: &egui::Context, paths: Paths, config: Config, problem: Option<String>) -> Self {
        let (tx, inbox) = channel();
        let events = Events { tx, ctx: ctx.clone() };
        let changes = config.colors.get(&config.theme).cloned().unwrap_or_default();
        let round = config.layout.corners == Corners::Round;
        let mut view = view::ViewState::default();
        view.mode = last_mode(&paths);
        let (current, other) = if view.mode == Mode::Code { (Some(String::new()), None) } else { (None, Some(String::new())) };
        let problem = theme::select(ctx, &config.theme, &changes, round, &config.letters).or(problem);
        Self {
            poller: Poller::start(config.port, events.clone()),
            disk: Disk::start(paths.clone(), paths.folders(&config), events.clone()),
            interval: Duration::ZERO,
            events,
            inbox,
            paths,
            config,
            snapshot: Snapshot::default(),
            active: None,
            shells: HashMap::new(),
            server: None,
            arguments: None,
            stopping: false,
            restart: false,
            unloading: false,
            reloading: false,
            next_id: 0,
            waiting: VecDeque::new(),
            chats: Vec::new(),
            current,
            other,
            folder: None,
            listed: None,
            git: None,
            branch: None,
            changes: Vec::new(),
            commit: None,
            venv: None,
            focused: true,
            drafts: HashMap::new(),
            attached: HashMap::new(),
            notes: HashMap::new(),
            unsent: None,
            edits: HashMap::new(),
            kept_edits: None,
            compared: Instant::now(),
            adding: 0,
            undoing: false,
            choosing: false,
            away: None,
            unsaved: None,
            editing: None,
            allowed: HashMap::new(),
            failed: HashMap::new(),
            deleted: HashMap::new(),
            skills: Skills::default(),
            presets: Presets::default(),
            calls: Vec::new(),
            extensions: Extensions::default(),
            running: BTreeMap::new(),
            problem,
            said: None,
            tasks: queue::Tasks::default(),
            view,
        }
    }

    /// Handles everything the background threads reported.
    pub fn update(&mut self) {
        // What came in since the last time ends what was going on until now.
        self.count_time();
        while let Ok(e) = self.inbox.try_recv() {
            match e {
                Event::Server(s) => {
                    if !s.online() || s.model != self.snapshot.model {
                        self.arguments = None;
                    }
                    self.snapshot = s;
                }
                Event::Arguments(all) => self.arguments = Some(all.unwrap_or_default()),
                Event::ServerExited(problem) => {
                    self.server = None;
                    self.stopping = false;
                    if std::mem::take(&mut self.restart) {
                        // What is known is still about the one before.
                        self.snapshot = Snapshot::default();
                        self.start_server();
                    }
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
                Event::Reloaded(problem) => {
                    self.reloading = false;
                    if let Some(p) = problem {
                        self.problem = Some(format!("loading the model failed: {p}"));
                    }
                    self.poller.refresh();
                }
                Event::Chosen(draft, paths) => {
                    self.choosing = false;
                    self.view.focus_input = true;
                    for p in paths {
                        self.add(draft.clone(), Source::Path(p));
                    }
                }
                Event::Model(file, start) => {
                    self.choosing = false;
                    let Some(file) = file else { continue };
                    let mut config = self.config.clone();
                    config.model_file = file.display().to_string();
                    if let Some(open) = self.view.settings.as_mut().or(self.view.setup.as_deref_mut()) {
                        open.model_file = config.model_file.clone();
                    }
                    self.set_config(config);
                    if start {
                        self.start_server();
                    }
                }
                Event::Added(draft, file) => {
                    self.adding -= 1;
                    let gone = draft.as_ref().is_some_and(|id| !id.is_empty() && self.chats.iter().all(|c| c.id != *id));
                    match file {
                        Ok(f) if gone => self.disk.remove(&[f]),
                        Ok(f) => {
                            if !f.tables.is_empty() && !self.config.cmd && self.mode() == Mode::Chat {
                                self.said = Some(("turn on >_ so that the model can calculate with all rows".into(), Instant::now()));
                            }
                            self.attached.entry(draft).or_default().push(f);
                        }
                        Err(e) => self.problem = Some(e),
                    }
                }
                Event::Picture(key, image) => self.view.pictures.add(&self.events.ctx, key, image),
                Event::Thumbnail(copy, image) => self.view.thumbnail(copy, image),
                Event::ChatsLoaded(saved) => {
                    let known: Vec<_> = self.chats.iter().map(|c| c.id.clone()).collect();
                    self.chats.extend(saved.into_iter().filter(|c| !known.contains(&c.id)));
                    if self.folder.is_none() {
                        self.folder = self.chats.iter().find_map(|c| c.project().cloned());
                    }
                    self.resume_tasks();
                }
                Event::Unsent(all) => self.restore(all),
                Event::Edits(all) => self.restore_edits(all),
                Event::Saved(file, text, result) => self.saved_edit(file, text, result),
                Event::Shell(chat, tool, output) => self.ran(&chat, &tool, output),
                Event::Queue(all) => self.saved_queue(all),
                Event::About(project, can, guess) => self.about_project(project, can, guess),
                Event::Copied(id, project, copy) => self.copied(&id, project, copy),
                Event::Checked(number, id, output) => self.checked(number, &id, output),
                Event::Touched(id, files, marked) => self.touched(&id, files, &marked),
                Event::Renewed(id, project, result) => self.renewed(&id, project, result),
                Event::Kept(id, result) => self.kept(&id, result),
                Event::Skills(s) => self.skills = s,
                Event::Presets(p) => {
                    self.view.preset_drafts.retain(|name, _| p.all.iter().any(|p| p.name == *name));
                    self.presets = p;
                }
                Event::Extensions(all) => {
                    self.extensions = all;
                    self.run_extensions();
                }
                Event::Undone(id, turn, result) => self.undone(&id, turn, result),
                Event::Problem(p) => self.problem = Some(p),
                Event::Chat(id, u) if self.active.as_ref().is_some_and(|a| a.id == id) => self.reply(u),
                Event::Chat(id, u) if self.is_commit(id) => self.commit_reply(u),
                Event::Agent(id, u) if self.active.as_ref().is_some_and(|a| a.id == id) => {
                    let look = matches!(&u, agent::Update::Tool(t) if t.done && ["bash", "write", "edit"].contains(&t.name.as_str()));
                    self.work(u);
                    if look {
                        self.check_git();
                    }
                }
                Event::Agent(id, u) if self.is_helper(id) => self.helped(u),
                Event::Web(id, question, result) if self.is_helper(id) => {
                    if let Some(h) = self.active.as_ref().and_then(|a| a.helper.as_ref()) {
                        h.agent.result(question, result);
                    }
                }
                Event::Agent(id, agent::Update::Done(_)) => {
                    // It may have written the record of its deleted session again.
                    if let Some(chat) = self.deleted.remove(&id) {
                        self.disk.delete(&chat);
                        self.ended(&chat);
                    }
                }
                Event::Web(id, question, result) if self.active.as_ref().is_some_and(|a| a.id == id) => self.brought(&question, result),
                Event::Chat(..) | Event::Agent(..) | Event::Web(..) => {}
                Event::Listed(folder, files) if self.project() == Some(&folder) => {
                    if self.listed.as_ref().is_none_or(|(f, known)| *f != folder || *known != files) {
                        self.view.tree = None;
                        self.listed = Some((folder, files));
                    }
                }
                Event::Listed(..) => {}
                Event::Git(folder, git, branch, changes) => {
                    self.look_again(&folder);
                    if let Some((_, known)) = self.git.as_mut().filter(|(f, _)| *f == folder) {
                        *known = Some(git);
                        (self.branch, self.changes) = (branch, changes);
                    }
                }
                Event::Uncommitted(folder, files) => self.uncommitted(&folder, files),
                Event::Described(folder, about) => self.described(&folder, &about),
                Event::Committed(folder, result) => self.committed(&folder, result),
                Event::Page(folder, path, since, read, page) => {
                    if let Ok(view::Shown::Text(p)) = &page {
                        self.compare_edit(&folder.join(&path), &p.raw, read);
                    }
                    let here = self.project() == Some(&folder);
                    if let Some(tab) = self.view.tabs.all.iter_mut().find(|o| here && o.path == path && o.since == since) {
                        tab.page = Some(page);
                        if let Some(f) = &mut self.view.find {
                            f.found = None;
                        }
                    }
                }
                Event::Counted(id, turn, lines) => {
                    if let Some(chat) = self.chats.iter_mut().find(|c| c.id == id) {
                        if let Some(c) = chat.messages.iter_mut().filter_map(|m| m.changed.as_mut()).find(|c| c.turn == turn) {
                            c.lines = lines;
                        }
                        self.disk.save(chat);
                    }
                }
                Event::Venv(folder, venv) => self.venv = venv.map(|v| (folder, v)),
                Event::Completed(draft, found) => self.completed(&draft, found),
                Event::OwnFolder(own, folder) => {
                    self.choosing = false;
                    if let Some(folder) = folder {
                        self.add_folder(own, view::short(&folder));
                    }
                }
                Event::Picked(extension, button, folder) => {
                    self.choosing = false;
                    if let (Some(r), Some(folder)) = (self.running.get(&extension), folder) {
                        r.tell(serde_json::json!({"event": "submit", "id": button, "value": folder}));
                    }
                }
                Event::Fonts(all) => self.view.fonts = Some(all),
                Event::Folder(folder) => {
                    self.choosing = false;
                    if self.chose_for_tasks(&folder) {
                        continue;
                    }
                    if folder.is_some() {
                        self.folder = folder;
                    }
                    self.view.focus_input = true;
                }
            }
        }
        self.hear_extensions();
        self.watch_task();
        if self.active.is_none() && self.waiting.is_empty() {
            self.next_task();
        }
    }

    /// Puts back what was not sent when Huli closed.
    fn restore(&mut self, all: Vec<Unsent>) {
        for u in &all {
            let known = |id: &String| id.is_empty() || self.chats.iter().any(|c| c.id == *id);
            if !u.chat.as_ref().is_none_or(known) {
                self.remove_files(u.files.clone());
                continue;
            }
            // Something may have been typed already.
            let draft = self.drafts.entry(u.chat.clone()).or_default();
            *draft = if draft.is_empty() { u.text.clone() } else { format!("{}\n{draft}", u.text) };
            self.attached.entry(u.chat.clone()).or_default().extend(u.files.iter().cloned());
            self.notes.entry(u.chat.clone()).or_default().extend(u.notes.iter().cloned());
            self.view.cursor_to_end |= u.chat == self.current;
        }
        self.unsent = Some(all);
    }

    /// Saves what is written in the message boxes, if it has changed.
    fn keep_unsent(&mut self) {
        self.compared = Instant::now();
        self.view.typed = false;
        let edits = self.unsaved_edits();
        if self.kept_edits.as_ref().is_some_and(|k| *k != edits) {
            self.disk.save_edits(edits.clone());
            self.kept_edits = Some(edits);
        }
        let Some(saved) = &self.unsent else { return };
        let chats: HashSet<&Draft> = self.drafts.keys().chain(self.attached.keys()).chain(self.notes.keys()).collect();
        // A message that is being changed is in its chat, and not something new.
        let mut all: Vec<Unsent> = chats
            .into_iter()
            .filter(|c| self.editing.is_none() || **c != self.current)
            .map(|c| Unsent {
                chat: c.clone(),
                text: self.drafts.get(c).cloned().unwrap_or_default(),
                files: self.attached.get(c).cloned().unwrap_or_default(),
                notes: self.notes.get(c).cloned().unwrap_or_default(),
            })
            .filter(|u| !u.text.trim().is_empty() || !u.files.is_empty() || !u.notes.is_empty())
            .collect();
        all.sort_by(|a, b| a.chat.cmp(&b.chat));
        if all != *saved {
            self.disk.save_unsent(all.clone());
            self.unsent = Some(all);
        }
    }

    fn poll_now(&self) {
        self.poller.every(self.interval.max(Duration::from_millis(500)));
    }

    /// Asks for the status often while something happens, and rarely otherwise.
    fn set_polling(&mut self, focused: bool) {
        if focused && !self.focused {
            // Something may have been committed in the meantime, or a preset or a skill was changed.
            self.check_git();
            self.disk.load_skills();
        }
        self.focused = focused;
        let busy = self.active.is_some() || self.server.is_some() && !self.snapshot.online() || self.unloading || self.reloading;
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
        self.waiting.iter().any(|w| w.chat == id)
    }

    fn is_compacting(&self, id: &str) -> bool {
        self.active.as_ref().is_some_and(|a| a.chat == id && a.summary.is_some())
    }

    /// Whether a command of the user runs in this session.
    fn is_running(&self, id: &str) -> bool {
        self.shells.contains_key(id)
    }

    /// Whether the open chat is being answered or waits for that, or runs a command.
    fn is_busy(&self) -> bool {
        self.current.as_deref().is_some_and(|id| self.is_active(id) || self.is_waiting(id) || self.is_running(id) || self.is_prepared(id))
    }

    fn mode(&self) -> Mode {
        self.view.mode
    }

    /// The new chat or the new session.
    fn blank(&self) -> Draft {
        (self.mode() == Mode::Code).then(String::new)
    }

    /// Whether a chat belongs to the open mode. Those of tasks have a place of their own.
    fn fits(&self, chat: &Chat) -> bool {
        chat.errand.is_none() && chat.folder.is_some() == (self.mode() == Mode::Code)
    }

    fn set_mode(&mut self, mode: Mode) {
        self.leave_settings();
        self.leave_tasks();
        self.view.focus_input = true;
        if self.mode() != mode {
            self.cancel_edit();
            self.view.mode = mode;
            self.disk.save_mode(mode);
            std::mem::swap(&mut self.current, &mut self.other);
            self.view.opened();
        }
    }

    /// Starts a session in this folder.
    pub fn open_folder(&mut self, folder: PathBuf) {
        self.set_mode(Mode::Code);
        self.open(None);
        self.folder = Some(folder);
    }

    /// The folder of the open or the new session.
    fn project(&self) -> Option<&PathBuf> {
        match self.current_chat() {
            Some(c) => c.folder.as_ref(),
            None => self.folder.as_ref().filter(|_| self.mode() == Mode::Code),
        }
    }

    /// Asks git about the open project again. The last answer stays until then.
    fn check_git(&mut self) {
        let Some(folder) = self.project().cloned() else { return };
        let known = self.git.take().filter(|(f, _)| *f == folder).and_then(|(_, git)| git);
        if known.is_none() {
            self.changes.clear();
            self.branch = None;
        }
        self.git = Some((folder.clone(), known));
        let events = self.events.clone();
        let commits = self.close_commit(false);
        std::thread::spawn(move || {
            events.send(Event::Venv(folder.clone(), shell::venv(&folder)));
            events.send(Event::Listed(folder.clone(), list(&folder)));
            let (git, branch, changes) = git::look(&folder);
            events.send(Event::Git(folder.clone(), git, branch, changes));
            if commits {
                let files = git::uncommitted(&folder);
                events.send(Event::Uncommitted(folder, files));
            }
        });
        self.read_page();
    }

    /// Reads the shown file. What is known of it stays until then.
    fn read_page(&self) {
        let (Some(folder), Some(tab)) = (self.project().cloned(), self.view.tabs.shown()) else { return };
        let (path, since) = (tab.path.clone(), tab.since.clone());
        let (events, read) = (self.events.clone(), Instant::now());
        std::thread::spawn(move || {
            let side = events.ctx.input(|i| i.max_texture_side).min(4096);
            let page = tree::read(&folder.join(&path), side as u32).map(|c| match c {
                tree::Content::Text(mut p) => {
                    let copy = since.as_ref().and_then(|dir| undo::before(dir, &folder.join(&path)));
                    if let Some(before) = copy.or_else(|| git::before(&folder, &path)) {
                        p.compare(&before);
                    }
                    view::Shown::Text(p)
                }
                tree::Content::Picture(look, bytes) => {
                    let texture = events.ctx.load_texture(&path, look.image, egui::TextureOptions::LINEAR);
                    view::Shown::Picture { texture, size: look.size, clear: look.clear, bytes }
                }
            });
            events.send(Event::Page(folder, path, since, read, page));
        });
    }

    /// Opens a file of the project in the editor of the user.
    fn open_in_editor(&self, path: String) {
        let Some(folder) = self.project().cloned() else { return };
        let (editor, events) = (self.config.editor.clone(), self.events.clone());
        std::thread::spawn(move || {
            if let Err(e) = editor::open(&editor, &folder, &path) {
                events.send(Event::Problem(e));
            }
        });
    }

    /// Names a file of the project in the message box.
    fn mention(&mut self, path: &str) {
        let draft = self.drafts.entry(self.current.clone()).or_default();
        if !draft.is_empty() && !draft.ends_with(char::is_whitespace) {
            draft.push(' ');
        }
        *draft += &format!("@{path} ");
        self.view.cursor_to_end = true;
        self.view.focus_input = true;
    }

    /// What git knows about the open project. Asks when another one was opened.
    fn git(&mut self) -> Option<Git> {
        if self.project() != self.git.as_ref().map(|(folder, _)| folder) {
            self.check_git();
        }
        self.git.as_ref().filter(|(folder, _)| Some(folder) == self.project())?.1
    }

    /// The virtual environment of the open project.
    fn venv(&mut self) -> Option<&PathBuf> {
        self.git(); // looks for both
        self.venv.as_ref().filter(|(folder, _)| Some(folder) == self.project()).map(|(_, v)| v)
    }

    /// The folders of the last sessions.
    fn projects(&self) -> Vec<PathBuf> {
        let mut all: Vec<PathBuf> = Vec::new();
        for f in self.folder.iter().chain(self.chats.iter().filter_map(Chat::project)) {
            if !all.contains(f) {
                all.push(f.clone());
            }
        }
        all.truncate(6);
        all
    }

    /// Lets the user pick a folder for skills or for presets.
    fn choose_own(&mut self, own: Own) {
        if std::mem::replace(&mut self.choosing, true) {
            return;
        }
        let events = self.events.clone();
        std::thread::spawn(move || {
            let title = if own == Own::Skills { "choose a folder with skills" } else { "choose the folder for presets" };
            events.send(Event::OwnFolder(own, rfd::FileDialog::new().set_title(title).pick_folder()));
        });
    }

    /// Into the open settings, to be saved there, or right away.
    fn add_folder(&mut self, own: Own, folder: String) {
        let add = |c: &mut Config| match own {
            Own::Presets => c.presets_folder = folder.clone(),
            Own::Skills if c.skill_folders.lines().any(|l| l.trim() == folder) => {}
            Own::Skills => c.skill_folders = format!("{}\n{folder}", c.skill_folders.trim_end()).trim_start().to_owned(),
        };
        if let Some(c) = self.view.settings.as_mut().or(self.view.setup.as_deref_mut()) {
            return add(c);
        }
        let mut config = self.config.clone();
        add(&mut config);
        self.set_config(config);
    }

    /// Looks for the fonts, once.
    fn find_fonts(&mut self) {
        if !std::mem::replace(&mut self.view.fonts_asked, true) {
            let events = self.events.clone();
            std::thread::spawn(move || events.send(Event::Fonts(theme::fonts())));
        }
    }

    fn choose_folder(&mut self) {
        if std::mem::replace(&mut self.choosing, true) {
            return;
        }
        let (start, events) = (self.folder.clone(), self.events.clone());
        std::thread::spawn(move || {
            let mut dialog = rfd::FileDialog::new().set_title("choose a project folder");
            if let Some(f) = start {
                dialog = dialog.set_directory(f);
            }
            events.send(Event::Folder(dialog.pick_folder()));
        });
    }

    fn can_send(&self) -> bool {
        let ready = self.mode() == Mode::Chat || self.project().is_some();
        ready && self.snapshot.online() && !self.is_busy() && !self.reloading && self.adding == 0
    }

    /// The draft while it is a command for the terminal, split after its "!" or "!!".
    fn terminal(&self) -> Option<(&str, &str)> {
        let draft = self.drafts.get(&self.current).filter(|d| self.mode() == Mode::Code && d.starts_with('!'))?;
        Some(draft.split_at(if draft.starts_with("!!") { 2 } else { 1 }))
    }

    /// The command that the draft is, when it starts with "!", and whether the model gets its
    /// result. It only does with "!!", or when the user switches it on.
    fn own_command(&self) -> Option<(&str, bool)> {
        let (mark, command) = self.terminal()?;
        Some((command.trim(), mark == "!!")).filter(|(c, _)| !c.is_empty())
    }

    fn set_draft(&mut self, text: String) {
        self.drafts.insert(self.current.clone(), text);
        self.view.cursor_to_end = true;
        self.view.focus_input = true;
    }

    /// Completes the last word of the command, or goes on to the next option.
    fn complete(&mut self, back: bool) {
        let Some((mark, command)) = self.terminal() else { return };
        let (skip, draft) = (mark.len(), format!("{mark}{command}"));
        if let Some(c) = self.view.completion.as_mut().filter(|c| c.draft == draft) {
            let n = c.found.options.len();
            let at = match c.at {
                Some(i) => (i + if back { n - 1 } else { 1 }) % n,
                None => if back { n - 1 } else { 0 },
            };
            c.at = Some(at);
            c.draft = c.found.before.clone() + c.found.options[at].trim_end();
            let text = c.draft.clone();
            return self.set_draft(text);
        }
        let Some(folder) = self.project().cloned() else { return };
        let events = self.events.clone();
        std::thread::spawn(move || {
            let found = complete::find(&draft, skip, &folder);
            events.send(Event::Completed(draft, found));
        });
    }

    /// Takes the only option, or as much as all of them share, and shows them.
    fn completed(&mut self, draft: &str, found: Found) {
        if self.drafts.get(&self.current).is_none_or(|d| d != draft) || found.options.is_empty() {
            return;
        }
        if let [only] = &found.options[..] {
            return self.set_draft(found.before + only);
        }
        let mut text = found.before.clone() + &found.shared;
        if text.len() <= draft.len() {
            text = draft.to_owned();
        }
        self.view.completion = Some(view::Completion { found, at: None, draft: text.clone() });
        self.set_draft(text);
    }

    /// Goes through the commands that were run in this project and start as the draft does.
    fn recall(&mut self, older: bool) {
        let Some((mark, typed)) = self.terminal() else { return };
        let (skip, now) = (mark.len(), format!("{mark}{typed}"));
        let (mut at, first) = self.view.recalled.take().filter(|r| r.2 == now).map_or((0, now.clone()), |r| (r.0, r.1));
        let (mark, typed) = first.split_at(skip);
        let project = self.home();
        let messages = self.chats.iter().filter(|c| c.project() == project.as_ref()).flat_map(|c| c.messages.iter().rev());
        let mut runs: Vec<_> = messages
            .filter(|m| m.role == Role::User)
            .flat_map(|m| m.tools.iter().map(|t| (m.at, t.args["command"].as_str().unwrap_or_default())))
            .filter(|(_, c)| c.starts_with(typed.trim_start()) && *c != typed)
            .collect();
        runs.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        let mut seen = HashSet::new();
        runs.retain(|(_, c)| seen.insert(*c));
        at = if older { (at + 1).min(runs.len()) } else { at.saturating_sub(1) };
        let text = if at == 0 { first.clone() } else { format!("{mark}{}", runs[at - 1].1) };
        self.view.recalled = Some((at, first, text.clone()));
        self.set_draft(text);
    }

    /// Lets the model have the result of the command being typed, or not.
    fn share_draft(&mut self) {
        let Some((mark, command)) = self.terminal() else { return };
        let text = format!("{}{command}", if mark == "!" { "!!" } else { "!" });
        self.set_draft(text);
    }

    /// Runs the user's own command in the project. That needs neither the model nor its server.
    fn run_command(&mut self) {
        let Some((command, share)) = self.own_command().map(|(c, share)| (c.to_owned(), share)) else { return };
        let Some(folder) = self.project().cloned().filter(|_| !self.is_busy()) else { return };
        self.drafts.remove(&self.current);
        let id = match self.current_chat() {
            Some(c) => c.id.clone(),
            None => {
                let mut c = Chat::new(&format!("!{command}"));
                c.folder = Some(folder.clone());
                c.preset = self.new_preset();
                let id = c.id.clone();
                self.chats.insert(0, c);
                if let Some(files) = self.attached.remove(&self.current) {
                    self.attached.insert(Some(id.clone()), files);
                }
                if let Some(notes) = self.notes.remove(&self.current) {
                    self.notes.insert(Some(id.clone()), notes);
                }
                self.current = Some(id.clone());
                id
            }
        };
        let Some(chat) = self.chat_mut(&id) else { return };
        let tool = format!("{}-{}", shell::RUN, chat.messages.len());
        let mut message = Message::new(Role::User, format!("!{command}"));
        let args = serde_json::json!({"command": command});
        message.tools.push(Tool { id: tool.clone(), name: shell::RUN.into(), args, share, ..Default::default() });
        chat.messages.push(message);
        let (events, chat) = (self.events.clone(), id.clone());
        let shell = Shell::start(command, &folder, move |o| events.send(Event::Shell(chat.clone(), tool.clone(), o)));
        self.shells.insert(id, shell);
        self.view.tabs.at = None;
        self.view.follow = true;
        self.view.focus_input = true;
    }

    /// Lets the model have the result of this command of the open session, or not.
    fn share(&mut self, message: usize) {
        let Some(id) = self.current.clone() else { return };
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == id) else { return };
        let Some(m) = chat.messages.get_mut(message) else { return };
        m.tools.iter_mut().filter(|t| !t.given).for_each(|t| t.share = !t.share);
        self.view.focus_input = true;
        if !self.shells.contains_key(&id) {
            self.disk.save(chat);
        }
    }

    /// What a command of the user has put out so far. It is saved when it has ended.
    fn ran(&mut self, id: &str, tool: &str, o: shell::Output) {
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == id) else { return };
        let title = chat.title.clone();
        let Some(t) = chat.messages.iter_mut().rev().flat_map(|m| &mut m.tools).find(|t| t.id == tool) else { return };
        (t.output, t.lines) = (o.text, o.lines);
        let Some(failed) = o.failed else { return };
        (t.done, t.failed) = (true, failed);
        let shell = self.shells.remove(id);
        self.touch(id);
        self.check_git();
        if !self.focused && self.config.notify && shell.is_some_and(|s| !s.stopping && s.started.elapsed() >= LONG) {
            announce(if failed { "the command failed" } else { "the command is done" }, title);
        }
    }

    /// Sends the draft of the open chat, or queues it behind the current reply.
    fn send(&mut self) {
        if self.own_command().is_some() {
            return self.run_command();
        }
        if self.remember() || self.write_tasks() || self.call_extension() {
            return;
        }
        if self.question().is_some_and(|q| q.tool == agent::ASK) {
            return self.write_answer();
        }
        if self.can_steer() {
            return self.steer();
        }
        let text = self.drafts.get(&self.current).map(|d| d.trim().to_owned()).unwrap_or_default();
        let attached = self.attached.get(&self.current).cloned().unwrap_or_default();
        if self.has_nothing() || !self.can_send() {
            return;
        }
        if let Some(wish) = text.strip_prefix("/compact").filter(|w| w.is_empty() || w.starts_with(char::is_whitespace)) {
            self.drafts.remove(&self.current);
            self.compact(wish.trim().to_owned());
            return;
        }
        let code = self.mode() == Mode::Code;
        let mut text = notes::message(&text, self.noted());
        let drafted = self.current_chat().and_then(|c| c.plan.as_ref()).is_some_and(Plan::is_draft);
        if code && self.view.planning && !drafted && !text.is_empty() && !text.starts_with("/plan ") {
            text.insert_str(0, "/plan ");
        }
        let task = text.strip_prefix("/plan").filter(|t| code && t.starts_with(char::is_whitespace)).map(str::trim_start);
        // An answer to a plan that has not started goes on with it.
        let planning = task.is_some() || drafted;
        if code && attached.iter().any(|f| f.kind == files::Kind::Video) {
            self.problem = Some("videos work only in chats".into());
            return;
        }
        self.view.planning &= !code;
        self.drafts.remove(&self.current);
        self.attached.remove(&self.current);
        self.notes.remove(&self.current);
        let editing = self.editing.take();
        if let Some(i) = editing.filter(|i| self.is_older(*i)) {
            // The answers after it would go, so this goes on in a new chat.
            let title = (i == 0 && !text.is_empty()).then(|| title(&text));
            self.branch(i, title);
        }
        let task_given = task.is_some();
        let id = match self.current_chat() {
            Some(c) => c.id.clone(),
            None => {
                let mut c = Chat::new(if text.is_empty() { &attached[0].name } else { task.unwrap_or(&text) });
                c.folder = self.project().cloned();
                c.preset = self.new_preset();
                let id = c.id.clone();
                self.chats.insert(0, c);
                self.current = Some(id.clone());
                id
            }
        };
        let request = planning.then(|| plan::request(task.unwrap_or(&text)));
        let mut message = Message::new(Role::User, text);
        let skill = if code { self.skill_call(&message.text) } else { self.with_skill(&message.text) };
        message.prompt = request.or(skill).unwrap_or_default();
        message.files = attached;
        let mut not_used = Vec::new();
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == id) else { return };
        if let Some(from) = editing.filter(|i| *i < chat.messages.len()) {
            chat.changed(from);
            let mut old: Vec<File> = chat.messages.drain(from..).flat_map(|m| m.files).collect();
            old.retain(|f| !message.files.contains(f));
            self.view.forget(from);
            not_used = old;
        }
        chat.messages.push(message);
        chat.name_after_question();
        if task_given {
            chat.plan = Some(Plan::default());
        }
        self.remove_files(not_used);
        self.touch(&id);
        self.ask(id, if planning { Part::Planning } else { Part::None });
    }

    /// The notes that go with the draft.
    fn noted(&self) -> &[Note] {
        self.notes.get(&self.current).map_or(&[], Vec::as_slice)
    }

    /// Whether there is nothing to send.
    fn has_nothing(&self) -> bool {
        self.drafts.get(&self.current).is_none_or(|d| d.trim().is_empty())
            && self.attached.get(&self.current).is_none_or(Vec::is_empty)
            && self.noted().is_empty()
    }

    /// Keeps a note instead of an earlier one on the same line. One without text goes.
    fn note(&mut self, note: Note) {
        let all = self.notes.entry(self.current.clone()).or_default();
        let at = all.iter().position(|n| n.is_at(&note));
        match (at, note.text.trim().is_empty()) {
            (Some(i), true) => drop(all.remove(i)),
            (Some(i), false) => all[i] = note,
            (None, true) => {}
            (None, false) => all.push(note),
        }
        self.view.typed = true;
        self.view.focus_input = true;
    }

    /// Keeps the text after "/remember" for every chat. Returns false when the draft is something else.
    fn remember(&mut self) -> bool {
        let draft = self.drafts.get(&self.current).map_or("", |d| d.trim());
        let Some(note) = draft.strip_prefix("/remember").filter(|n| n.starts_with(char::is_whitespace)) else { return false };
        let mut config = self.config.clone();
        config.remember(&note.split_whitespace().collect::<Vec<_>>().join(" "));
        self.said = Some((if config.memory { "remembered" } else { "kept, but the memory is off in the settings" }.into(), Instant::now()));
        self.set_config(config);
        self.drafts.remove(&self.current);
        self.view.focus_input = true;
        true
    }

    /// Whether the agent of the open session works and can get another message.
    fn can_steer(&self) -> bool {
        let working = |a: &Active| matches!(a.work, Work::Agent(_)) && !a.stopping && a.summary.is_none();
        self.adding == 0 && self.active.as_ref().is_some_and(|a| Some(&a.chat) == self.current.as_ref() && working(a))
    }

    /// Gives the draft to the agent while it works.
    fn steer(&mut self) {
        let text = self.drafts.get(&self.current).map(|d| d.trim().to_owned()).unwrap_or_default();
        let files = self.attached.get(&self.current).cloned().unwrap_or_default();
        if self.has_nothing() {
            return;
        }
        let first = text.split_whitespace().next().unwrap_or_default();
        self.problem = match first {
            "/plan" | "/compact" => Some(format!("{first} has to wait until the model is done")),
            _ if files.iter().any(|f| f.kind == files::Kind::Video) => Some("videos work only in chats".into()),
            _ => None,
        };
        if self.problem.is_some() {
            return;
        }
        self.drafts.remove(&self.current);
        self.attached.remove(&self.current);
        let text = notes::message(&text, &self.notes.remove(&self.current).unwrap_or_default());
        let mut message = Message::new(Role::User, text);
        message.prompt = self.skill_call(&message.text).unwrap_or_default();
        message.files = files;
        let Some(a) = &mut self.active else { return };
        let Work::Agent(agent) = &a.work else { return };
        let sent = if message.prompt.is_empty() { &message.text } else { &message.prompt };
        agent.steer(sent.clone(), message.files.clone());
        a.steers.push_back(message);
        self.view.follow = true;
        self.view.focus_input = true;
    }

    /// Puts messages that the model did not get back into the message box, before what is there.
    fn give_back(&mut self, id: &str, messages: VecDeque<Message>) {
        for m in messages.into_iter().rev() {
            let draft = self.drafts.entry(Some(id.to_owned())).or_default();
            *draft = if draft.is_empty() { m.text } else { format!("{}\n{draft}", m.text) };
            self.attached.entry(Some(id.to_owned())).or_default().extend(m.files);
        }
    }

    /// Whether another question came after this message.
    fn is_older(&self, i: usize) -> bool {
        self.current_chat().is_some_and(|c| c.messages.iter().skip(i + 1).any(|m| m.role == Role::User))
    }

    /// Puts a question back into the message box. Nothing changes until it is sent.
    fn edit(&mut self, i: usize) {
        let Some(chat) = self.current_chat().filter(|c| i < c.messages.len()) else { return };
        let (text, files) = (chat.messages[i].text.clone(), chat.messages[i].files.clone());
        self.drafts.insert(self.current.clone(), text);
        self.attached.insert(self.current.clone(), files);
        self.editing = Some(i);
        self.view.cursor_to_end = true;
        self.view.focus_input = true;
    }

    /// Gives up the edit and leaves the chat as it was.
    fn cancel_edit(&mut self) -> bool {
        if self.editing.is_none() {
            return false;
        }
        for f in self.attached.get(&self.current).cloned().unwrap_or_default() {
            self.detach(&f);
        }
        self.attached.remove(&self.current);
        self.drafts.remove(&self.current);
        self.editing = None;
        true
    }

    fn can_edit(&self) -> bool {
        let blank = self.drafts.get(&self.current).is_none_or(|d| d.trim().is_empty());
        // The agent keeps its own record of a session, which an edit here would not change.
        self.mode() == Mode::Chat && blank && self.editing.is_none() && !self.is_busy() && self.attached.get(&self.current).is_none_or(Vec::is_empty)
    }

    /// Prepares a file for a draft.
    fn add(&mut self, draft: Draft, source: Source) {
        self.adding += 1;
        let (folder, events) = (self.paths.files(), self.events.clone());
        std::thread::spawn(move || events.send(Event::Added(draft, files::add(source, &folder))));
    }

    /// Takes a file out of the draft. A copy that a message still uses stays.
    fn detach(&mut self, file: &File) {
        if let Some(files) = self.attached.get_mut(&self.current) {
            files.retain(|f| f != file);
        }
        self.remove_files(vec![file.clone()]);
    }

    /// Deletes the copies of these files. One that a message of any chat still has stays.
    fn remove_files(&self, mut files: Vec<File>) {
        files.retain(|f| !self.chats.iter().flat_map(|c| &c.messages).any(|m| m.files.iter().any(|x| x.copy == f.copy)));
        self.disk.remove(&files);
    }

    fn choose_model(&mut self, start: bool) {
        if std::mem::replace(&mut self.choosing, true) {
            return;
        }
        let (now, events) = (expand(self.config.model_file.trim()), self.events.clone());
        std::thread::spawn(move || {
            let mut dialog = rfd::FileDialog::new().set_title("choose a model").add_filter("models (gguf)", &["gguf"]);
            let folders = [now.parent().map(PathBuf::from), Some(expand("~/.local/share/rusting_strata/models"))];
            if let Some(f) = folders.into_iter().flatten().find(|f| f.is_absolute() && f.is_dir()) {
                dialog = dialog.set_directory(f);
            }
            events.send(Event::Model(dialog.pick_file(), start));
        });
    }

    fn choose_files(&mut self, images: bool) {
        if std::mem::replace(&mut self.choosing, true) {
            return;
        }
        let (draft, events) = (self.current.clone(), self.events.clone());
        std::thread::spawn(move || {
            let dialog = match images {
                true => rfd::FileDialog::new().set_title("add images").add_filter("images", &files::IMAGES),
                false => rfd::FileDialog::new().set_title("add files"),
            };
            let paths = dialog.pick_files().unwrap_or_default();
            events.send(Event::Chosen(draft, paths));
        });
    }

    /// Asks for the small versions of pictures that are about to be shown.
    fn load_pictures(&mut self) {
        let wanted = self.view.pictures.next(120);
        if wanted.is_empty() {
            return;
        }
        let events = self.events.clone();
        std::thread::spawn(move || {
            for (key, file, side) in wanted {
                let file = std::path::Path::new(&file);
                let image = if side == 0 { files::blurred(file) } else { files::thumbnail(file, side) };
                events.send(Event::Picture(key, image));
            }
        });
    }

    /// Reads the small versions of pictures that are in sight.
    fn load_thumbnails(&mut self) {
        for copy in std::mem::take(&mut self.view.wanted) {
            let (path, events) = (self.paths.files().join(&copy), self.events.clone());
            std::thread::spawn(move || events.send(Event::Thumbnail(copy, files::thumbnail(&path, 480))));
        }
    }

    fn can_retry(&self) -> bool {
        self.mode() == Mode::Chat && self.can_send()
    }

    /// Asks again for the last message, after its reply failed or was stopped.
    fn retry(&mut self) {
        let Some(id) = self.current.clone().filter(|_| self.can_retry()) else { return };
        let Some(chat) = self.chat_mut(&id) else { return };
        // The old answer stays, and the arrows below the new one lead back to it.
        chat.put_away();
        let asked = chat.messages.last().is_some_and(|m| m.role == Role::User);
        let from = chat.messages.len();
        self.view.forget(from);
        if asked {
            self.ask(id, Part::None);
        }
    }

    /// Shows another answer to the last question of the open chat.
    fn show_answer(&mut self, to: usize) {
        let Some(id) = self.current.clone().filter(|_| !self.is_busy()) else { return };
        let Some(i) = self.chats.iter().position(|c| c.id == id) else { return };
        self.chats[i].show_answer(to);
        self.disk.save(&self.chats[i]);
        self.view.forget(0);
        self.view.follow = true;
        self.view.focus_input = true;
    }

    fn ask(&mut self, id: String, part: Part) {
        self.view.tabs.at = None;
        self.view.follow = true;
        self.view.focus_input = true;
        self.waiting.push_back(Waiting { chat: id, compact: None, part });
        self.next();
    }

    /// Starts the first waiting request, if no reply is being written.
    fn next(&mut self) {
        if self.active.is_some() {
            return;
        }
        while let Some(w) = self.waiting.pop_front() {
            let config = self.config_for(Some(&w.chat));
            let offered = self.offered();
            let Some(chat) = self.chats.iter_mut().find(|c| c.id == w.chat) else { continue };
            if let Some(folder) = chat.folder.clone() {
                return self.start_agent(w, folder);
            }
            let mut options = options(&config, &offered, &self.snapshot, &self.paths, chat);
            // A full context is made smaller first, and the question keeps its place in the queue.
            let full = w.compact.is_none() && full(chat, self.config.auto_compact, self.snapshot.ctx);
            let wish = w.compact.clone().or(full.then(String::new));
            let summary = wish.and_then(|wish| {
                let from = coverable(chat, self.snapshot.ctx)?;
                Some((Summary { text: String::new(), from }, wish))
            });
            let (history, summary) = match summary {
                Some((summary, wish)) => {
                    let answered = chat.messages.len() - usize::from(chat.messages.last().is_some_and(|m| m.role == Role::User));
                    let mut history = chat.sent()[..answered - (chat.messages.len() - chat.sent().len())].to_vec();
                    history.push(Message::new(Role::User, SUMMARIZE.to_owned() + &wanted(&wish)));
                    options.thinking = Thinking::Off;
                    options.temperature = 0.3;
                    options.sampling = Sampling { max_tokens: LONGEST_SUMMARY, ..Default::default() };
                    (history, Some(summary))
                }
                None if w.compact.is_some() => continue,
                None => {
                    let history = chat.sent().to_vec();
                    chat.messages.push(Message::new(Role::Assistant, String::new()));
                    (history, None)
                }
            };
            self.next_id += 1;
            self.active = Some(Active {
                id: self.next_id,
                chat: w.chat.clone(),
                work: Work::Chat { _request: Request::start(self.next_id, options, history, self.events.clone()) },
                started: Instant::now(),
                times: Vec::new(),
                counted: Instant::now(),
                sent: Instant::now(),
                first: None,
                heard: Instant::now(),
                tokens: 0,
                calling: String::new(),
                used: 0,
                summary,
                turn: None,
                part: Part::None,
                stopping: false,
                questions: VecDeque::new(),
                sandboxed: HashSet::new(),
                web: Vec::new(),
                helper: None,
                tasks: VecDeque::new(),
                steers: VecDeque::new(),
            });
            if full && self.is_compacting(&w.chat) {
                self.waiting.push_front(w);
            }
            return;
        }
        self.next_task();
    }

    fn start_agent(&mut self, w: Waiting, folder: PathBuf) {
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == w.chat) else { return };
        let compact = w.compact.is_some();
        let mut turn = None;
        let task = match w.compact {
            Some(wish) => Task::Compact(wish),
            None => {
                let m = chat.messages.last().cloned().unwrap_or_default();
                // The one who judges is not the model of this session.
                let ran = if w.part == Part::Judge { String::new() } else { shell::results(&mut chat.messages) + &chat.news() };
                turn = Some(chat.messages.len() - 1);
                chat.messages.push(Message::new(Role::Assistant, String::new()));
                Task::Ask { text: if m.prompt.is_empty() { m.text } else { m.prompt } + &ran, files: m.files }
            }
        };
        let undo = turn.map(|t| self.paths.undo(&w.chat).join(t.to_string()));
        let job = self.job(folder, self.paths.session(&w.chat), task, Some(&w.chat));
        let job = match w.part {
            Part::Judge => agent::Job { helper: true, changes: true, web: false, memory: self.config.remembered(), tools: Vec::new(), ..job },
            // Nobody is there to allow the tools of extensions.
            part if part.is_task() => agent::Job { undo, alone: true, tools: Vec::new(), ..job },
            _ => agent::Job { undo, ..job },
        };
        self.next_id += 1;
        self.active = Some(Active {
            id: self.next_id,
            chat: w.chat,
            work: Work::Agent(Agent::start(self.next_id, job, self.events.clone())),
            started: Instant::now(),
            times: Vec::new(),
            counted: Instant::now(),
            sent: Instant::now(),
            first: None,
            heard: Instant::now(),
            tokens: 0,
            calling: String::new(),
            used: 0,
            summary: compact.then(|| Summary { text: String::new(), from: 0 }),
            turn,
            part: w.part,
            stopping: false,
            questions: VecDeque::new(),
            sandboxed: HashSet::new(),
            web: Vec::new(),
            helper: None,
            tasks: VecDeque::new(),
            steers: VecDeque::new(),
        });
    }

    /// A helper has no chat of its own. It gets the parameters of the one it helps, and not the instructions.
    fn job(&self, folder: PathBuf, session: PathBuf, task: Task, chat: Option<&str>) -> agent::Job {
        let of = chat.or(self.active.as_ref().map(|a| a.chat.as_str()));
        let c = &self.config_for(of);
        agent::Job {
            command: expand(&c.agent_command),
            folder,
            session,
            home: self.paths.agent(),
            skills: self.paths.folders(c).skills,
            files: self.paths.files(),
            port: c.port,
            model: self.snapshot.model.clone(),
            images: self.snapshot.images,
            ctx: self.snapshot.ctx,
            auto_compact: c.auto_compact,
            thinking: c.thinking.closest(&self.snapshot.levels),
            thinking_budget: c.thinking_budget,
            temperature: c.temperature,
            sampling: c.sampling.clone(),
            web: c.web,
            // A helper only reads.
            tools: if chat.is_some() { self.offered() } else { Vec::new() },
            memory: chat.map(|id| self.told(id)).unwrap_or_default() + &c.remembered(),
            alone: false,
            check: c.check_changes,
            helper: false,
            changes: false,
            undo: None,
            task,
        }
    }

    fn is_helper(&self, id: u64) -> bool {
        self.active.as_ref().and_then(|a| a.helper.as_ref()).is_some_and(|h| h.id == id)
    }

    /// Starts a helper for the next task, if none works.
    fn help(&mut self) {
        let Some(a) = self.active.as_mut().filter(|a| a.helper.is_none()) else { return };
        let Some(q) = a.tasks.pop_front() else { return };
        let Some(folder) = self.chats.iter().find(|c| c.id == a.chat).and_then(|c| c.folder.clone()) else { return };
        a.sent = Instant::now();
        let text = q.input["task"].as_str().unwrap_or_default().to_owned();
        let changes = q.input["changes"] == true;
        let job = self.job(folder, PathBuf::new(), Task::Ask { text, files: Vec::new() }, None);
        self.next_id += 1;
        let id = self.next_id;
        let agent = Agent::start(id, agent::Job { helper: true, changes, ..job }, self.events.clone());
        if let Some(a) = &mut self.active {
            a.helper = Some(Helper { id, agent, task: q, text: String::new(), error: None, steps: Vec::new(), found: String::new() });
        }
    }

    /// What the helper reports.
    fn helped(&mut self, u: agent::Update) {
        use agent::Update as U;
        let Some(a) = &mut self.active else { return };
        let Some(h) = &mut a.helper else { return };
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == a.chat) else { return };
        match u {
            U::Message => h.text.clear(),
            U::Paragraph if !h.text.is_empty() => h.text += "\n\n",
            U::Text(s) => h.text += &s,
            U::Written { error, .. } => h.error = error,
            U::Tool(t) if t.done => {
                if web::is_web(&t.name) {
                    h.found += &t.output;
                }
            }
            U::Tool(t) => {
                h.steps.push(view::summary_of(&t, chat.folder.as_deref()));
                let shown = chat.messages.last_mut().and_then(|m| m.tools.iter_mut().find(|t| t.id == h.task.call && !t.done));
                if let Some(t) = shown {
                    (t.output, t.lines) = (h.steps.join("\n"), h.steps.len());
                }
            }
            U::Ask(mut q) => {
                q.helper = true;
                q.known = named(chat, &q) || address(&q).is_some_and(|url| h.found.contains(url));
                a.questions.push_back(*q);
                self.decide();
            }
            U::Done(problem) => {
                let result = match problem.or(h.error.take()) {
                    Some(e) => Err(format!("the helper failed: {e}")),
                    None if h.text.trim().is_empty() => Err("the helper gave no answer".into()),
                    None => Ok(agent::answer_of_helper(&h.text)),
                };
                let question = h.task.id.clone();
                a.helper = None;
                a.questions.retain(|q| !q.helper);
                if let Work::Agent(agent) = &a.work {
                    agent.result(question, result);
                }
                self.help();
            }
            _ => {}
        }
    }

    /// What the agent reports. It writes several messages, with tools in between.
    fn work(&mut self, u: agent::Update) {
        use agent::Update as U;
        let Some(a) = &mut self.active else { return };
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == a.chat) else { return };
        let last = chat.messages.last_mut().filter(|m| m.role == Role::Assistant);
        match (u, last) {
            (U::Message, last) => {
                // The empty message at the start is already there.
                if last.is_none_or(|m| !unwritten(m)) {
                    chat.messages.push(Message::new(Role::Assistant, String::new()));
                }
                a.first = None;
                a.tokens = 0;
                a.calling.clear();
            }
            (U::Paragraph, Some(m)) if !m.text.is_empty() => m.text += "\n\n",
            (U::Calling(tool), Some(m)) => {
                if m.think_ms == 0 && !m.thinking.is_empty() {
                    m.think_ms = a.thought();
                }
                a.count(m);
                a.calling = tool;
            }
            (U::Piece, Some(m)) => a.count(m),
            (U::Thinking(s), Some(m)) => {
                a.count(m);
                m.thinking += &s;
            }
            (U::Text(s), Some(m)) => {
                a.count(m);
                if m.text.is_empty() && !m.thinking.is_empty() {
                    m.think_ms = a.thought();
                }
                m.text += &s;
            }
            (U::Written { tokens, context, cut, error }, Some(m)) => {
                // Another look does not fill the context of the session.
                let context = if a.part == Part::Judge { 0 } else { context };
                let s = a.first.unwrap_or(a.sent).elapsed().as_secs_f32();
                m.tokens = if tokens > 0 { tokens } else { a.tokens };
                m.context = context;
                m.per_second = if s > 0.0 { m.tokens as f32 / s } else { 0.0 };
                if m.think_ms == 0 && !m.thinking.is_empty() {
                    m.think_ms = ((s * 1000.0) as u64).max(1);
                }
                m.cut = cut;
                m.error = error;
                a.first = None;
                a.calling.clear();
                a.sent = Instant::now();
                self.disk.save(chat);
            }
            (U::Tool(new), Some(m)) => {
                a.sent = Instant::now();
                if new.done && a.sandboxed.remove(&new.id) && new.failed {
                    let command = m.tools.iter().find(|t| t.id == new.id).and_then(|t| t.args["command"].as_str());
                    self.failed.entry(a.chat.clone()).or_default().extend(command.map(str::to_owned));
                }
                match m.tools.iter_mut().find(|t| t.id == new.id) {
                    Some(t) => *t = Tool { args: std::mem::take(&mut t.args), denied: t.denied, ..new },
                    None => {
                        a.used += 1;
                        m.tools.push(new);
                    }
                }
            }
            (U::Output(id, output, lines), Some(m)) => {
                if let Some(t) = m.tools.iter_mut().find(|t| t.id == id && !t.done) {
                    (t.output, t.lines) = (output, lines);
                }
            }
            (U::Ask(mut q), _) => {
                q.known = named(chat, &q);
                a.questions.push_back(*q);
                self.decide();
            }
            (U::Steered, _) => {
                if let Some(m) = a.steers.pop_front() {
                    chat.messages.push(m);
                    chat.messages.push(Message::new(Role::Assistant, String::new()));
                    a.sent = Instant::now();
                    self.disk.save(chat);
                }
            }
            (U::Compacting, _) => a.summary = Some(Summary { text: String::new(), from: 0 }),
            (U::Compacted(result), last) => {
                a.summary = None;
                // Now the model reads the summary.
                a.sent = Instant::now();
                match result {
                    Ok((summary, context)) => {
                        let started = usize::from(last.is_some_and(|m| unwritten(m)));
                        let from = chat.messages.len() - started;
                        chat.compact = Some(Compact { summary, from, seen: from, context });
                        self.disk.save(chat);
                    }
                    Err(_) if a.stopping => {}
                    Err(e) => self.problem = Some(format!("compacting failed: {e}")),
                }
            }
            (U::Done(problem), _) => self.settled(problem),
            _ => {}
        }
    }

    /// The agent has ended.
    fn settled(&mut self, problem: Option<String>) {
        let Some(mut a) = self.active.take() else { return };
        let steers = std::mem::take(&mut a.steers);
        let Some(chat) = self.chat_mut(&a.chat) else { return self.next() };
        let mut changed = None;
        if let Some(turn) = a.turn {
            note_changes(chat, turn);
            let files = chat.messages.last().and_then(|m| m.changed.as_ref()).map(|c| c.files.clone());
            changed = chat.folder.clone().zip(files).map(|(folder, files)| (turn, folder, files));
        }
        let mut lost = None;
        if let Some(m) = chat.messages.last_mut().filter(|m| m.role == Role::Assistant) {
            end_tools(m);
            m.stopped |= a.stopping;
            if a.turn.is_some() {
                m.times = a.spent();
            }
            if a.stopping {
                m.error = None;
            } else {
                m.error = problem.or(m.error.take());
            }
        } else {
            // It only made a summary.
            lost = problem;
        }
        if let Some((turn, folder, files)) = changed {
            let (id, dir, events) = (a.chat.clone(), self.paths.undo(&a.chat).join(turn.to_string()), self.events.clone());
            std::thread::spawn(move || {
                let lines = files.iter().map(|f| undo::count(&dir, &folder.join(f))).collect();
                events.send(Event::Counted(id, turn, lines));
            });
        }
        let task = a.part.is_task();
        if !task {
            self.mark(&a.chat);
        }
        self.touch(&a.chat);
        self.check_git();
        if lost.is_some() {
            self.problem = lost;
        }
        let well = self.chat_mut(&a.chat).and_then(|c| c.messages.last()).is_some_and(|m| m.error.is_none() && !m.stopped);
        if well && a.part == Part::None && !steers.is_empty() {
            // The model was done before it could read this, so it is the next question.
            let all = steers.into_iter().reduce(|mut all, m| {
                all.text = format!("{}\n\n{}", all.text, m.text);
                all.prompt.clear();
                all.files.extend(m.files);
                all
            });
            if let Some(chat) = self.chat_mut(&a.chat) {
                chat.messages.extend(all);
            }
            self.touch(&a.chat);
            self.waiting.push_front(Waiting { chat: a.chat.clone(), compact: None, part: Part::None });
        } else {
            self.give_back(&a.chat, steers);
            if !task && !self.go_on(&a) {
                self.tell(&a);
            }
            self.worked(&a);
        }
        self.next();
    }

    /// Whether changes of the agent in the open session can be undone, or done again.
    fn can_undo(&self, redo: bool) -> bool {
        let Some(chat) = self.current_chat() else { return false };
        !self.undoing && !self.is_active(&chat.id) && !self.is_waiting(&chat.id) && !self.is_prepared(&chat.id) && chat.changed_last(redo).is_some()
    }

    /// Takes back what the agent changed in its last turn, or brings that back.
    fn undo(&mut self, redo: bool, force: bool) {
        self.view.focus_input = true;
        self.view.replaces = None;
        if !self.can_undo(redo) {
            return;
        }
        let Some(chat) = self.current_chat() else { return };
        let Some(turn) = chat.changed_last(redo).and_then(|i| chat.messages[i].changed.as_ref()).map(|c| c.turn) else { return };
        let (id, dir, events) = (chat.id.clone(), self.paths.undo(&chat.id).join(turn.to_string()), self.events.clone());
        self.undoing = true;
        std::thread::spawn(move || events.send(Event::Undone(id, turn, undo::swap(&dir, redo, force))));
    }

    fn undone(&mut self, id: &str, turn: usize, result: Result<undo::Outcome, String>) {
        self.undoing = false;
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == id) else { return };
        match result {
            Ok(undo::Outcome::Done) => {
                if let Some(c) = chat.messages.iter_mut().filter_map(|m| m.changed.as_mut()).find(|c| c.turn == turn) {
                    c.undone = !c.undone;
                    c.news = !c.news;
                }
                self.disk.save(chat);
                self.check_git();
                self.check_again(id);
            }
            Ok(undo::Outcome::Changed(_)) if self.current.as_deref() != Some(id) => {}
            Ok(undo::Outcome::Changed(files)) => {
                let folder = chat.folder.clone().unwrap_or_default();
                let short = |p: &PathBuf| p.strip_prefix(&folder).unwrap_or(p).display().to_string();
                self.view.replaces = Some((turn, files.iter().map(short).collect()));
            }
            Err(e) => self.problem = Some(e),
        }
    }

    /// Reads the plan the model has made, or gives it the next step. Returns true when it goes on.
    fn go_on(&mut self, a: &Active) -> bool {
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == a.chat) else { return false };
        let asked = chat.messages.iter().rposition(|m| m.role == Role::User).unwrap_or(0);
        let Some(last) = chat.messages.last().filter(|m| m.role == Role::Assistant) else { return false };
        let failed = a.stopping || last.error.is_some() || last.cut;
        let denied = chat.messages[asked..].iter().flat_map(|m| &m.tools).any(|t| t.denied);
        let text = last.text.clone();
        let Some(plan) = &mut chat.plan else { return false };
        match (a.part, plan.done) {
            (Part::Planning, None) => {
                // A question instead of a plan leaves the one before.
                let steps = plan::steps(&text);
                if !failed && !steps.is_empty() {
                    plan.steps = steps;
                }
            }
            (Part::Step, Some(_)) if failed || denied || plan::is_stuck(&text) => {}
            (Part::Step, Some(n)) if n < plan.steps.len() => {
                plan.done = Some(n + 1);
                self.next_step(&a.chat);
                return true;
            }
            (Part::Step, Some(_)) => chat.plan = None,
            _ => return false,
        }
        self.disk.save(chat);
        false
    }

    /// Asks the model for the next step of the plan that the user has started.
    fn next_step(&mut self, id: &str) {
        let Some(chat) = self.chat_mut(id) else { return };
        let Some((text, prompt)) = chat.plan.as_ref().and_then(Plan::next) else { return };
        let mut message = Message::new(Role::User, text);
        message.prompt = prompt;
        chat.messages.push(message);
        self.touch(id);
        self.waiting.push_back(Waiting { chat: id.to_owned(), compact: None, part: Part::Step });
        if self.current.as_deref() == Some(id) {
            self.view.follow = true;
        }
    }

    /// Starts the plan of the open session, or goes on with it.
    fn start_plan(&mut self, skip: bool) {
        if !self.can_send() {
            return;
        }
        let Some(id) = self.current.clone() else { return };
        let Some(plan) = self.chat_mut(&id).and_then(|c| c.plan.as_mut()) else { return };
        if plan.is_draft() {
            plan.steps.iter_mut().for_each(|s| *s = s.trim().to_owned());
            plan.steps.retain(|s| !s.is_empty());
            if plan.steps.is_empty() {
                return;
            }
        }
        let done = plan.done.unwrap_or(0) + usize::from(skip);
        if done > plan.steps.len() {
            return self.drop_plan();
        }
        plan.done = Some(done);
        self.view.focus_input = true;
        self.next_step(&id);
        self.next();
    }

    fn drop_plan(&mut self) {
        let Some(id) = self.current.clone() else { return };
        if let Some(chat) = self.chats.iter_mut().find(|c| c.id == id) {
            chat.plan = None;
            self.disk.save(chat);
        }
        self.view.focus_input = true;
    }

    /// Remembers that this chat has a new reply, unless the user sees it.
    fn mark(&mut self, id: &str) {
        let open = self.current.as_deref() == Some(id) && self.page_open().is_none();
        if let Some(c) = self.chat_mut(id) {
            c.unread = !open && c.messages.last().is_some_and(|m| m.role == Role::Assistant && !m.stopped);
        }
    }

    /// Tells the desktop that a long reply is ready, when the window is not in use.
    fn tell(&self, a: &Active) {
        if self.focused || !self.config.notify || a.stopping || a.started.elapsed() < LONG {
            return;
        }
        let title = self.chats.iter().find(|c| c.id == a.chat).map(|c| c.title.clone()).unwrap_or_default();
        announce("the reply is ready", title);
    }

    /// The first open question of the open session.
    fn question(&self) -> Option<&Question> {
        self.active.as_ref().filter(|a| Some(&a.chat) == self.current.as_ref()).and_then(|a| a.questions.front())
    }

    fn is_asking(&self, id: &str) -> bool {
        self.active.as_ref().is_some_and(|a| a.chat == id && !a.questions.is_empty())
    }

    /// Answers what the user has allowed already, and what the rules allow. The rest waits.
    fn decide(&mut self) {
        while let Some(a) = &mut self.active {
            if a.stopping {
                a.questions.clear();
            }
            let Some(q) = a.questions.front() else { return };
            if a.part.is_task() && q.tool == agent::ASK {
                self.tell_model(None);
                continue;
            }
            let (allowed, failed) = (self.allowed.get(&a.chat), self.failed.get(&a.chat));
            let known = q.scope().is_some_and(|s| allowed.is_some_and(|all| all.contains(&s)));
            let again = q.input["command"].as_str().is_some_and(|c| failed.is_some_and(|all| all.contains(c)));
            let changes = matches!(q.tool.as_str(), "bash" | "edit" | "write");
            let answer = match &a.work {
                // A helper has no such tools, so this cannot be meant well.
                _ if q.helper && (changes || [agent::HELPER, agent::ASK].contains(&q.tool.as_str())) => Some(Answer::Deny),
                // Only the user can answer this, also with full access.
                _ if q.tool == agent::ASK => None,
                // It can only read, and asks by itself for everything else.
                _ if q.tool == agent::HELPER => Some(Answer::Allow),
                _ if matches!(a.part, Part::Planning | Part::Goal) && changes => Some(Answer::Plan),
                _ if a.part == Part::Judge && changes => Some(Answer::Deny),
                _ if a.part.is_task() => Some(rules::alone(q, &self.config, self.view.sandbox)),
                _ if known => Some(Answer::Allow),
                Work::Agent(_) => rules::answer(q, &self.config, self.view.sandbox, again),
                // It reaches nothing, so there is nothing to ask.
                Work::Chat { .. } if q.tool == CMD => Some(Answer::Allow),
                // In a chat the switch is the permission, but not for addresses out of nowhere.
                Work::Chat { .. } => rules::online(q, Access::Auto),
            };
            let Some(answer) = answer else { break };
            if let Some(q) = a.questions.pop_front() {
                self.give(q, answer);
            }
        }
        if let Some(a) = self.active.as_ref().filter(|_| !self.focused && self.config.notify) {
            let title = self.chats.iter().find(|c| c.id == a.chat).map(|c| c.title.clone()).unwrap_or_default();
            let asks = a.questions.front().is_some_and(|q| q.tool == agent::ASK);
            announce(if asks { "the model has a question" } else { "huli asks for your permission" }, title);
        }
    }

    /// Passes an answer on. A search or a page is fetched here, and nowhere else.
    fn give(&mut self, q: Question, answer: Answer) {
        let Some(a) = &mut self.active else { return };
        if q.tool == agent::HELPER && answer != Answer::Deny {
            a.tasks.push_back(q);
            return self.help();
        }
        let helper = a.helper.as_ref().filter(|_| q.helper);
        if q.helper && helper.is_none() {
            return;
        }
        if web::is_web(&q.tool) && answer != Answer::Deny {
            if !self.config.web {
                let off = Err("the user has switched the web off".into());
                return match helper {
                    Some(h) => h.agent.result(q.id, off),
                    None => self.brought(&q.id, off),
                };
            }
            a.sent = Instant::now();
            a.web.push(web::start(helper.map_or(a.id, |h| h.id), q.id, &q.tool, &q.input, &self.config.search_address, self.events.clone()));
            return;
        }
        if q.tool == CMD && answer != Answer::Deny {
            a.sent = Instant::now();
            let tables = self.chats.iter().find(|c| c.id == a.chat).map(|c| tables(c, &self.paths.files())).unwrap_or_default();
            a.web.push(cmd::start(a.id, q.id, &q.input, tables, self.events.clone()));
            return;
        }
        if !agent::is_own(&q.tool) && answer != Answer::Deny {
            a.sent = Instant::now();
            return self.call_tool(&q);
        }
        if answer == Answer::Sandbox {
            a.sandboxed.insert(q.call.clone());
        }
        match &a.work {
            Work::Agent(agent) => helper.map_or(agent, |h| &h.agent).answer(q.id, answer),
            Work::Chat { .. } => self.brought(&q.id, Err("The user denied this. Go on without it.".into())),
        }
    }

    /// The model of a chat wants to use tools. The reply goes on when all of them are done.
    fn use_tools(&mut self) {
        self.tally();
        let offered = self.offered();
        let Some(a) = &mut self.active else { return };
        let Some(chat) = self.chats.iter().find(|c| c.id == a.chat) else { return };
        a.first = None;
        a.web.clear();
        let asked = chat.messages.iter().rposition(|m| m.role == Role::User).unwrap_or(0);
        let uses = |of: fn(&str) -> bool| chat.messages[asked..].iter().flat_map(|m| &m.tools).filter(|t| of(&t.name)).count();
        let (searches, uses) = (uses(web::is_web), uses(|_| true));
        let cmd = self.config.cmd;
        let full = room(chat, self.snapshot.ctx).is_some_and(|r| r < LEAST_ROOM);
        let mut refused = Vec::new();
        for t in chat.messages.last().into_iter().flat_map(|m| &m.tools) {
            let mut q = Question::online(t);
            q.known = named(chat, &q);
            match () {
                _ if t.name == CMD && cmd && !full && uses <= MOST_USES => a.questions.push_back(q),
                _ if !web::is_web(&t.name) && (t.name != CMD || !cmd) && offered.iter().all(|o| o.name != t.name) => refused.push((q.id, "there is no such tool")),
                _ if full => refused.push((q.id, NO_ROOM)),
                _ if uses > MOST_USES || web::is_web(&t.name) && searches > MOST_SEARCHES => refused.push((q.id, ENOUGH)),
                _ => a.questions.push_back(q),
            }
        }
        for (id, why) in refused {
            self.brought(&id, Err(why.into()));
        }
        self.decide();
    }

    /// A tool of Huli or an extension is done.
    fn brought(&mut self, id: &str, result: Result<String, String>) {
        let config = self.config_for(self.active.as_ref().map(|a| a.chat.as_str()));
        let offered = self.offered();
        let Some(a) = &mut self.active else { return };
        if let Work::Agent(agent) = &a.work {
            return agent.result(id.to_owned(), result);
        }
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == a.chat) else { return };
        let space = room(chat, self.snapshot.ctx);
        let Some(m) = chat.messages.last_mut() else { return };
        let Some(t) = m.tools.iter_mut().find(|t| t.id == id && !t.done) else { return };
        (t.done, t.failed) = (true, result.is_err());
        t.output = result.unwrap_or_else(|e| e);
        if let Some(room) = space {
            // In numbers and many languages, a token is about two letters.
            t.output = agent::cut_to(std::mem::take(&mut t.output), (room * 2).max(400) as usize, false);
        }
        t.lines = t.output.lines().count();
        if !m.tools.iter().all(|t| t.done) {
            return;
        }
        // Back to the model with what they brought.
        self.disk.save(chat);
        let mut options = options(&config, &offered, &self.snapshot, &self.paths, chat);
        // A model that goes on asking for tools would never answer.
        let refused = chat.messages.iter().rev().take(3).filter(|m| !m.tools.is_empty() && m.tools.iter().all(|t| t.output.starts_with(NOT_DONE)));
        if refused.count() == 3 {
            options.tools.clear();
        }
        let history = chat.sent().to_vec();
        chat.messages.push(Message::new(Role::Assistant, String::new()));
        a.work = Work::Chat { _request: Request::start(a.id, options, history, self.events.clone()) };
        (a.sent, a.first, a.tokens) = (Instant::now(), None, 0);
    }

    /// Whether the question is about a command that failed in the sandbox.
    fn failed_before(&self, q: &Question) -> bool {
        let failed = self.active.as_ref().and_then(|a| self.failed.get(&a.chat));
        q.input["command"].as_str().is_some_and(|c| failed.is_some_and(|all| all.contains(c)))
    }

    fn set_web(&mut self, on: bool) {
        let mut config = self.config.clone();
        config.web = on;
        self.set_config(config);
        self.view.focus_input = true;
    }

    fn set_cmd(&mut self, on: bool) {
        if on && !cmd::is_here(self.view.sandbox) {
            self.problem = Some("this needs bubblewrap on this computer".into());
            return;
        }
        let mut config = self.config.clone();
        config.cmd = on;
        self.set_config(config);
        self.view.focus_input = true;
    }

    fn set_access(&mut self, access: Access) {
        let mut config = self.config.clone();
        config.access = access;
        self.set_config(config);
        self.view.focus_input = true;
    }

    /// Answers the question with this number, if it is still open.
    fn answer(&mut self, id: &str, choice: Choice) {
        let Some(a) = &mut self.active else { return };
        let Some(q) = a.questions.pop_front_if(|q| q.id == id) else { return };
        if choice == Choice::Session
            && let Some(scope) = q.scope()
        {
            self.allowed.entry(a.chat.clone()).or_default().insert(scope);
        }
        a.sent = Instant::now();
        if choice == Choice::Deny
            && !q.helper
            && let Some(m) = self.chats.iter_mut().find(|c| c.id == a.chat).and_then(|c| c.messages.last_mut())
        {
            m.tools.iter_mut().filter(|t| t.id == q.call).for_each(|t| t.denied = true);
        }
        self.give(q, if choice == Choice::Deny { Answer::Deny } else { Answer::Allow });
        self.view.focus_input = true;
        self.decide();
    }

    /// Answers a question of the model with what is in the message box.
    fn write_answer(&mut self) {
        let draft = self.drafts.get(&self.current).map_or("", |d| d.trim());
        // Only a number stands for that choice.
        let choices = self.question().map(Question::choices).unwrap_or_default();
        let choice = draft.parse::<usize>().ok().and_then(|n| choices.get(n.checked_sub(1)?)).copied();
        let text = notes::message(choice.unwrap_or(draft), self.noted());
        if !text.is_empty() {
            self.drafts.remove(&self.current);
            self.notes.remove(&self.current);
            self.tell_model(Some(text));
        }
    }

    /// Gives the model the answer to its question. Without one it has to decide.
    fn tell_model(&mut self, text: Option<String>) {
        let Some(a) = &mut self.active else { return };
        let Some(q) = a.questions.pop_front_if(|q| q.tool == agent::ASK) else { return };
        a.sent = Instant::now();
        if let Work::Agent(agent) = &a.work {
            agent.result(q.id, Ok(text.unwrap_or_else(|| agent::SKIPPED.into())));
        }
        self.view.focus_input = true;
        self.decide();
    }

    /// Lets the model summarize the older messages of the open chat, to make room.
    fn compact(&mut self, wish: String) {
        if !self.can_compact() {
            self.problem = Some("there is nothing to compact yet".into());
            return;
        }
        let Some(chat) = self.current.clone().filter(|_| self.can_send()) else { return };
        self.view.follow = true;
        self.waiting.push_back(Waiting { chat, compact: Some(wish), part: Part::None });
        self.next();
    }

    fn can_compact(&self) -> bool {
        self.current_chat().is_some_and(|c| match c.folder {
            Some(_) => c.messages.iter().any(|m| m.tokens > 0),
            None => coverable(c, self.snapshot.ctx).is_some(),
        })
    }

    fn compacting(&mut self, u: Update) {
        let Some(a) = &mut self.active else { return };
        let Some(s) = &mut a.summary else { return };
        let failed = match u {
            Update::Text(t) => {
                s.text += &t;
                a.tokens += 1;
                return;
            }
            Update::Thinking(_) | Update::Calling(_) | Update::Tools(_) => return,
            Update::Failed(e) => Some(e),
            Update::Done(_) if s.text.trim().is_empty() => Some("the summary is empty".into()),
            Update::Done(_) => None,
        };
        let (id, from, summary) = (a.chat.clone(), s.from, s.text.trim().to_owned());
        self.active = None;
        if let Some(e) = failed {
            self.problem = Some(format!("compacting failed: {e}"));
            // Ask without a summary then, instead of trying again and again.
            if let Some(i) = self.waiting.iter().position(|w| w.chat == id)
                && let Some(m) = self.chat_mut(&id).and_then(|c| c.messages.pop())
            {
                self.waiting.remove(i);
                let draft = self.drafts.entry(Some(id.clone())).or_default();
                *draft = if draft.is_empty() { m.text } else { format!("{}\n{draft}", m.text) };
                self.attached.entry(Some(id.clone())).or_default().extend(m.files);
                self.touch(&id);
            }
        } else if let Some(i) = self.chats.iter().position(|c| c.id == id) {
            let config = self.config_for(Some(&id));
            let instructions = config.system_prompt.len() + config.remembered().len();
            let c = &mut self.chats[i];
            let kept: u64 = c.messages[from..].iter().map(Message::estimate).sum();
            let context = (instructions + summary.len()) as u64 / 4 + kept;
            let seen = c.messages.len();
            c.compact = Some(Compact { summary, from, seen, context });
            self.disk.save(c);
            self.view.follow = true;
        }
        self.next();
    }

    fn reply(&mut self, u: Update) {
        if self.active.as_ref().is_some_and(|a| a.summary.is_some()) {
            return self.compacting(u);
        }
        let Some(a) = &mut self.active else { return };
        let Some(m) = self.chats.iter_mut().find(|c| c.id == a.chat).and_then(|c| c.messages.last_mut()) else { return };
        if matches!(u, Update::Text(_) | Update::Thinking(_)) {
            a.count(m);
        }
        match u {
            Update::Thinking(s) => m.thinking += &s,
            Update::Text(s) => {
                if m.text.is_empty() && !m.thinking.is_empty() {
                    m.think_ms = a.thought();
                }
                m.text += &s;
            }
            Update::Calling(tool) => {
                if m.think_ms == 0 && !m.thinking.is_empty() {
                    m.think_ms = a.thought();
                }
                a.count(m);
                a.calling = tool;
            }
            Update::Tools(tools) => {
                a.calling.clear();
                a.used += tools.len();
                if m.think_ms == 0 && !m.thinking.is_empty() {
                    m.think_ms = a.thought();
                }
                m.tools = tools;
            }
            Update::Done(s) => {
                m.tokens = s.tokens;
                m.context = s.context;
                m.per_second = s.per_second;
                m.cut = s.cut;
                if m.tools.iter().any(|t| !t.done) {
                    return self.use_tools();
                }
                self.finish();
            }
            Update::Failed(e) => {
                m.error = Some(e);
                self.finish();
            }
        }
    }

    /// Fills in the numbers of the message that was just written.
    fn tally(&mut self) {
        let Some(a) = &self.active else { return };
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == a.chat) else { return };
        let ended = chat.context();
        if let Some((m, earlier)) = chat.messages.split_last_mut() {
            if m.tokens == 0 {
                m.tokens = a.tokens;
            }
            if m.context == 0 && m.tokens > 0 {
                // The server reports this only at the end, so estimate it here.
                m.context = ended.0 + earlier.last().map_or(0, Message::estimate) + m.tokens;
            }
            if let Some(first) = a.first {
                let s = first.elapsed().as_secs_f32();
                if m.per_second == 0.0 && s > 0.0 {
                    m.per_second = a.tokens as f32 / s;
                }
                if m.think_ms == 0 && !m.thinking.is_empty() {
                    m.think_ms = ((s * 1000.0) as u64).max(1);
                }
            }
        }
    }

    /// Adds the time since the last call to what happens in the running reply.
    fn count_time(&mut self) {
        let Some(a) = &self.active else { return };
        let what = self.phase(a);
        let Some(a) = &mut self.active else { return };
        let time = a.counted.elapsed();
        a.counted += time;
        match a.times.iter_mut().find(|(name, _)| *name == what) {
            Some((_, sum)) => *sum += time,
            None => a.times.push((what, time)),
        }
    }

    /// What the running reply spends its time on.
    fn phase(&self, a: &Active) -> &'static str {
        let m = self.chats.iter().find(|c| c.id == a.chat).and_then(|c| c.messages.last());
        let state = self.snapshot.state;
        match m {
            _ if !a.questions.is_empty() => "waiting for you",
            _ if self.reloading || a.first.is_none() && matches!(state, State::Loading | State::Unloaded) => "loading the model",
            _ if a.summary.is_some() => "summarizing",
            _ if a.helper.is_some() => "helpers",
            Some(m) if m.tools.iter().any(|t| !t.done) => "tools",
            Some(m) if a.first.is_some() && a.calling.is_empty() && m.text.is_empty() && !a.is_silent() => "thinking",
            _ if a.first.is_some() => "writing",
            _ => "reading",
        }
    }

    /// The running reply ended, whatever the reason.
    fn finish(&mut self) {
        self.tally();
        let Some(a) = self.active.take() else { return };
        if let Some(m) = self.chat_mut(&a.chat).and_then(|c| c.messages.last_mut()) {
            end_tools(m);
            if m.role == Role::Assistant && a.summary.is_none() {
                m.times = a.spent();
            }
        }
        self.mark(&a.chat);
        self.touch(&a.chat);
        self.tell(&a);
        self.next();
    }

    /// Stops the reply of the open chat, or takes its message back from the queue.
    fn stop(&mut self) {
        let Some(id) = self.current.clone() else { return };
        self.view.focus_input = true;
        if let Some(shell) = self.shells.get_mut(&id) {
            return shell.stop();
        }
        if self.stop_preparing(&id) {
            return;
        }
        if let Some(a) = &mut self.active
            && a.chat == id
            && let Work::Agent(agent) = &a.work
        {
            agent.stop();
            a.stopping = true;
            a.questions.clear();
            a.web.clear();
            a.tasks.clear();
            a.helper = None;
            let steers = std::mem::take(&mut a.steers);
            self.give_back(&id, steers);
            return;
        }
        if self.is_compacting(&id) {
            // A question that waited for it goes back into the message box below.
            self.active = None;
        }
        if self.is_active(&id) {
            if let Some(m) = self.chat_mut(&id).and_then(|c| c.messages.last_mut()) {
                m.stopped = true;
            }
            self.finish();
        } else if self.is_waiting(&id) {
            let question = self.waiting.iter().any(|w| w.chat == id && w.compact.is_none());
            self.waiting.retain(|w| w.chat != id);
            if !question {
                return;
            }
            let Some(chat) = self.chat_mut(&id) else { return };
            if let (at, 2..) = chat.answers() {
                // It was asked again. The answer from before comes back.
                chat.show_answer(at - 1);
                self.touch(&id);
                return self.next();
            }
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
            self.attached.entry(self.current.clone()).or_default().extend(m.files);
        }
        self.next();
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

    /// Keeps a chat at the top of the list, or not any more.
    fn pin(&mut self, id: &str) {
        if let Some(c) = self.chats.iter_mut().find(|c| c.id == id) {
            c.pinned = !c.pinned;
            self.disk.save(c);
        }
    }

    /// Opens a new chat with this many messages of the open one, which stays as it is.
    fn branch(&mut self, count: usize, title: Option<String>) {
        let Some(mut new) = self.current_chat().map(|c| c.branch(count)) else { return };
        new.title = title.unwrap_or(new.title);
        let id = new.id.clone();
        self.disk.save(&new);
        self.chats.insert(0, new);
        self.open(Some(id));
        self.view.follow = true;
        self.view.focus_input = true;
    }

    fn delete(&mut self, id: &str) {
        if self.is_keeping(id) {
            return;
        }
        self.delete_copy(id);
        self.waiting.retain(|w| w.chat != id);
        self.allowed.remove(id);
        self.failed.remove(id);
        self.shells.remove(id);
        let draft = Some(id.to_owned());
        let mut files = self.attached.remove(&draft).unwrap_or_default();
        if let Some(i) = self.chats.iter().position(|c| c.id == id) {
            files.extend(self.chats.remove(i).messages.into_iter().flat_map(|m| m.files));
        }
        if let Some(a) = self.active.as_mut().filter(|a| a.chat == id) {
            files.extend(a.steers.drain(..).flat_map(|m| m.files));
        }
        self.disk.delete(id);
        self.remove_files(files);
        self.drafts.remove(&draft);
        self.notes.remove(&draft);
        if self.current.as_deref() == Some(id) {
            let task = self.view.tasks;
            self.open(None);
            self.view.tasks = task;
        }
        if self.other.as_deref() == Some(id) {
            self.other = (self.mode() == Mode::Chat).then(String::new);
        }
        if self.is_active(id) {
            if let Some(Active { id: number, work: Work::Agent(_), .. }) = self.active.take() {
                self.deleted.insert(number, id.to_owned());
            }
            self.next();
        }
    }

    fn open(&mut self, id: Option<String>) {
        self.leave_settings();
        self.leave_tasks();
        self.cancel_edit();
        self.current = id.or(self.blank());
        self.view.opened();
        self.check_git();
    }

    /// Starts the server. The first time, it asks for the model.
    fn start_server(&mut self) {
        if self.server.is_none() && !self.snapshot.online() {
            self.problem = None;
            if process::takes_model(&self.config) && self.config.model_file.trim().is_empty() {
                return self.choose_model(true);
            }
            self.server = Some(process::Server::start(
                process::Start::new(&self.config),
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
            self.restart = false;
        }
    }

    /// Whether another program can take the place of the server now.
    fn can_switch(&self) -> bool {
        let free = self.active.is_none() && !self.stopping;
        free && (self.server.is_some() || !self.snapshot.online())
    }

    /// Starts this program as the server, and first stops the one that Huli started before.
    fn switch_server(&mut self, program: &str) {
        if !self.can_switch() {
            return;
        }
        let mut config = self.config.clone();
        process::choose(&mut config, program);
        if let Some(c) = &mut self.view.settings {
            process::choose(c, program);
        }
        self.set_config(config);
        self.stop_server();
        self.restart = self.stopping;
        self.start_server();
    }

    fn unload(&mut self) {
        self.unloading = true;
        server::unload(self.config.port, self.events.clone());
    }

    fn own_folder(&self, own: Own) -> PathBuf {
        let all = self.paths.folders(&self.config);
        if own == Own::Skills { all.skills[0].clone() } else { all.presets }
    }

    /// Shows a folder for skills or presets in the file manager, and makes it first if there is none.
    fn open_own(&self, folder: PathBuf) {
        let events = self.events.clone();
        std::thread::spawn(move || {
            let opened = std::fs::create_dir_all(&folder).and_then(|()| Command::new("xdg-open").arg(&folder).status());
            if !opened.is_ok_and(|s| s.success()) {
                events.send(Event::Problem(format!("cannot open the folder {}", folder.display())));
            }
        });
    }

    /// What the running server was started with. Empty until that is known.
    fn arguments(&mut self) -> &[(String, String)] {
        if self.arguments.is_none() && self.snapshot.online() {
            self.arguments = Some(Vec::new());
            let (port, events) = (self.config.port, self.events.clone());
            std::thread::spawn(move || events.send(Event::Arguments(process::arguments(port))));
        }
        self.arguments.as_deref().unwrap_or_default()
    }

    /// Changes how many tokens the model guesses ahead. This loads it again.
    fn set_mtp(&mut self, drafts: u64) {
        self.reloading = true;
        server::set_mtp(self.config.port, self.snapshot.model_id.clone(), drafts, self.events.clone());
    }

    fn set_config(&mut self, config: Config) {
        if config.port != self.config.port {
            self.poller = Poller::start(config.port, self.events.clone());
            self.interval = Duration::ZERO;
            self.snapshot = Snapshot::default();
        }
        self.config = config;
        self.disk.save_config(&self.config);
        // More may be allowed now.
        self.decide();
    }

    /// Tokens the model has written into this message.
    fn written(&self, a: &Active) -> u64 {
        // The server knows better: a piece can be several tokens. Its last answer may still be
        // about the message before.
        let fresh = a.first.is_some_and(|f| f.elapsed() > Duration::from_secs(1));
        if fresh { a.tokens.max(self.snapshot.written) } else { a.tokens }
    }

    /// Tokens per second in the message that is being written.
    fn speed(&self, a: &Active) -> Option<f32> {
        let s = a.first?.elapsed().as_secs_f32();
        (s > 0.3).then(|| self.written(a) as f32 / s)
    }

    /// Thinking tokens at most, when that is known.
    fn budget(&mut self) -> Option<u64> {
        let most = match self.config_for(self.current.as_deref()).thinking_budget {
            0 => self.arguments().iter().find(|(name, _)| name == "thinking-budget")?.1.parse().ok()?,
            own => own.into(),
        };
        (most > 0).then_some(most)
    }

    /// What happens in the open chat now. Nothing while it waits for the user.
    /// About how much of its text the model has read, and how many seconds are left. Not every model
    /// server says it, so this goes by the size of the text and the speed of an earlier request.
    fn guess(&self, a: &Active) -> Option<(u64, u64, u64)> {
        let speed = self.snapshot.usual_speed?;
        let chat = self.current_chat()?;
        let known = match chat.folder.is_some() {
            // Every session starts with about the same instructions.
            true => self.chats.iter().filter(|c| c.folder.is_some()).find_map(usage::instructions),
            false => Some(self.instructions()),
        };
        let all = usage::unread(chat, known)?;
        let read = (a.sent.elapsed().as_secs_f64() * speed as f64) as u64;
        // A few tokens are read at once.
        (all >= 200).then(|| (read, all, all.saturating_sub(read) / speed))
    }

    /// About how many tokens the instructions of the open chat have.
    fn instructions(&self) -> u64 {
        let c = self.config_for(self.current.as_deref());
        (c.system_prompt.chars().count() + c.remembered().chars().count()) as u64 / 4
    }

    fn progress(&mut self) -> Option<Progress> {
        let mine = |a: &&Active| Some(&a.chat) == self.current.as_ref() && a.questions.is_empty();
        self.active.as_ref().filter(mine)?;
        let budget = self.budget();
        let a = self.active.as_ref()?;
        let s = &self.snapshot;
        let m = self.current_chat()?.messages.last()?;
        let (mut facts, mut part) = (Vec::new(), None);
        let tool = m.tools.iter().find(|t| !t.done);
        let reads = s.state == State::Reading && a.first.is_none();
        let writes = s.state == State::Generating && a.first.is_none();
        let what = match tool {
            _ if a.stopping => "stopping".into(),
            _ if self.reloading || matches!(s.state, State::Loading | State::Unloaded) => "loading the model".into(),
            _ if a.summary.is_some() => "summarizing the older messages".into(),
            _ if a.helper.is_some() && reads => "the helper reads".into(),
            _ if a.helper.is_some() && writes => "the helper thinks or writes".into(),
            _ if a.helper.is_some() => "the helper works".into(),
            Some(t) => format!("running {}", view::name_of(t)),
            _ if a.first.is_some() => match a.calling.as_str() {
                "" if m.text.is_empty() && !a.is_silent() => "thinking".into(),
                "" => "writing".into(),
                "write" => "writing a file".into(),
                "edit" => "writing a change".into(),
                "bash" | CMD => "writing a command".into(),
                agent::ASK => "writing a question".into(),
                // Of an extension, or of the web.
                name if matches!(a.work, Work::Chat { .. }) && !web::is_web(name) => format!("writing for {name}"),
                name => format!("asking for {name}"),
            },
            _ if writes && a.sent.elapsed() >= Duration::from_secs(2) => match a.work {
                Work::Chat { .. } => "waiting: the server is answering another program".into(),
                Work::Agent(_) => "waiting for the model".into(),
            },
            _ => "reading".into(),
        };
        if a.stopping {
        } else if reads && s.reading.1 > 0 {
            let (read, all) = s.reading;
            facts.push(format!("{} of {} tokens", view::count(read), view::count(all)));
            facts.extend(all.saturating_sub(read).checked_div(s.reading_speed).map(view::left));
            part = Some(read as f32 / all as f32);
        } else if let Some((read, all, left)) = self.guess(a).filter(|_| what == "reading" && s.state == State::Idle && a.sent.elapsed() >= Duration::from_secs(2)) {
            if read < all {
                facts.push(format!("about {} of {} tokens", view::count(read), view::count(all)));
                facts.push(view::left(left));
            } else {
                facts.push(format!("about {} tokens", view::count(all)));
            }
            part = Some((read as f32 / all as f32).min(0.95));
        } else if a.first.is_some() && tool.is_none() || writes && (a.helper.is_some() || a.summary.is_some()) {
            let n = if a.first.is_some() { self.written(a) } else { s.written.max(a.tokens) };
            match budget.filter(|_| what == "thinking") {
                Some(most) => {
                    facts.push(format!("{} of at most {} tokens", view::count(n), view::count(most)));
                    part = Some(n as f32 / most as f32);
                }
                None => facts.push(format!("{} tokens", view::count(n))),
            }
            facts.extend(self.speed(a).map(|v| format!("{v:.1} tok/s")));
        }
        Some(Progress { times: a.spent(), what, facts, part: part.map(|p| p.min(1.0)), used: a.used, time: a.started.elapsed() })
    }
}

/// Marks the tools that will not end any more.
fn end_tools(m: &mut Message) {
    for t in m.tools.iter_mut().filter(|t| !t.done) {
        (t.done, t.failed) = (true, true);
        t.output += if t.output.is_empty() { "stopped" } else { "\nstopped" };
    }
}

/// The page that a question is about.
fn address(q: &Question) -> Option<&str> {
    q.input["url"].as_str().map(|u| u.trim().trim_end_matches('/')).filter(|u| web::host(u).is_some())
}

/// Remembers at the end of a turn which files the agent changed in it.
fn note_changes(chat: &mut Chat, turn: usize) {
    let folder = chat.folder.clone().unwrap_or_default();
    let mut files: Vec<String> = Vec::new();
    let tools = chat.messages.iter().skip(turn).filter(|m| m.role == Role::Assistant).flat_map(|m| &m.tools);
    for t in tools.filter(|t| t.done && !t.failed && matches!(t.name.as_str(), "edit" | "write")) {
        let path = std::path::Path::new(t.args["path"].as_str().unwrap_or_default().trim_start_matches('@'));
        let name = path.strip_prefix(&folder).unwrap_or(path).display().to_string();
        if !files.contains(&name) {
            files.push(name);
        }
    }
    if let Some(m) = chat.messages.last_mut().filter(|_| !files.is_empty()) {
        m.changed = Some(crate::store::Changed { turn, files, ..Default::default() });
    }
}

/// Whether the user or an earlier result wrote the address of this page.
fn named(chat: &Chat, q: &Question) -> bool {
    let Some(url) = address(q) else { return false };
    chat.messages.iter().any(|m| {
        m.role == Role::User && m.text.contains(url) || m.tools.iter().any(|t| web::is_web(&t.name) && t.output.contains(url))
    })
}

/// What a request for this chat needs besides its messages.
fn options(config: &Config, offered: &[Offer], server: &Snapshot, paths: &Paths, chat: &Chat) -> Options {
    let mut system = config.system_prompt.trim().to_owned() + &config.remembered();
    if config.web {
        system += &format!("\n\n{}", web::instructions());
    }
    if let Some(c) = &chat.compact {
        system += &format!("\n\nSummary of the conversation so far:\n{}", c.summary);
    }
    let mut tools = if config.web { web::tools() } else { Vec::new() };
    if config.cmd {
        tools.push(cmd::tool(&tables(chat, &paths.files())));
    }
    tools.extend(offered.iter().map(Offer::function));
    Options {
        port: config.port,
        model: server.model.clone(),
        system,
        temperature: config.temperature,
        thinking: config.thinking.closest(&server.levels),
        thinking_budget: config.thinking_budget,
        sampling: config.sampling.clone(),
        tools,
        files: paths.files(),
    }
}

/// The tables that were added to a chat, also those of messages that are only in the summary by now.
fn tables(chat: &Chat, folder: &std::path::Path) -> Vec<cmd::Table> {
    chat.messages.iter().flat_map(|m| &m.files).flat_map(|f| f.tables(folder)).collect()
}

/// Searches and pages for one question of a chat, and uses of all tools together.
const MOST_SEARCHES: usize = 12;
const MOST_USES: usize = 40;
/// So many tokens have to be free for what a tool brings.
const LEAST_ROOM: u64 = 300;
/// A refusal has to be clear. A model took “this was enough” for a success, and said that a file was saved.
const NOT_DONE: &str = "NOT DONE.";
const ENOUGH: &str = "NOT DONE. Huli did not run this tool, because the tools for this question are used up. Nothing was shown, saved or changed by it. \
    Answer now without tools, and say what is missing. The user can write “go on”, and then you can use tools again.";
const NO_ROOM: &str = "NOT DONE. Huli did not run this tool, because the context of this conversation is almost full. Nothing was shown, saved or changed by it. \
    Answer now in short and without tools, and say what is missing. The user can write “go on”, and then Huli makes room first.";

/// The tokens that are left for tools. A tenth of the context stays free for the answer.
fn room(chat: &Chat, ctx: u64) -> Option<u64> {
    (ctx > 0).then(|| (ctx - ctx / 10).saturating_sub(chat.context().0))
}

fn announce(what: &'static str, title: String) {
    std::thread::spawn(move || {
        let _ = Command::new("notify-send").args(["-a", "huli", "-i", "huli", "--", what, &title]).status();
    });
}

/// A reply that took longer than this is announced.
const LONG: Duration = Duration::from_secs(20);

/// Whether nothing was written into a reply yet.
fn unwritten(m: &Message) -> bool {
    m.text.is_empty() && m.thinking.is_empty() && m.tools.is_empty() && m.tokens == 0
}

/// Asks for a summary, as the last message of the conversation.
const SUMMARIZE: &str = "Summarize our conversation so far, so that you can continue it with the summary alone. \
    Keep what I asked for, facts, names, numbers, decisions, code and file contents that still matter, \
    and what is still open. Leave out greetings and dead ends. Write only the summary, in the language of \
    our conversation.";
const LONGEST_SUMMARY: u32 = 2048;

fn wanted(wish: &str) -> String {
    if wish.is_empty() { String::new() } else { format!("\n\nMost important for the summary: {wish}") }
}

/// Whether the last question of a chat would fill the context beyond this share.
fn full(chat: &Chat, percent: u32, ctx: u64) -> bool {
    let asked = chat.messages.last().map_or(0, Message::estimate);
    percent > 0 && ctx > 0 && (chat.context().0 + asked) * 100 >= ctx * percent as u64
}

/// The message up to which a summary would help, if any. The last exchange stays as it is,
/// unless it is large itself.
fn coverable(chat: &Chat, ctx: u64) -> Option<usize> {
    let start = chat.compact.as_ref().map_or(0, |c| c.from);
    let end = chat.messages.iter().rposition(|m| m.role == Role::Assistant && !m.text.is_empty())? + 1;
    let last = chat.messages[..end].iter().rposition(|m| m.role == Role::User)?;
    let large = chat.messages[last..end].iter().map(Message::estimate).sum::<u64>() > ctx / 5;
    let from = if last > start && !large { last } else { end };
    (from > start).then_some(from)
}

impl Drop for App {
    /// Keeps what was written so far when the window closes.
    fn drop(&mut self) {
        self.waiting.clear();
        self.end_checks();
        // All at once, so that closing waits for the slowest one only.
        self.running.values_mut().for_each(Running::stop);
        let shells = std::mem::take(&mut self.shells);
        for (id, shell) in shells {
            shell.end();
            if let Some(m) = self.chat_mut(&id).and_then(|c| c.messages.last_mut()) {
                end_tools(m);
            }
            self.touch(&id);
        }
        if let Some(a) = self.active.take_if(|a| a.summary.is_some()) {
            drop(a);
        }
        if self.active.as_ref().is_some_and(|a| matches!(a.work, Work::Agent(_))) {
            if let Some(a) = &mut self.active {
                a.stopping = true;
            }
            self.settled(None);
        }
        if let Some(a) = &self.active {
            let id = a.chat.clone();
            if let Some(m) = self.chat_mut(&id).and_then(|c| c.messages.last_mut()) {
                m.stopped = true;
            }
            self.finish();
        }
        self.cancel_edit();
        self.keep_unsent();
        self.tell_boxes(true);
    }
}

impl eframe::App for App {
    /// Also runs while the window is hidden, so replies continue there.
    fn logic(&mut self, _ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.update();
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        theme::t().bg.to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tenth_of_the_context_stays_free_for_the_answer() {
        let mut chat = Chat::new("x");
        assert_eq!((room(&chat, 0), room(&chat, 65_536)), (None, Some(58_983)), "an unknown context has no limit");
        // A page is still shown at 83%, and at 90% nothing runs any more.
        for (used, runs) in [(54_393, true), (58_990, false), (70_000, false)] {
            chat.messages = vec![Message { context: used, ..Message::new(Role::Assistant, String::new()) }];
            assert_eq!(room(&chat, 65_536).unwrap() >= LEAST_ROOM, runs, "{used}");
        }
        // A refusal is never cut.
        assert!([NO_ROOM, ENOUGH].iter().all(|t| t.starts_with(NOT_DONE) && t.len() <= 400), "{} {}", NO_ROOM.len(), ENOUGH.len());
    }
}
