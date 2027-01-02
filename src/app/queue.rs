//! The queue of tasks: the model does one after the other, each in a copy of the project, and the user
//! looks at the results later.

use super::view::{centered, heading, short, time};
use super::{Active, App, Draft, Event, Mode, Part, Waiting, Work, announce, title};
use crate::{agent, markdown};
use crate::goal::{self, Goal, ROUNDS, State};
use crate::shell::{Output, Shell};
use crate::store::{Changed, Chat, Message, Role};
use crate::tasks::{self, Errand, Kept, Planned, Queue, TRIES, Touched};
use crate::theme::{regular, t};
use crate::ui::{Icon, Kind, button, elided, icon_button, input, panel, text};
use eframe::egui::{self, Align, Color32, CursorIcon, Frame, Id, Key, Layout, Margin, Modifiers, Rect, RichText, ScrollArea, Sense, Stroke, Ui, UiBuilder, WidgetInfo, pos2, vec2};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A task that takes longer than this is stopped.
const LONGEST: Duration = Duration::from_secs(60 * 60);
/// After so many that failed in a row, something else is wrong.
const MOST_FAILED: usize = 2;
/// So many files of a result are named.
const NAMED: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Copying,
    /// The copy gets the newest files of the user.
    Renewing,
    /// The check runs before the model starts, so that it is not blamed for what was broken.
    Before,
    Working,
    /// Its result is looked at, and the check runs.
    After,
}

/// The task that is being done.
struct Now {
    chat: String,
    step: Step,
    started: Instant,
}

#[derive(Default)]
pub struct Tasks {
    saved: Queue,
    /// Tasks start by themselves.
    on: bool,
    now: Option<Now>,
    /// How many have failed one after the other, and how many are done since the start.
    failed: usize,
    done: usize,
    /// Running checks, by session, with their numbers.
    checks: HashMap<String, (u64, Shell)>,
    /// Whether the check passed in this state of a project.
    passed: HashMap<(PathBuf, String, String), (bool, Vec<String>)>,
    /// What is known of the projects: whether tasks can work there, and how they are most likely checked.
    about: HashMap<PathBuf, (bool, String)>,
    asked: HashSet<PathBuf>,
    /// The files of a result when somebody last said that it is not done.
    seen: HashMap<String, Vec<Touched>>,
    /// Files of a result that do not fit to what the user has changed since then.
    differs: HashMap<String, Vec<String>>,
    /// Those results, which the model brings together with the changes of the user before the next task.
    unite: Vec<String>,
    /// Results that are being kept.
    keeping: Vec<String>,
    /// Projects of copies that go once their agent has ended.
    gone: HashMap<String, PathBuf>,
    /// Huli is closing, so nothing new starts.
    pub closing: bool,
    draft: String,
    focus: bool,
    /// A folder is being chosen for the tasks, and not for a session.
    choosing: bool,
    /// The task that is being changed, and its text.
    editing: Option<(usize, String)>,
    /// The session whose result is thrown away with another click.
    confirm: Option<String>,
    /// Sessions whose check is shown.
    open: Vec<String>,
}

impl Tasks {
    /// What happens with this session while the model does not work on it.
    fn step(&self, id: &str) -> Option<Step> {
        self.now.as_ref().filter(|n| n.chat == id).map(|n| n.step)
    }
}

fn minutes(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds} s"),
        60..3600 => format!("{} min", seconds / 60),
        _ => format!("{} h {} min", seconds / 3600, seconds / 60 % 60),
    }
}

/// What happens when a result and the files of the user do not fit together.
fn both_changed(files: &[String]) -> String {
    format!("you changed the same place: {}. the model brings both together next, and then you can keep it", files.join(", "))
}

fn many(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

impl App {
    fn errand_mut(&mut self, id: &str) -> Option<&mut Errand> {
        self.chat_mut(id)?.errand.as_mut()
    }

    /// Whether Huli prepares or checks this task, without the model.
    pub fn is_prepared(&self, id: &str) -> bool {
        self.tasks.step(id).is_some_and(|s| s != Step::Working) || self.tasks.checks.contains_key(id)
    }

    /// What that is.
    pub fn preparing(&self, id: &str) -> Option<String> {
        let check = || format!("running the check: {}", self.check_of(id));
        match self.tasks.step(id) {
            Some(Step::Copying) => Some("making a copy of the project…".into()),
            Some(Step::Renewing) => Some("bringing your newest files into the copy…".into()),
            Some(Step::Before) => Some(format!("{}, before anything changes…", check())),
            Some(Step::After) if !self.tasks.checks.contains_key(id) => Some("looking at the result…".into()),
            _ if self.tasks.checks.contains_key(id) => Some(format!("{}…", check())),
            _ => None,
        }
    }

    /// The project that new tasks are for.
    fn task_project(&self) -> Option<PathBuf> {
        self.tasks.saved.project.clone().filter(|p| p.is_dir()).or_else(|| self.projects().into_iter().next())
    }

    fn set_task_project(&mut self, project: PathBuf) {
        self.tasks.saved.project = Some(project);
        self.tasks.focus = true;
        self.save_queue();
    }

    /// Takes the folder that the user has chosen, when that was for the tasks.
    pub fn chose_for_tasks(&mut self, folder: &Option<PathBuf>) -> bool {
        let here = std::mem::take(&mut self.tasks.choosing);
        if let Some(f) = folder.as_ref().filter(|_| here) {
            self.set_task_project(f.clone());
        }
        here
    }

    /// The project of the open or the new session.
    pub fn home(&self) -> Option<PathBuf> {
        self.current_chat().and_then(Chat::project).or(self.folder.as_ref()).cloned()
    }

    fn check_for(&self, project: &PathBuf) -> String {
        let guess = || self.tasks.about.get(project).map(|(_, guess)| guess.clone());
        self.tasks.saved.checks.get(project).cloned().or_else(guess).unwrap_or_default()
    }

    fn check_of(&self, id: &str) -> String {
        self.chats.iter().find(|c| c.id == id).and_then(Chat::project).map(|p| self.check_for(p)).unwrap_or_default()
    }

    pub fn saved_queue(&mut self, queue: Queue) {
        let new = std::mem::replace(&mut self.tasks.saved, queue);
        self.tasks.saved.waiting.extend(new.waiting);
    }

    fn save_queue(&self) {
        self.disk.save_queue(&self.tasks.saved);
    }

    /// Opens the page of the tasks, or closes it. From the session of a task it goes back to the page.
    pub fn toggle_tasks(&mut self) {
        let open = self.tasks_open();
        self.leave_settings();
        self.leave_tasks();
        self.view.page_of = None;
        self.view.tasks = !open;
        self.view.focus_input = open;
        self.tasks.focus = !open;
    }

    /// Whether the tasks are open: their page, or the session of one.
    pub fn in_tasks(&self) -> bool {
        self.view.tasks && self.view.settings.is_none() && self.page_open().is_none()
    }

    /// Whether their page is.
    pub fn tasks_open(&self) -> bool {
        self.in_tasks() && !self.view.task
    }

    /// Shows the session of a task, and remembers what was open before.
    pub fn open_task(&mut self, id: String) {
        self.leave_settings();
        self.cancel_edit();
        self.away.get_or_insert_with(|| (self.view.mode, self.current.clone(), self.other.clone()));
        if self.view.mode != Mode::Code {
            self.view.mode = Mode::Code;
            std::mem::swap(&mut self.current, &mut self.other);
        }
        self.current = Some(id);
        self.view.opened();
        (self.view.tasks, self.view.task) = (true, true);
        self.check_git();
    }

    /// Goes back to what was open before the tasks.
    pub fn leave_tasks(&mut self) {
        (self.view.tasks, self.view.task) = (false, false);
        let Some((mode, current, other)) = self.away.take() else { return };
        self.cancel_edit();
        let here = |draft: Draft, mode: Mode| match draft {
            Some(id) if !id.is_empty() && self.chats.iter().all(|c| c.id != id) => (mode == Mode::Code).then(String::new),
            draft => draft,
        };
        let another = if mode == Mode::Code { Mode::Chat } else { Mode::Code };
        (self.current, self.other) = (here(current, mode), here(other, another));
        self.view.mode = mode;
        self.view.opened();
        self.check_git();
    }

    /// The list at the side: the task that is being done, and the results.
    pub fn tasks_side(&mut self, ui: &mut Ui) {
        super::rail::head(ui, "tasks", None);
        Frame::new().inner_margin(Margin { left: 10, right: 0, top: 0, bottom: 4 }).show(ui, |ui| {
            let b = button("new task").icon(Icon::Plus).kind(Kind::Row).width(t().sidebar - 20.0);
            if b.show(ui).clicked() {
                self.leave_tasks();
                (self.view.tasks, self.tasks.focus) = (true, true);
            }
        });
        let all: Vec<(String, String, Errand, bool)> = self.chats.iter().filter_map(|c| Some((c.id.clone(), c.title.clone(), c.errand.clone()?, c.unread))).collect();
        if all.is_empty() {
            return super::rail::note(ui, "the results of your tasks show up here", t().muted);
        }
        ScrollArea::vertical().id_salt("tasks_side").auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for now in [true, false] {
                let rows: Vec<_> = all.iter().filter(|(_, _, e, _)| e.open == now).collect();
                if rows.is_empty() {
                    continue;
                }
                super::rail::note(ui, if now { "now" } else { "to review" }, t().muted);
                ui.add_space(4.0);
                for (id, name, e, unread) in rows {
                    let (about, color) = if now { (self.doing(id), t().accent) } else { self.about_result(e) };
                    let on = self.view.task && self.current.as_ref() == Some(id);
                    if super::rail::result(ui, name, &about, color, on, *unread).clicked() {
                        return self.open_task(id.clone());
                    }
                }
                ui.add_space(6.0);
            }
        });
    }

    /// Whether a result is there that the user has not seen.
    pub fn has_results(&self) -> bool {
        self.chats.iter().any(|c| c.unread && c.errand.as_ref().is_some_and(|e| !e.open))
    }

    /// Adds the tasks of this text for a project.
    pub fn plan_tasks(&mut self, text: &str, project: Option<PathBuf>) -> bool {
        let Some(project) = project else { return false };
        let new = tasks::split(text);
        if new.is_empty() {
            return false;
        }
        self.tasks.saved.waiting.extend(new.into_iter().map(|text| Planned { text, project: project.clone() }));
        self.save_queue();
        self.next();
        true
    }

    /// Adds what an extension has made into tasks.
    pub fn take_tasks(&mut self, new: Vec<Planned>) {
        let name = new.last().and_then(|p| p.project.file_name()).unwrap_or_default().to_string_lossy().into_owned();
        self.tasks.saved.waiting.extend(new);
        self.save_queue();
        self.said = Some((format!("added to the tasks of {name}").into(), Instant::now()));
        self.next();
    }

    /// Adds what follows "/tasks" in the message box. Returns false when the draft is something else.
    pub fn write_tasks(&mut self) -> bool {
        let draft = self.drafts.get(&self.current).cloned().unwrap_or_default();
        let Some(text) = draft.trim().strip_prefix("/tasks").filter(|t| t.starts_with(char::is_whitespace)) else { return false };
        if self.plan_tasks(text, self.home()) {
            self.drafts.remove(&self.current);
            self.view.focus_input = true;
            self.said = Some(("added to the tasks".into(), Instant::now()));
        } else {
            self.problem = Some("choose a project in code mode first".into());
        }
        true
    }

    /// For the layout without the icons at the side.
    pub fn tasks_button(&mut self, ui: &mut Ui) {
        let r = icon_button(Icon::List, "tasks").show(ui);
        if self.has_results() {
            super::rail::dot(ui, r.rect);
        }
        if r.clicked() {
            self.toggle_tasks();
        }
    }

    fn start_tasks(&mut self, on: bool) {
        (self.tasks.on, self.tasks.failed, self.tasks.done) = (on, 0, 0);
        self.problem = None;
        self.next();
    }

    /// Asks the disk about the project, for the page and for the check.
    fn know_project(&mut self, project: &Path) {
        if !self.tasks.asked.insert(project.to_owned()) {
            return;
        }
        let (project, events) = (project.to_owned(), self.events.clone());
        std::thread::spawn(move || {
            let (can, guess) = (tasks::can(&project), tasks::guess_check(&project));
            events.send(Event::About(project, can, guess));
        });
    }

    pub fn about_project(&mut self, project: PathBuf, can: bool, guess: String) {
        self.tasks.about.insert(project, (can, guess));
        self.next();
    }

    /// Something in this project may have changed.
    pub fn look_again(&mut self, project: &PathBuf) {
        self.tasks.asked.remove(project);
    }

    /// Starts the next task, when nothing else wants the model.
    pub fn next_task(&mut self) {
        if self.tasks.now.is_some() || self.tasks.closing {
            return;
        }
        if !self.tasks.unite.is_empty() && self.snapshot.online() && !self.reloading {
            let id = self.tasks.unite.remove(0);
            return self.renew(&id);
        }
        if !self.tasks.on {
            return;
        }
        let Some(project) = self.tasks.saved.waiting.first().map(|p| p.project.clone()) else {
            self.tasks.on = false;
            let n = self.tasks.done;
            if n > 0 && !self.focused && self.config.notify {
                announce("the tasks are done", many(n, "result"));
            }
            return;
        };
        if !self.snapshot.online() || self.reloading {
            return;
        }
        // The check has to be known before it starts.
        if !self.tasks.about.contains_key(&project) {
            return self.know_project(&project);
        }
        let Planned { text, .. } = self.tasks.saved.waiting.remove(0);
        self.save_queue();
        let mut chat = Chat::new(&text);
        chat.folder = Some(project.clone());
        chat.preset = self.new_preset();
        let goal = self.tasks.saved.until_done.then(Goal::default);
        let aims = goal.is_some();
        chat.errand = Some(Errand { project: project.clone(), open: true, goal, ..Default::default() });
        let mut message = Message::new(Role::User, text);
        message.prompt = self.skill_call(&message.text).unwrap_or_default();
        if aims {
            message.prompt = goal::request(if message.prompt.is_empty() { &message.text } else { &message.prompt });
        }
        chat.messages.push(message);
        let id = chat.id.clone();
        self.disk.save(&chat);
        self.chats.insert(0, chat);
        self.tasks.now = Some(Now { chat: id.clone(), step: Step::Copying, started: Instant::now() });
        let (to, events) = (self.paths.copy(&id), self.events.clone());
        std::thread::spawn(move || {
            let to = std::path::absolute(&to).unwrap_or(to);
            let copy = tasks::copy(&project, &to);
            events.send(Event::Copied(id, project, copy));
        });
    }

    /// Starts to bring a result together with what the user has changed since then.
    fn renew(&mut self, id: &str) {
        self.tasks.differs.remove(id);
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == id) else { return };
        let (Some(e), Some(folder)) = (&mut chat.errand, chat.folder.clone()) else { return };
        (e.open, e.tries, e.check, e.problem) = (true, 0, None, None);
        if let Some(goal) = &mut e.goal {
            goal.rounds = 0;
            goal.forget();
        }
        let (e, id, events) = (e.clone(), id.to_owned(), self.events.clone());
        self.tasks.now = Some(Now { chat: id.clone(), step: Step::Renewing, started: Instant::now() });
        std::thread::spawn(move || {
            let result = tasks::renew(&folder, &e.project, &e.base, &e.made);
            events.send(Event::Renewed(id, e.project, result));
        });
    }

    pub fn renewed(&mut self, id: &str, project: PathBuf, result: Result<(String, tasks::Clashes), String>) {
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == id) else { return self.drop_copy(id, project) };
        let Some(errand) = &mut chat.errand else { return };
        let clashes = match result {
            Ok((base, clashes)) => {
                (errand.base, errand.merged) = (base, true);
                clashes
            }
            Err(e) => return self.end_task(id, Some(e)),
        };
        // The files are others now, so the turns before cannot be undone one by one.
        chat.messages.iter_mut().for_each(|m| m.changed = None);
        if clashes == tasks::Clashes::default() {
            self.touch(id);
            self.set_step(Step::After);
            return self.look_at(id);
        }
        let mut message = Message::new(Role::User, "bring my newest changes and yours together".into());
        message.prompt = tasks::unite(&clashes);
        chat.messages.push(message);
        self.touch(id);
        self.check_git();
        self.work_on_task(id);
    }

    pub fn copied(&mut self, id: &str, project: PathBuf, copy: Result<(PathBuf, String), String>) {
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == id) else {
            // It was deleted meanwhile.
            return self.drop_copy(id, project);
        };
        let Some(errand) = &mut chat.errand else { return };
        let problem = match copy {
            Ok((folder, base)) => {
                (chat.folder, errand.base) = (Some(folder), base);
                None
            }
            Err(e) => Some(format!("no copy of the project could be made: {e}")),
        };
        let base = errand.base.clone();
        self.disk.save(chat);
        self.check_git();
        if self.tasks.step(id) != Some(Step::Copying) {
            return;
        }
        if problem.is_some() {
            self.tasks.failed += 1;
            return self.end_task(id, problem);
        }
        let key = (project, base, self.check_of(id));
        let known = self.tasks.passed.get(&key).map(|(_, made)| made.clone());
        if key.2.is_empty() || !self.view.sandbox || known.is_some() {
            if let Some(e) = self.errand_mut(id) {
                e.made = known.unwrap_or_default();
            }
            return self.work_on_task(id);
        }
        self.set_step(Step::Before);
        self.start_check(id);
    }

    fn set_step(&mut self, step: Step) {
        if let Some(now) = &mut self.tasks.now {
            now.step = step;
        }
    }

    fn work_on_task(&mut self, id: &str) {
        let aims = self.errand_mut(id).and_then(|e| e.goal.as_ref()).is_some_and(|g| g.points.is_empty());
        self.ask_for_task(id, if aims { Part::Goal } else { Part::Task });
    }

    fn ask_for_task(&mut self, id: &str, part: Part) {
        self.set_step(Step::Working);
        self.waiting.push_back(Waiting { chat: id.to_owned(), compact: None, part });
        self.next();
    }

    /// Gives the model its next message for a task.
    fn say_for_task(&mut self, id: &str, text: String, prompt: String, part: Part) {
        let mut message = Message::new(Role::User, text);
        message.prompt = prompt;
        if let Some(chat) = self.chat_mut(id) {
            chat.messages.push(message);
        }
        self.touch(id);
        if self.current.as_deref() == Some(id) {
            self.view.follow = true;
        }
        self.ask_for_task(id, part);
    }

    /// The model has written down what done means, and begins. When it got stuck, the task itself is the only point.
    fn aimed(&mut self, id: &str, wrote: bool) {
        let Some(chat) = self.chat_mut(id) else { return };
        let (task, answer) = (chat.messages[0].text.clone(), chat.messages.last().map(|m| m.text.clone()).unwrap_or_default());
        let Some(goal) = chat.errand.as_mut().and_then(|e| e.goal.as_mut()) else { return };
        goal.set(if wrote { &answer } else { "" });
        let (prompt, points) = (goal::work(&task, goal), many(goal.points.len(), "point"));
        let are = if goal.points.len() == 1 { "is" } else { "are" };
        self.say_for_task(id, format!("do it. it is done when {points} {are} true"), prompt, Part::Task);
    }

    /// The model is done and the check has run. Before the user gets it, somebody looks at it with fresh eyes.
    fn judge(&mut self, id: &str) {
        let seen = self.tasks.seen.remove(id);
        let Some(chat) = self.chats.iter().find(|c| c.id == id) else { return };
        let (Some(e), task) = (chat.errand.clone(), chat.messages[0].text.clone()) else { return };
        let Some(goal) = &e.goal else { return self.end_task(id, None) };
        let broken = e.check.as_ref().is_some_and(|c| !c.passed && c.before);
        let asked = chat.messages.iter().rposition(|m| m.role == Role::User).unwrap_or(0);
        let wrote = chat.messages[asked..].iter().any(|m| m.changed.is_some());
        // It has answered, but nothing is different. Another look would only say the same again.
        let same = !wrote && seen.is_some_and(|s| s == e.files);
        let report = chat.messages.last().map(|m| m.text.clone()).unwrap_or_default();
        let ends = goal.points.is_empty() || e.problem.is_some() || broken || same;
        if !same {
            self.forget_verdict(id);
        }
        if ends {
            return self.end_task(id, None);
        }
        let check = match &e.check {
            Some(c) if c.passed => format!("Huli ran the check of the project, `{}`, and it passed.", c.command),
            Some(c) => format!("Huli ran the check of the project, `{}`. It fails, as it did before the work.", c.command),
            None => "No tests were run to check it.".to_owned(),
        };
        let prompt = goal::judge(&task, goal, &check, &report);
        self.say_for_task(id, "is it done? another look with fresh eyes".into(), prompt, Part::Judge);
    }

    fn forget_verdict(&mut self, id: &str) {
        self.errand_mut(id).and_then(|e| e.goal.as_mut()).into_iter().for_each(Goal::forget);
    }

    /// Somebody has looked at the result.
    fn judged(&mut self, id: &str) {
        let late = self.tasks.now.as_ref().is_some_and(|n| n.started.elapsed() > LONGEST);
        let Some(chat) = self.chat_mut(id) else { return };
        let answer = chat.messages.last().map(|m| m.text.clone()).unwrap_or_default();
        let Some(e) = &mut chat.errand else { return };
        let Some(goal) = &mut e.goal else { return };
        goal.hear(&answer);
        let open = goal.count(Some(State::Open));
        if open == 0 || goal.rounds >= ROUNDS || late {
            return self.end_task(id, None);
        }
        goal.rounds += 1;
        e.tries = 0;
        let (prompt, files) = (goal::go_on(goal), e.files.clone());
        self.tasks.seen.insert(id.to_owned(), files);
        self.say_for_task(id, format!("go on: {} not true yet", if open == 1 { "1 point is".into() } else { format!("{open} points are") }), prompt, Part::Task);
    }

    fn start_check(&mut self, id: &str) {
        let command = self.check_of(id);
        let Some(folder) = self.chats.iter().find(|c| c.id == id).and_then(|c| c.folder.clone()) else { return };
        self.next_id += 1;
        let (number, events, chat) = (self.next_id, self.events.clone(), id.to_owned());
        let shell = Shell::start(tasks::sandboxed(&folder, &command), &folder, move |o| events.send(Event::Checked(number, chat.clone(), o)));
        self.tasks.checks.insert(id.to_owned(), (number, shell));
    }

    /// The check says something, or has ended.
    pub fn checked(&mut self, number: u64, id: &str, o: Output) {
        let Some(failed) = o.failed else { return };
        if self.tasks.checks.get(id).is_none_or(|(n, _)| *n != number) {
            return;
        }
        self.tasks.checks.remove(id);
        let command = self.check_of(id);
        let Some(errand) = self.errand_mut(id) else { return };
        let key = (errand.project.clone(), errand.base.clone(), command.clone());
        if self.tasks.step(id) == Some(Step::Before) {
            self.tasks.passed.insert(key, (!failed, Vec::new()));
            return self.look_at(id);
        }
        let before = self.tasks.passed.get(&key).is_none_or(|(passed, _)| *passed);
        let task = self.tasks.step(id) == Some(Step::After);
        let Some(errand) = self.errand_mut(id) else { return };
        errand.check = Some(tasks::Check { command: command.clone(), passed: !failed, before, output: o.text.clone() });
        let again = failed && before && errand.tries < TRIES && errand.problem.is_none();
        errand.tries += usize::from(again && task);
        if !task {
            return self.touch(id);
        }
        if !again {
            return self.judge(id);
        }
        self.say_for_task(id, format!("the check failed: {command}"), tasks::repair(&command, &o.text), Part::Task);
    }

    /// Whether the model works on it for too long.
    pub fn watch_task(&mut self) {
        let Some(a) = self.active.as_mut().filter(|a| a.part.is_task() && !a.stopping && a.started.elapsed() > LONGEST) else { return };
        if let Work::Agent(agent) = &a.work {
            agent.stop();
        }
        a.stopping = true;
        a.questions.clear();
        let id = a.chat.clone();
        if let Some(e) = self.errand_mut(&id) {
            e.problem = Some("stopped, because it took longer than an hour".into());
        }
    }

    /// The model has ended its work in a copy. Now Huli looks at it.
    pub(super) fn worked(&mut self, a: &Active) {
        if self.tasks.closing {
            return;
        }
        let id = a.chat.clone();
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == id) else { return };
        let error = chat.messages.last().and_then(|m| m.error.clone());
        let Some(errand) = &mut chat.errand else { return };
        let well = error.is_none() && !a.stopping && self.tasks.step(&id).is_some();
        match a.part {
            Part::Goal if well => return self.aimed(&id, true),
            // It could not say what done means. That is no reason not to begin.
            Part::Goal if !a.stopping && self.tasks.step(&id).is_some() && error.as_deref() == Some(agent::STUCK) => return self.aimed(&id, false),
            Part::Judge if well => return self.judged(&id),
            // The check is still about these files.
            Part::Judge => {}
            _ => {
                errand.check = None;
                // After a round, this waits until it is known whether something is different.
                if a.part != Part::Task {
                    errand.goal.iter_mut().for_each(Goal::forget);
                }
            }
        }
        if a.part.is_task() {
            self.tasks.failed = if error.is_some() { self.tasks.failed + 1 } else { 0 };
            if a.stopping && errand.problem.is_none() {
                // The user wants to do something about it first.
                errand.problem = Some("stopped by you".into());
                self.tasks.on = false;
            }
            errand.problem = errand.problem.take().or(error);
            if self.tasks.step(&id).is_some() {
                self.set_step(Step::After);
            }
        } else if error.is_none() && !a.stopping {
            // The user went on with it.
            errand.problem = None;
        }
        self.look_at(&id);
    }

    /// Changes in a copy were undone, or done again.
    pub fn check_again(&mut self, id: &str) {
        if let Some(e) = self.errand_mut(id) {
            e.check = None;
            e.goal.iter_mut().for_each(Goal::forget);
            self.look_at(id);
        }
    }

    /// Asks which files of a copy are different now.
    fn look_at(&self, id: &str) {
        let Some(chat) = self.chats.iter().find(|c| c.id == id) else { return };
        let (Some(e), Some(folder)) = (chat.errand.as_ref().filter(|e| !e.base.is_empty()), chat.folder.clone()) else { return };
        let (base, made, id, events) = (e.base.clone(), e.made.clone(), id.to_owned(), self.events.clone());
        std::thread::spawn(move || {
            let files = tasks::touched(&folder, &base, &made);
            let marked = tasks::marked(&folder, &files);
            events.send(Event::Touched(id, files, marked));
        });
    }

    /// The files of a result are known.
    pub fn touched(&mut self, id: &str, files: Vec<Touched>, marked: &[String]) {
        let command = self.check_of(id);
        let sandbox = self.view.sandbox;
        let step = self.tasks.step(id);
        let Some(errand) = self.errand_mut(id) else { return };
        if step == Some(Step::Before) {
            errand.made = files.into_iter().map(|f| f.path).collect();
            let (key, made) = ((errand.project.clone(), errand.base.clone(), command), errand.made.clone());
            self.tasks.passed.entry(key).and_modify(|known| known.1 = made);
            return self.work_on_task(id);
        }
        errand.files = files;
        if !marked.is_empty() && errand.problem.is_none() {
            errand.problem = Some(format!("two versions are still in {}", marked.join(", ")));
        }
        let check = !errand.files.is_empty() && errand.problem.is_none() && errand.check.is_none() && !command.is_empty() && sandbox;
        let task = step == Some(Step::After);
        if check && !self.tasks.checks.contains_key(id) && !self.is_active(id) {
            self.start_check(id);
        } else if task {
            self.judge(id);
        } else if let Some(chat) = self.chats.iter().find(|c| c.id == id) {
            self.disk.save(chat);
        }
    }

    /// The task is ready for the user.
    fn end_task(&mut self, id: &str, problem: Option<String>) {
        let took = self.tasks.now.take_if(|n| n.chat == id).map_or(0, |n| n.started.elapsed().as_secs());
        let seen = self.current.as_deref() == Some(id) && !self.tasks_open() && self.page_open().is_none();
        if let Some(chat) = self.chat_mut(id) {
            chat.unread = !seen;
            if let Some(e) = &mut chat.errand {
                e.open = false;
                e.seconds += took;
                e.problem = e.problem.take().or(problem);
            }
        }
        self.touch(id);
        self.tasks.done += 1;
        if self.tasks.failed >= MOST_FAILED && self.tasks.on {
            self.tasks.on = false;
            self.problem = Some("the tasks are paused, because two in a row have failed".into());
        }
        self.next();
    }

    /// Stops what Huli does for the open session without the model. Returns false when that is nothing.
    pub fn stop_preparing(&mut self, id: &str) -> bool {
        let task = self.tasks.step(id).is_some() && !self.is_active(id);
        if !task && !self.is_prepared(id) {
            return false;
        }
        if self.tasks.step(id) == Some(Step::Renewing) {
            // It takes only a moment, and half of it would be worse.
            return true;
        }
        // Dropping the check ends it.
        self.tasks.checks.remove(id);
        self.waiting.retain(|w| w.chat != id || !w.part.is_task());
        if self.tasks.step(id).is_some() {
            self.tasks.on = false;
            self.forget_verdict(id);
            self.end_task(id, Some("stopped by you".into()));
        }
        true
    }

    /// Chats were read from the disk. What was open when Huli closed is not done.
    pub fn resume_tasks(&mut self) {
        let mut cut = Vec::new();
        for c in &mut self.chats {
            let Some(e) = &mut c.errand else { continue };
            if e.open && self.tasks.now.as_ref().is_none_or(|n| n.chat != c.id) {
                e.open = false;
                e.problem = Some("Huli was closed before it was done".into());
                cut.push(c.id.clone());
            }
        }
        for id in cut {
            self.look_at(&id);
        }
    }

    /// Whether the result of a session can be taken over, thrown away, or done again.
    fn can_finish(&self, id: &str) -> bool {
        let busy = self.is_active(id) || self.is_waiting(id) || self.is_running(id) || self.is_keeping(id);
        !busy && self.tasks.step(id).is_none() && self.chats.iter().any(|c| c.id == id && c.errand.as_ref().is_some_and(|e| !e.open))
    }

    pub fn is_keeping(&self, id: &str) -> bool {
        self.tasks.keeping.iter().any(|k| k == id)
    }

    fn keep_result(&mut self, id: &str) {
        if !self.can_finish(id) {
            return;
        }
        let Some(chat) = self.chats.iter().find(|c| c.id == id) else { return };
        let (Some(e), Some(folder)) = (chat.errand.clone(), chat.folder.clone()) else { return };
        // It takes the place of what the last turn can undo.
        let (undo, session, events, id) = (self.paths.undo(id).with_extension("new"), self.paths.session(id), self.events.clone(), id.to_owned());
        self.tasks.keeping.push(id.clone());
        self.tasks.differs.remove(&id);
        self.tasks.unite.retain(|u| *u != id);
        std::thread::spawn(move || {
            let kept = tasks::keep(&folder, &e.project, &e.base, &e.made, &undo);
            if matches!(kept, Ok(Kept::Done(_))) {
                let all = undo.with_extension("");
                let _ = std::fs::remove_dir_all(&all);
                let _ = std::fs::create_dir_all(&all).and_then(|()| if undo.exists() { std::fs::rename(&undo, all.join(KEPT)) } else { Ok(()) });
                let _ = tasks::move_session(&session, &e.project);
            }
            events.send(Event::Kept(id, kept));
        });
    }

    pub fn kept(&mut self, id: &str, result: Result<Kept, String>) {
        self.tasks.keeping.retain(|k| k != id);
        let files = match result {
            Ok(Kept::Done(files)) => files,
            Ok(Kept::Differs(files)) => {
                // The model brings both together, and the user looks at it again.
                self.tasks.differs.insert(id.to_owned(), files);
                self.tasks.unite.push(id.to_owned());
                return self.next();
            }
            Err(e) => return self.problem = Some(e),
        };
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == id) else { return };
        let Some(errand) = chat.errand.take() else { return };
        chat.folder = Some(errand.project.clone());
        // The copies for undo are about the files of the project now, all in one.
        chat.messages.iter_mut().for_each(|m| m.changed = None);
        if let Some(m) = chat.messages.last_mut().filter(|m| m.role == Role::Assistant && !files.is_empty()) {
            let lines = files.iter().map(|f| f.lines).collect();
            m.changed = Some(Changed { turn: KEPT.parse().unwrap_or(0), files: files.iter().map(|f| f.path.clone()).collect(), lines, ..Default::default() });
        }
        self.disk.save(chat);
        self.drop_copy(id, errand.project);
        if self.current.as_deref() == Some(id) {
            self.view.rearranged();
        }
        self.check_git();
        self.said = Some((format!("kept: {} changed in your project, not committed", many(files.len(), "file")).into(), Instant::now()));
    }

    /// Removes the copy of a task.
    pub fn drop_copy(&self, id: &str, project: PathBuf) {
        let all = self.paths.copy(id);
        std::thread::spawn(move || tasks::remove(&project, &std::path::absolute(&all).unwrap_or(all)));
    }

    /// A session is deleted, and with it its copy.
    pub fn delete_copy(&mut self, id: &str) {
        self.tasks.checks.remove(id);
        self.tasks.differs.remove(id);
        self.tasks.seen.remove(id);
        self.tasks.unite.retain(|u| u != id);
        let copying = matches!(self.tasks.step(id), Some(Step::Copying | Step::Renewing));
        self.tasks.now.take_if(|n| n.chat == id);
        let Some(project) = self.chats.iter().find(|c| c.id == id).and_then(|c| c.errand.as_ref()).map(|e| e.project.clone()) else { return };
        if self.is_active(id) {
            self.tasks.gone.insert(id.to_owned(), project);
        } else if !copying {
            self.drop_copy(id, project);
        }
    }

    /// The agent of a deleted session has ended.
    pub fn ended(&mut self, id: &str) {
        if let Some(project) = self.tasks.gone.remove(id) {
            self.drop_copy(id, project);
        }
    }

    /// Does the task of a session again, from the newest files.
    fn redo_task(&mut self, id: &str) {
        if !self.can_finish(id) {
            return;
        }
        let Some(chat) = self.chats.iter().find(|c| c.id == id) else { return };
        let (Some(project), Some(text)) = (chat.project().cloned(), chat.messages.first().map(|m| m.text.clone())) else { return };
        self.tasks.saved.waiting.insert(0, Planned { text, project });
        self.save_queue();
        self.delete(id);
        self.leave_tasks();
        self.view.tasks = true;
        self.start_tasks(true);
    }

    pub fn end_checks(&mut self) {
        self.tasks.closing = true;
        self.tasks.checks.drain().for_each(|(_, (_, shell))| shell.end());
    }

    /// A few words about a result, and whether something is wrong with it.
    pub fn about_result(&self, e: &Errand) -> (String, Color32) {
        let t = t();
        let (new, old) = e.lines();
        let files = match e.files.len() {
            0 => "nothing changed".to_owned(),
            n => format!("{} +{new} -{old}", many(n, "file")),
        };
        let (check, color) = match (&e.check, &e.problem) {
            (_, Some(p)) => (Some(format!("not done: {}", p.lines().next().unwrap_or_default())), t.warning),
            (Some(c), _) if c.passed => (Some("check passed".into()), t.added),
            (Some(c), _) if !c.before => (Some("check failed, as before the task".into()), t.warning),
            (Some(_), _) => (Some("check failed".into()), t.warning),
            _ => (None, t.muted),
        };
        let goal = e.goal.as_ref().filter(|g| !g.points.is_empty()).and_then(|g| match g.count(None) == g.points.len() {
            true => e.problem.is_none().then(|| "not judged".to_owned()),
            false => Some(format!("{} of {} points true", g.count(Some(State::True)), g.points.len())),
        });
        let open = e.goal.as_ref().is_some_and(|g| g.count(Some(State::True)) < g.points.len());
        let color = match () {
            _ if open => t.warning,
            _ if goal.is_some() && color == t.muted => t.added,
            _ => color,
        };
        let took = (e.seconds > 0).then(|| minutes(e.seconds));
        let merged = e.merged.then(|| "with your newest changes".to_owned());
        let parts = [goal, check, Some(files), merged, took];
        (parts.into_iter().flatten().collect::<Vec<_>>().join(" · "), color)
    }

    /// The result of the open session, with what can be done with it.
    pub fn result_box(&mut self, ui: &mut Ui) {
        let t = t();
        let Some(chat) = self.current_chat() else { return };
        let (id, Some(e)) = (chat.id.clone(), chat.errand.clone()) else { return };
        if !self.can_finish(&id) {
            return;
        }
        let (about, color) = self.about_result(&e);
        let shown = self.tasks.open.contains(&id);
        let mut show = None;
        panel(t.raised, t.accent, Margin::symmetric(14, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            text(ui, format!("task: {about}"), t.small, color);
            if let Some(p) = e.problem.as_ref().filter(|p| p.contains('\n')) {
                text(ui, p.as_str(), t.small, t.ink);
            }
            for p in e.goal.iter().flat_map(|g| &g.points) {
                let (state, color) = match p.state {
                    Some(State::True) => ("true", t.added),
                    Some(State::Open) => ("open", t.warning),
                    Some(State::Blocked) => ("needs you", t.warning),
                    None => ("not judged", t.muted),
                };
                ui.horizontal_top(|ui| {
                    ui.allocate_ui(vec2(82.0, 0.0), |ui| {
                        ui.set_min_width(82.0);
                        text(ui, state, t.small, color);
                    });
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let r = markdown::line(ui, &p.text, t.small, t.ink);
                        match p.state {
                            _ if p.why.is_empty() => {}
                            Some(State::True) => drop(r.on_hover_text(p.why.replace('`', ""))),
                            _ => drop(markdown::line(ui, &p.why, t.small, t.muted)),
                        }
                    });
                });
            }
            for f in e.files.iter().take(NAMED) {
                let lines = f.lines.map(|(new, old)| format!(" +{new} -{old}")).unwrap_or_default();
                let label = format!("{}{lines}", f.path);
                let g = elided(ui, &label, regular(t.small), t.muted, ui.available_width() - 4.0);
                let (r, response) = ui.allocate_exact_size(g.size(), Sense::click());
                response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, format!("result {label}")));
                let hot = response.hovered();
                ui.painter().galley_with_override_text_color(r.min, g, if hot { t.ink } else { t.muted });
                if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    show = Some(f.path.clone());
                }
            }
            if e.files.len() > NAMED {
                text(ui, format!("and {} more, in the list of files", e.files.len() - NAMED), t.small, t.muted);
            }
            if let Some(files) = self.tasks.differs.get(&id) {
                text(ui, both_changed(files), t.small, t.warning);
            }
            if let Some(c) = e.check.as_ref().filter(|_| shown) {
                let end: Vec<&str> = c.output.trim_end().lines().collect();
                ScrollArea::vertical().id_salt(("check", &id)).max_height(160.0).stick_to_bottom(true).show(ui, |ui| {
                    text(ui, format!("$ {}\n{}", c.command, end[end.len().saturating_sub(60)..].join("\n")), t.small, t.muted);
                });
            }
            self.result_buttons(ui, &id, &e, true);
        });
        ui.add_space(4.0);
        if let Some(path) = show {
            self.show_file(path, None);
        }
    }

    /// What can be done with a result: below it, or at the end of its line on the page of the tasks.
    fn result_buttons(&mut self, ui: &mut Ui, id: &str, e: &Errand, below: bool) {
        #[derive(Clone, Copy)]
        enum Do {
            Keep,
            Away,
            Again,
            Check,
            Sure,
            Not,
        }
        let sure = self.tasks.confirm.as_deref() == Some(id);
        let shown = self.tasks.open.iter().position(|o| o == id);
        let mut all = match sure {
            true => vec![("throw it away", "the result goes, and its conversation", Do::Sure), ("not now", "", Do::Not)],
            false => vec![("keep", "brings the changes into your project, without a commit", Do::Keep), ("throw away", "", Do::Away), ("run again", "starts over from your files as they are now", Do::Again)],
        };
        if e.base.is_empty() {
            all.retain(|b| !matches!(b.2, Do::Keep));
        }
        if below && !sure && e.check.is_some() {
            all.push((if shown.is_some() { "hide check" } else { "show check" }, "", Do::Check));
        }
        let mut chosen = None;
        let mut draw = |ui: &mut Ui, all: &mut dyn Iterator<Item = (&'static str, &'static str, Do)>| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (name, about, what) in all {
                let r = button(name).kind(Kind::Small).show(ui);
                let r = if about.is_empty() { r } else { r.on_hover_text(about) };
                chosen = r.clicked().then_some(what).or(chosen);
            }
        };
        match below {
            true => drop(ui.horizontal(|ui| draw(ui, &mut all.into_iter()))),
            false => draw(ui, &mut all.into_iter().rev()),
        }
        match chosen {
            None => {}
            Some(Do::Keep) => self.keep_result(id),
            Some(Do::Away) => self.tasks.confirm = Some(id.to_owned()),
            Some(Do::Again) => self.redo_task(id),
            Some(Do::Not) => self.tasks.confirm = None,
            Some(Do::Sure) => {
                self.tasks.confirm = None;
                self.delete(id);
            }
            Some(Do::Check) => match shown {
                Some(i) => drop(self.tasks.open.remove(i)),
                None => self.tasks.open.push(id.to_owned()),
            },
        }
    }

    /// The page with the tasks: new ones, those to review, and those that wait.
    pub fn tasks_page(&mut self, ui: &mut Ui) {
        let t = t();
        let project = self.task_project();
        if let Some(p) = &project {
            self.know_project(p);
        }
        ScrollArea::vertical().id_salt("tasks").auto_shrink(false).show(ui, |ui| {
            centered(ui, self.column(), |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.add_space(14.0);
                self.tasks_head(ui, project.as_ref());
                let Some(project) = &project else {
                    return drop(text(ui, "choose the folder of a project first. tasks work on that.", t.text, t.muted));
                };
                self.new_task(ui, project);
                ui.add_space(6.0);
                self.results(ui, project);
                self.planned(ui);
                ui.add_space(20.0);
            });
        });
    }

    fn tasks_head(&mut self, ui: &mut Ui, project: Option<&PathBuf>) {
        ui.horizontal(|ui| {
            ui.set_min_height(28.0);
            heading(ui, "tasks");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let waiting = self.tasks.saved.waiting.len();
                let (on, now) = (self.tasks.on, self.tasks.now.is_some());
                let (name, icon) = if on { ("pause", Icon::Pause) } else { ("start tasks", Icon::Play) };
                let b = button(name).icon(icon).kind(if on || waiting == 0 { Kind::Normal } else { Kind::Primary });
                if b.enabled(on || waiting > 0).show(ui).clicked() {
                    self.start_tasks(!on);
                }
                ui.add_space(8.0);
                let about = match () {
                    _ if on && !self.snapshot.online() => "waits for the server",
                    _ if on => "",
                    _ if now => "pauses after this one",
                    _ => "",
                };
                text(ui, about, t().small, t().muted);
            });
        });
        let about = "The model does them alone, one after the other, while you do something else. Each one works in its own copy of the \
            project. Your files only change when you keep a result.";
        text(ui, about, t().small, t().muted);
        self.pick_project(ui, project);
    }

    /// The project for new tasks, with the others in a menu.
    fn pick_project(&mut self, ui: &mut Ui, project: Option<&PathBuf>) {
        let name = project.map_or_else(|| "choose a project".to_owned(), |p| short(p));
        let r = button(&name).icon(Icon::Folder).trailing(Icon::Down).kind(Kind::Small).named("project of new tasks").show(ui);
        egui::Popup::menu(&r).gap(4.0).frame(panel(t().surface, t().line, Margin::same(6))).show(|ui| {
            ui.set_width(300.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            for p in self.projects() {
                let icon = if Some(&p) == project { Icon::Check } else { Icon::Folder };
                if button(&short(&p)).icon(icon).kind(Kind::Row).width(300.0).show(ui).clicked() {
                    self.set_task_project(p);
                }
            }
            if button("another folder").icon(Icon::Plus).kind(Kind::Row).width(300.0).enabled(!self.choosing).show(ui).clicked() {
                self.choose_folder();
                self.tasks.choosing = true;
            }
        });
    }

    fn new_task(&mut self, ui: &mut Ui, project: &PathBuf) {
        let t = t();
        let key = Id::unique("new task");
        let focused = ui.memory(|m| m.has_focus(key));
        let mut add = focused && ui.input_mut(|i| i.modifiers.is_none() && i.consume_key(Modifiers::NONE, Key::Enter));
        panel(t.raised, if focused { t.line.lerp_to_gamma(t.muted, 0.5) } else { t.line }, Margin { left: 14, right: 9, top: 10, bottom: 8 }).show(ui, |ui| {
            ui.spacing_mut().scroll.fade.strength = 0.0; // as in the message box
            ScrollArea::vertical().id_salt("new task").max_height(200.0).show(ui, |ui| {
                let r = egui::TextEdit::multiline(&mut self.tasks.draft)
                    .id(key)
                    .hint_text(RichText::new("a task, or a list of them with - before each").color(t.muted))
                    .desired_rows(2)
                    .desired_width(f32::INFINITY)
                    .return_key(egui::KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter))
                    .frame(Frame::NONE)
                    .margin(Margin::ZERO)
                    .show(ui)
                    .response
                    .response;
                if std::mem::take(&mut self.tasks.focus) {
                    r.request_focus();
                }
            });
            ui.horizontal(|ui| {
                ui.set_min_height(32.0);
                let mut check = self.check_for(project);
                text(ui, "check", t.small, t.muted);
                let r = input(ui, &mut check, "a command that has to pass, such as make test", (ui.available_width() - 210.0).clamp(80.0, 380.0));
                let r = r.on_hover_text("Huli runs it before and after each task, in the sandbox. When the task broke it, the model has to repair that.");
                if r.changed() {
                    self.tasks.saved.checks.insert(project.clone(), check);
                }
                if r.lost_focus() {
                    self.save_queue();
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    add |= button("add").icon(Icon::Plus).enabled(!self.tasks.draft.trim().is_empty()).show(ui).clicked();
                    let on = self.tasks.saved.until_done;
                    let about = format!(
                        "{}. The model first writes down what done means. At the end another look with fresh eyes checks each point, and \
                         the model goes on with what is not true yet, at most {ROUNDS} times. Each task takes longer.",
                        if on { "On for every task that starts" } else { "Off" }
                    );
                    if button("until done").kind(if on { Kind::On } else { Kind::Quiet }).show(ui).on_hover_text(about).clicked() {
                        self.tasks.saved.until_done = !on;
                        self.tasks.focus = true;
                        self.save_queue();
                    }
                });
            });
        });
        if add {
            let draft = std::mem::take(&mut self.tasks.draft);
            if !self.plan_tasks(&draft, Some(project.clone())) {
                self.tasks.draft = draft;
            }
            self.tasks.focus = true;
        }
        let mut note = |what: String| drop(text(ui, what, t.small, t.warning));
        if self.tasks.about.get(project).is_some_and(|(can, _)| !can) {
            note("this folder has no git repository with a commit, so tasks can't work here yet".into());
        }
        if !self.view.sandbox {
            note("bubblewrap is not installed, so tasks can't run commands, and nothing is checked".into());
        }
    }

    /// The one that is being done. Also those that are, when there is no list at the side.
    fn results(&mut self, ui: &mut Ui, project: &PathBuf) {
        let t = t();
        let all: Vec<(String, String, Errand, Option<String>, bool)> = self
            .chats
            .iter()
            .filter_map(|c| {
                let e = c.errand.clone()?;
                let at = c.messages.last().map(time).unwrap_or_default();
                Some((c.id.clone(), c.title.clone(), e, Some(at).filter(|a| !a.is_empty()), c.unread))
            })
            .collect();
        for now in if self.has_side() { &[true][..] } else { &[true, false] } {
            let now = *now;
            let rows: Vec<_> = all.iter().filter(|(_, _, e, ..)| e.open == now).collect();
            if rows.is_empty() {
                continue;
            }
            section(ui, if now { "now" } else { "to review" });
            for (id, name, e, at, unread) in rows {
                let (about, color) = match now {
                    true => (self.doing(id), t.accent),
                    false => {
                        let (about, color) = self.about_result(e);
                        (at.iter().fold(about, |all, at| format!("{all} · {at}")), color)
                    }
                };
                let place = Some(&e.project).filter(|p| *p != project).map(|p| format!(" · {}", short(p))).unwrap_or_default();
                let can = self.can_finish(id);
                let sure = self.tasks.confirm.as_deref() == Some(id);
                let buttons = if now { 56.0 } else if sure { 180.0 } else if can { 236.0 } else { 0.0 };
                let (clicked, end) = row(ui, name, &format!("{about}{place}"), color, *unread, buttons);
                if clicked {
                    return self.open_task(id.clone());
                }
                let mut side = ui.new_child(UiBuilder::new().id_salt(("result", id)).max_rect(end).layout(Layout::right_to_left(Align::Center)));
                if now {
                    if button("stop").kind(Kind::Small).named("stop the task").show(&mut side).clicked() {
                        self.stop_task(id);
                    }
                } else if can {
                    self.result_buttons(&mut side, id, e, false);
                }
                if let Some(files) = self.tasks.differs.get(id) {
                    text(ui, both_changed(files), t.small, t.warning);
                }
            }
        }
    }

    fn stop_task(&mut self, id: &str) {
        let open = self.current.replace(id.to_owned());
        self.stop();
        self.current = open;
    }

    /// What happens with the task that is being done.
    fn doing(&self, id: &str) -> String {
        let took = self.tasks.now.as_ref().filter(|n| n.chat == id).map_or(0, |n| n.started.elapsed().as_secs());
        let what = self.preparing(id).unwrap_or_else(|| match &self.active {
            Some(a) if a.chat == id => {
                let steps = if a.used > 0 { format!(" · {}", many(a.used, "step")) } else { String::new() };
                let e = self.chats.iter().find(|c| c.id == id).and_then(|c| c.errand.as_ref());
                let open = e.and_then(|e| e.goal.as_ref()).filter(|g| g.rounds > 0);
                let what = match a.part {
                    Part::Goal => "the model finds out what done means".to_owned(),
                    Part::Judge => "another look with fresh eyes: is it done?".to_owned(),
                    _ if e.is_some_and(|e| e.tries > 0) => "the model repairs what the check has found".to_owned(),
                    _ => match open {
                        Some(g) => format!("the model goes on, round {} of at most {ROUNDS}", g.rounds),
                        None => "the model works".to_owned(),
                    },
                };
                format!("{what}{steps}")
            }
            _ => "waits for another reply".into(),
        });
        format!("{what} · {}", minutes(took))
    }

    fn planned(&mut self, ui: &mut Ui) {
        let t = t();
        if self.tasks.saved.waiting.is_empty() {
            if self.chats.iter().all(|c| c.errand.is_none()) {
                text(ui, "no tasks yet. small ones with a clear end work best, such as “add a test for the empty list”.", t.small, t.muted);
            }
            return;
        }
        section(ui, "waiting");
        let (mut gone, mut up, mut edit, mut save) = (None, None, None, false);
        for (i, p) in self.tasks.saved.waiting.iter_mut().enumerate() {
            if let Some((_, draft)) = self.tasks.editing.as_mut().filter(|(at, _)| *at == i) {
                let r = panel(t.raised, t.line, Margin::symmetric(10, 8)).show(ui, |ui| {
                    egui::TextEdit::multiline(draft)
                        .id(Id::unique("edit task"))
                        .desired_rows(1)
                        .desired_width(f32::INFINITY)
                        .return_key(egui::KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter))
                        .frame(Frame::NONE)
                        .margin(Margin::ZERO)
                        .show(ui)
                        .response
                        .response
                });
                let enter = r.inner.has_focus() && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
                if enter || r.inner.lost_focus() {
                    if !draft.trim().is_empty() {
                        p.text = draft.trim().to_owned();
                    }
                    save = true;
                }
                continue;
            }
            let (r, line) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
            let name = title(&p.text);
            line.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, format!("task {}: {name}", i + 1)));
            let g = elided(ui, &format!("{}  {name}", i + 1), regular(t.text), t.ink, r.width() - 96.0);
            ui.painter().galley(pos2(r.left(), r.center().y - g.size().y / 2.0).round(), g, t.ink);
            ui.interact(r.with_max_x(r.right() - 90.0), Id::unique(("planned", i)), Sense::hover()).on_hover_text(format!("{}\n\n{}", p.text, short(&p.project)));
            let mut side = ui.new_child(UiBuilder::new().id_salt(("planned", i)).max_rect(r).layout(Layout::right_to_left(Align::Center)));
            side.spacing_mut().item_spacing.x = 2.0;
            let n = i + 1;
            if icon_button(Icon::Trash, &format!("remove task {n}")).show(&mut side).clicked() {
                gone = Some(i);
            }
            if icon_button(Icon::Edit, &format!("change task {n}")).show(&mut side).clicked() {
                edit = Some((i, p.text.clone()));
            }
            if i > 0 && icon_button(Icon::Up, &format!("do task {n} earlier")).show(&mut side).clicked() {
                up = Some(i);
            }
        }
        if save {
            self.tasks.editing = None;
        }
        if let Some((i, draft)) = edit {
            ui.memory_mut(|m| m.request_focus(Id::unique("edit task")));
            self.tasks.editing = Some((i, draft));
        }
        if let Some(i) = gone {
            self.tasks.saved.waiting.remove(i);
        }
        if let Some(i) = up {
            self.tasks.saved.waiting.swap(i, i - 1);
        }
        if save || gone.is_some() || up.is_some() {
            self.save_queue();
        }
    }
}

/// The folder among the copies for undo that takes back a kept result. No question has this place.
const KEPT: &str = "1000000";

fn section(ui: &mut Ui, name: &str) {
    ui.add_space(8.0);
    text(ui, name, t().label, t().muted);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0, t().line));
}

/// A task with a line about it, and room for buttons at its end. Returns whether it was clicked.
fn row(ui: &mut Ui, name: &str, about: &str, color: Color32, unread: bool, buttons: f32) -> (bool, Rect) {
    let t = t();
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
    let (r, end) = all.split_left_right_at_x(all.right() - buttons);
    let response = ui.interact(r, ui.next_auto_id(), Sense::click());
    ui.skip_ahead_auto_ids(1);
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, format!("open {name}: {about}")));
    if response.hovered() {
        ui.painter().rect_filled(all.expand2(vec2(8.0, 0.0)), t.radius * 0.6, t.surface);
    }
    let indent = if unread { 12.0 } else { 0.0 };
    if unread {
        ui.painter().circle_filled(pos2(r.left() + 3.0, r.top() + 14.0), 3.0, t.accent);
    }
    for (what, size, color, y, x) in [(name, t.text, t.ink, 14.0, indent), (about, t.small, color, 32.0, 0.0)] {
        let g = elided(ui, what, regular(size), color, r.width() - x - 10.0);
        ui.painter().galley(pos2(r.left() + x, r.top() + y - g.size().y / 2.0).round(), g, color);
    }
    (response.on_hover_cursor(CursorIcon::PointingHand).clicked(), end)
}
