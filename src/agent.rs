//! Runs the `pi` coding agent for Code mode.
//!
//! One process works on one question and ends with it. Its own record of the session is in
//! a file, which the next one continues. It gets settings of its own from Huli, so it knows
//! no other model than the one on this computer.

use crate::app::{Event, Events};
use crate::diff;
use crate::extensions::Offer;
use crate::files::{self, File};
use crate::git;
use crate::{sandbox, server};
use crate::shell;
use crate::store::{Sampling, Thinking, Tool, write};
use crate::undo;
use crate::web;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

const GUARD: &str = include_str!("../assets/guard.ts");
/// What the guard uses to find errors after a change.
const CHECK: &str = include_str!("../assets/check.ts");
/// Reading in the project is free. The guard asks about everything else.
const TOOLS: &str = "read,grep,find,ls,edit,write,bash";
/// All tools the model can have, with a few words for the user.
pub const ABOUT: [(&str, &str); 11] = [
    ("read", "reads a file"),
    ("ls", "lists a folder"),
    ("find", "finds files by their name"),
    ("grep", "searches the text of files"),
    ("edit", "changes a part of a file"),
    ("write", "writes a whole file"),
    ("bash", "runs a command"),
    (HELPER, "gives a side task to another agent, which can only read"),
    (ASK, "asks you something, with answers to choose from"),
    (web::SEARCH, "searches the web"),
    (web::READ, "reads a page of the web"),
];
/// Whether this is a tool of Huli, and not one of an extension.
pub fn is_own(tool: &str) -> bool {
    ABOUT.iter().any(|(name, _)| *name == tool)
}

/// What a tool of an extension was given, one thing in each line.
pub fn input_of(input: &Value) -> String {
    let plain = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_owned);
    let all = input.as_object().into_iter().flatten().map(|(key, v)| format!("{key}: {}", plain(v)));
    all.collect::<Vec<_>>().join("\n")
}

/// Instead of the agent's own instructions, which are long and point to its manual.
const PROMPT: &str = "You are Huli, a coding assistant in the user's project folder. Search with grep or find \
    first, then read only the parts you need. Do not guess what a file contains. A read file shows \
    the number of each line and a tab before it, which are not part of the file. Change files with edit, and use \
    write only for new files. Use bash only for what the other tools cannot do, such as tests: they need no \
    permission. Commands start in the project folder, so they need no cd. The user may be asked before a change or a command, so make few and small ones \
    that fit the task, and do not change anything when only a question was asked. When something is denied, do not \
    look for another way: say what you wanted to do, and stop. When the user asks for a helper, call helper first, \
    without looking yourself: it sees the project, and with changes: true also what is not committed. When a decision is the \
    user's and changes what you do, call ask_user with a few choices. Decide small things yourself. Answer briefly, and name files as path:line.";
/// For a task from the queue.
const ALONE: &str = "You work alone on this task, in a copy of the project that is only yours. Nobody can answer a question, and the \
    user looks at the result later. So do the whole task, decide open points yourself, and do not commit. Commands run without \
    internet, and of the user's files they see only this project. When you have changed something, run the tests that fit, and repair what you broke. End with a short report: what \
    you changed, what you decided, and what you could not do or test.";
/// The error of a turn that the guard has ended.
pub const STUCK: &str = "stopped, because the model repeated the same step again and again";
/// The tool that hands a task to a helper: an agent that starts fresh, can only read, and gives
/// back its answer.
pub const HELPER: &str = "helper";
/// The tool that asks the user a question, with a few answers to choose from.
pub const ASK: &str = "ask_user";
const HELPER_TOOLS: &str = "read,grep,find,ls";
const HELPER_PROMPT: &str = "You are a helper in the user's project folder. Another agent gave you one task. Do it \
    with read, ls, find and grep: you cannot change or run anything. Search first, then read only the parts you need, \
    and do not guess. A read file shows the number of each line and a tab before it, which are not part of the file. \
    Your last message is all that the other agent gets. Give only what was asked for, in at most 15 lines, name files \
    as path:line, and say what you could not find.";
/// More of a helper's answer is not worth the room.
const LONGEST_ANSWER: usize = 8_000;

/// The answer of a helper, cut when it is far too long.
pub fn answer_of_helper(text: &str) -> String {
    cut_to(text.trim().to_owned(), LONGEST_ANSWER, false)
}

/// The answer when the user gives none.
pub const SKIPPED: &str = "The user skipped this question. Decide yourself, and say what you took.";
/// More choices are not shown.
const MOST_CHOICES: usize = 8;

/// How long the agent may take to start, and to end after it was asked to.
const START: Duration = Duration::from_secs(30);
const END: Duration = Duration::from_secs(5);
/// More of a tool's output than this is not kept. The model still got all of it.
const LONGEST_OUTPUT: usize = 20_000;

#[derive(Clone, Debug)]
pub enum Task {
    Ask { text: String, files: Vec<File> },
    /// Summarize the older messages, with this wish for it.
    Compact(String),
}

/// Everything one run needs.
#[derive(Clone, Debug)]
pub struct Job {
    pub command: PathBuf,
    pub folder: PathBuf,
    /// The agent's record of the session.
    pub session: PathBuf,
    /// Where its settings are.
    pub home: PathBuf,
    pub skills: Vec<PathBuf>,
    /// Where the files of the messages are.
    pub files: PathBuf,
    pub port: u16,
    pub model: String,
    pub images: bool,
    pub ctx: u64,
    /// Summarize when the context is this full, in percent. 0 is never.
    pub auto_compact: u32,
    pub thinking: Thinking,
    pub thinking_budget: u32,
    pub temperature: f32,
    pub sampling: Sampling,
    /// Offer the tools for the web, which ask Huli to do the work.
    pub web: bool,
    /// Tools of extensions, which ask Huli too.
    pub tools: Vec<Offer>,
    /// What the user wants the model to know, to follow the instructions.
    pub memory: String,
    /// Nobody is there to answer: this is a task from the queue.
    pub alone: bool,
    /// Look for new errors after each change, and tell the model.
    pub check: bool,
    /// This is a helper, which can only read and leaves no record.
    pub helper: bool,
    /// Add the changes that are not committed to the task.
    pub changes: bool,
    /// Where the files go as they were, before the agent changes them.
    pub undo: Option<PathBuf>,
    pub task: Task,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    /// The model starts to write a message.
    Message,
    Thinking(String),
    Text(String),
    /// Another paragraph of the text starts.
    Paragraph,
    /// The model starts to write what this tool should do.
    Calling(String),
    /// Another piece of that.
    Piece,
    /// The message is complete.
    Written { tokens: u64, context: u64, cut: bool, error: Option<String> },
    /// A tool starts, or has ended.
    Tool(Tool),
    /// What a tool has put out so far, and its number of lines.
    Output(String, String, usize),
    /// The agent may only go on after an answer.
    Ask(Box<Question>),
    Compacting,
    /// The model has got the next message that the user wrote meanwhile.
    Steered,
    /// A summary replaced the older messages, or that failed.
    Compacted(Result<(String, u64), String>),
    /// The process has ended.
    Done(Option<String>),
}

/// The answer to a [`Question`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Allow,
    /// Allow a command, without internet and with write access only to the project.
    Sandbox,
    Deny,
    /// Not now, because the model only makes a plan.
    Plan,
}

/// Something the agent wants to do. Nothing happens before the answer.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Question {
    /// The number to answer to.
    #[serde(skip)]
    pub id: String,
    pub huli: String,
    pub tool: String,
    /// The use of the tool it is about.
    pub call: String,
    pub input: Value,
    /// Where the file really is, with links followed.
    pub path: String,
    /// The same as the user knows it: inside the project without its folder.
    pub name: String,
    pub exists: bool,
    pub outside: bool,
    /// Inside the folder where git keeps its own files, which can hold commands.
    pub git: bool,
    /// The text that "write" replaces.
    pub before: Option<String>,
    /// The line where each part of an "edit" starts, or 0.
    pub at: Vec<usize>,
    /// A helper wants this, not the agent itself.
    #[serde(skip)]
    pub helper: bool,
    /// Whether the user or a search has named this page before.
    #[serde(skip)]
    pub known: bool,
    /// What changes in the file, or the command.
    #[serde(skip)]
    pub lines: Vec<diff::Line>,
}

impl Question {
    /// The wish of a chat to use a tool for the web.
    pub fn online(tool: &Tool) -> Self {
        let q = Self { id: tool.id.clone(), tool: tool.name.clone(), call: tool.id.clone(), input: tool.args.clone(), ..Default::default() };
        q.shown()
    }

    fn read(id: String, text: &str) -> Option<Self> {
        let mut q: Self = serde_json::from_str(text).ok()?;
        if q.huli != "ask" {
            return None;
        }
        q.id = id;
        Some(q.shown())
    }

    /// With the lines that show what it is about.
    fn shown(self) -> Self {
        let mut q = self;
        let get = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        match q.tool.as_str() {
            "bash" => q.lines = get(&q.input["command"]).split('\n').map(|l| (' ', l.to_owned())).collect(),
            HELPER => q.lines = vec![(' ', get(&q.input["task"]))],
            web::SEARCH => q.lines = vec![(' ', get(&q.input["query"]))],
            web::READ => q.lines = vec![(' ', get(&q.input["url"]))],
            "write" => q.lines = diff::lines(q.before.as_deref().unwrap_or(""), &get(&q.input["content"])),
            "edit" => {
                for (i, e) in q.input["edits"].as_array().into_iter().flatten().enumerate() {
                    let mut part = diff::lines(&get(&e["oldText"]), &get(&e["newText"]));
                    diff::place(&mut part, q.at.get(i).copied().unwrap_or(0));
                    q.lines.extend(part);
                }
            }
            // A tool of an extension, which may have no input at all.
            tool if !is_own(tool) => {
                q.lines = input_of(&q.input).lines().map(|l| (' ', l.to_owned())).collect();
                return q;
            }
            _ => return q,
        }
        if q.lines.is_empty() || q.lines.iter().all(|l| l.0 == '…' || l.1.is_empty()) {
            // Never ask without showing what it is about.
            q.lines = format!("{:#}", q.input).lines().map(|l| (' ', l.to_owned())).collect();
        }
        q
    }

    /// The answers that the model offers.
    pub fn choices(&self) -> Vec<&str> {
        let all = self.input["choices"].as_array().into_iter().flatten().filter_map(Value::as_str);
        all.map(str::trim).filter(|c| !c.is_empty()).take(MOST_CHOICES).collect()
    }

    /// What "allow for this session" would cover: all edits in the project, or exactly
    /// this command or place. Nothing for edits in other places.
    pub fn scope(&self) -> Option<String> {
        match self.tool.as_str() {
            "edit" | "write" if self.outside || self.git => None,
            "edit" | "write" => Some("edits".into()),
            "bash" => Some(format!("bash {}", self.input)),
            ASK => None,
            web::SEARCH => Some("search".into()),
            web::READ => web::host(self.input["url"].as_str()?).map(|h| format!("pages of {h}")),
            tool => Some(format!("{tool} {}", self.path)),
        }
    }
}

enum In {
    Line(String),
    Answer(String, Answer),
    /// The user writes while the agent works.
    Steer(String, Vec<File>),
    /// What a tool of Huli brought.
    Result(String, Result<String, String>),
    Stop,
    /// The agent closed its output.
    Closed,
}

/// A running agent. Dropping it ends the process.
pub struct Agent(Sender<In>);

impl Agent {
    pub fn start(id: u64, mut job: Job, events: Events) -> Self {
        // The agent runs in the project folder, where another path would mean something else.
        for path in [&mut job.session, &mut job.home].into_iter().chain(&mut job.skills) {
            if let Ok(full) = std::path::absolute(&*path) {
                *path = full;
            }
        }
        job.undo = job.undo.and_then(|p| std::path::absolute(p).ok());
        let (tx, rx) = channel();
        let lines = tx.clone();
        std::thread::spawn(move || {
            let end = run(&job, lines, &rx, &|u| events.send(Event::Agent(id, u))).err();
            events.send(Event::Agent(id, Update::Done(end)));
        });
        Self(tx)
    }

    pub fn answer(&self, id: String, answer: Answer) {
        let _ = self.0.send(In::Answer(id, answer));
    }

    /// Gives the model a message before its next step. [`Update::Steered`] tells when it has it.
    pub fn steer(&self, text: String, files: Vec<File>) {
        let _ = self.0.send(In::Steer(text, files));
    }

    /// Hands over what a tool for the web brought.
    pub fn result(&self, id: String, result: Result<String, String>) {
        let _ = self.0.send(In::Result(id, result));
    }

    /// Ends the work, and with it a tool that is running. `Update::Done` follows.
    pub fn stop(&self) {
        let _ = self.0.send(In::Stop);
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run(job: &Job, lines: Sender<In>, rx: &Receiver<In>, send: &dyn Fn(Update)) -> Result<(), String> {
    prepare(job).map_err(|e| format!("cannot write the settings of the agent: {e}"))?;
    let log = job.home.join(if job.helper { "helper.log" } else { "agent.log" });
    // A command could leave the process group of the agent, but not this scope.
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let scope = SYSTEMD.iter().all(|p| installed(p)).then(|| format!("huli-agent-{}-{number}.scope", std::process::id()));
    let mut child = spawn(job, &log, scope.as_deref())?;
    let mut stdin = child.stdin.take();
    let out = child.stdout.take();
    std::thread::spawn(move || {
        // Only a line feed ends a record, so this must not split on other line ends.
        let mut out = BufReader::new(out.expect("the output is piped"));
        let mut line = Vec::new();
        while out.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            if lines.send(In::Line(String::from_utf8_lossy(&line).into_owned())).is_err() {
                return;
            }
            line.clear();
        }
        let _ = lines.send(In::Closed);
    });
    let result = follow(job, &mut stdin, rx, send);
    // Without its input the agent ends, and with it what it started.
    drop(stdin);
    let status = wait(&mut child);
    if let Some(scope) = scope {
        // Whatever a command left running ends here.
        let _ = Command::new("systemctl").args(["--user", "stop", &scope]).stderr(Stdio::null()).status();
    }
    match result {
        Err(e) if e.is_empty() => {
            // The first line names the cause, the last ones only give hints.
            let text = fs::read_to_string(&log).unwrap_or_default();
            let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("no output").trim();
            let line: String = line.chars().take(300).collect();
            Err(format!("the agent ended early ({}): {line}", status.map_or("killed".into(), |s| s.to_string())))
        }
        r => r,
    }
}

fn wait(child: &mut Child) -> Option<std::process::ExitStatus> {
    let start = Instant::now();
    while start.elapsed() < END {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    None
}

/// Writes the agent's settings. The only model it knows is the one on this computer.
fn prepare(job: &Job) -> std::io::Result<()> {
    let mut model = json!({
        "id": job.model,
        "reasoning": true,
        "thinkingLevelMap": Thinking::ALL.iter().map(|l| (l.name(), l.name().into())).collect::<Map<String, Value>>(),
        "input": if job.images { json!(["text", "image"]) } else { json!(["text"]) },
        "contextWindow": job.ctx,
        "samplingParams": server::parameters(job.temperature, job.thinking, job.thinking_budget, &job.sampling),
    });
    let longest = job.ctx / 4;
    model["maxTokens"] = if job.sampling.max_tokens > 0 { job.sampling.max_tokens as u64 } else { longest }.into();
    let models = json!({"providers": {"huli": {
        "baseUrl": format!("http://127.0.0.1:{}/v1", job.port),
        "api": "openai-completions",
        "apiKey": "local",
        "compat": {"supportsDeveloperRole": false, "supportsReasoningEffort": true, "maxTokensField": "max_tokens"},
        "models": [model],
    }}});
    let settings = json!({
        "compaction": {
            "enabled": job.auto_compact > 0,
            "reserveTokens": job.ctx * (100 - job.auto_compact.min(100)) as u64 / 100,
            // Someone who asks for it wants room now.
            "keepRecentTokens": if matches!(job.task, Task::Compact(_)) { job.ctx / 64 } else { job.ctx / 8 },
        },
        "cacheWarming": "off",
        "defaultProjectTrust": "never",
    });
    write(&job.home.join("models.json"), models.to_string().as_bytes())?;
    write(&job.home.join("settings.json"), settings.to_string().as_bytes())?;
    write(&job.home.join("check.ts"), CHECK.as_bytes())?;
    write(&job.home.join("guard.ts"), GUARD.as_bytes())?;
    // The agent looks here for its search programs first. Git's own files only fill the results.
    for (name, without) in [("fd", "--exclude=.git"), ("rg", "--glob=!.git")] {
        if let Some(program) = find(name) {
            let script = format!("#!/bin/sh\nexec '{}' {without} \"$@\"\n", program.display());
            let path = job.home.join("bin").join(name);
            write(&path, script.as_bytes())?;
            fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
        }
    }
    fs::create_dir_all(job.session.parent().unwrap_or(&job.home))
}

const SYSTEMD: [&str; 2] = ["systemd-run", "systemctl"];

pub fn installed(program: &str) -> bool {
    find(program).is_some()
}

/// Whether this command can be run: a name, or the path of a file.
pub fn is_there(command: &Path) -> bool {
    if command.components().count() == 1 { installed(&command.to_string_lossy()) } else { command.is_file() }
}

fn find(program: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|dir| dir.join(program)).find(|p| p.is_file())
}

fn spawn(job: &Job, log: &Path, scope: Option<&str>) -> Result<Child, String> {
    if !job.folder.is_dir() {
        return Err(format!("the folder {} is not there", job.folder.display()));
    }
    let log = fs::File::create(log).map_err(|e| format!("cannot write {}: {e}", log.display()))?;
    let missing = || format!("Code mode needs the pi coding agent, and “{}” is not installed", job.command.display());
    if !is_there(&job.command) {
        return Err(missing());
    }
    let mut c = match scope {
        Some(scope) => {
            let mut c = Command::new(SYSTEMD[0]);
            c.args(["--user", "--scope", "--quiet", "--collect", "--expand-environment=no", "-p", "TimeoutStopSec=2s"]);
            c.arg(format!("--unit={scope}")).arg("--").arg(&job.command);
            c
        }
        None => Command::new(&job.command),
    };
    let (mut tools, mut prompt) = match job.helper {
        true => (HELPER_TOOLS.to_owned(), HELPER_PROMPT.to_owned()),
        false => (format!("{TOOLS},{HELPER},{ASK}"), format!("{PROMPT}\n\n{}", python(&job.folder))),
    };
    if job.web {
        tools += &format!(",{},{}", web::SEARCH, web::READ);
        prompt += &format!("\n\n{}", web::instructions());
    }
    if !job.tools.is_empty() {
        job.tools.iter().for_each(|t| tools += &format!(",{}", t.name));
        let all: Vec<Value> = job.tools.iter().map(|t| json!({"name": t.name, "about": t.about(), "input": t.schema()})).collect();
        c.env("HULI_TOOLS", json!(all).to_string());
    }
    if job.alone {
        prompt += &format!("\n\n{ALONE}");
        c.env("HULI_ALONE", "1");
    }
    if installed("bwrap") {
        c.env("HULI_SANDBOX", json!(sandbox::hide(&job.folder)).to_string());
    }
    if job.check && !job.helper {
        // Without the sandbox only what runs no code of the project.
        c.env("HULI_CHECK", if installed("bwrap") { "sandbox" } else { "plain" });
    }
    prompt += &job.memory;
    c.args(["--mode", "rpc", "--offline", "--provider", "huli", "--tools", &tools])
        .args(["--no-extensions", "--no-mcp", "--no-skills", "--no-prompt-templates", "--no-themes", "--no-approve"])
        .args(["--model", &job.model, "--thinking", &job.thinking.name()])
        .args(["--system-prompt", &prompt])
        .arg("--agent-dir")
        .arg(&job.home)
        .arg("--extension")
        .arg(job.home.join("guard.ts"));
    match job.helper {
        true => c.arg("--no-session"),
        false => c.arg("--session").arg(&job.session),
    };
    for folder in job.skills.iter().filter(|f| f.is_dir()) {
        c.arg("--skill").arg(folder);
    }
    if let Some(dir) = &job.undo {
        dir.parent().into_iter().for_each(undo::prune);
        c.env("HULI_UNDO", dir);
    }
    c.current_dir(&job.folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(log)
        .spawn()
        .map_err(|e| format!("cannot start {}: {e}", job.command.display()))
}

/// Follows the agent until it is done. An empty error means that it ended by itself.
fn follow(job: &Job, stdin: &mut Option<ChildStdin>, rx: &Receiver<In>, send: &dyn Fn(Update)) -> Result<(), String> {
    let mut tell = |v: Value| match stdin {
        Some(s) => writeln!(s, "{v}").map_err(|_| String::new()),
        None => Err(String::new()),
    };
    let mut asked = false;
    let mut deadline = Some(Instant::now() + START);
    let mut stopping = false;
    let mut end = Ok(());
    // Messages for the agent wait until it has begun with the question.
    let (mut begun, mut early) = (false, Vec::new());
    loop {
        let wait = deadline.map_or(Duration::from_secs(3600), |d| d.saturating_duration_since(Instant::now()));
        let line = match rx.recv_timeout(wait) {
            Ok(In::Line(l)) => l,
            // Nothing was asked yet, or it does not answer: just end it.
            Ok(In::Stop) if !asked => return Ok(()),
            Ok(In::Stop) if stopping => continue,
            Ok(In::Stop) => {
                stopping = true;
                deadline = Some(Instant::now() + END);
                tell(json!({"type": "clear_queue"}))?;
                tell(json!({"type": "abort"}))?;
                continue;
            }
            Ok(In::Steer(text, files)) => {
                let message = message("steer", &text, &files, "", job);
                match begun {
                    true => tell(message)?,
                    false => early.push(message),
                }
                continue;
            }
            Ok(In::Answer(id, answer)) => {
                let value = match answer {
                    Answer::Allow if !stopping => "allow",
                    Answer::Sandbox if !stopping => "sandbox",
                    Answer::Plan if !stopping => "plan",
                    _ => "deny",
                };
                tell(json!({"type": "extension_ui_response", "id": id, "value": value}))?;
                continue;
            }
            Ok(In::Result(id, result)) => {
                let value = match result {
                    Ok(text) => json!({"text": text}),
                    Err(e) => json!({"error": e}),
                };
                tell(json!({"type": "extension_ui_response", "id": id, "value": value.to_string()}))?;
                continue;
            }
            Err(RecvTimeoutError::Timeout) if deadline.is_none() => continue,
            Err(RecvTimeoutError::Timeout) if stopping => return end,
            Err(RecvTimeoutError::Timeout) => return Err("the agent did not start in time".into()),
            _ if stopping => return end,
            _ => return Err(String::new()),
        };
        let Ok(r) = serde_json::from_str::<Record>(&line) else { continue };
        match r.kind.as_str() {
            // The guard is in place. Without it nothing is ever asked.
            "extension_ui_request" if !asked && r.status_key == "huli" && r.status_text == "ready" => {
                asked = true;
                deadline = None;
                tell(ask(job))?;
            }
            // The guard refuses a step that was done again and again, and the model still wants it.
            "extension_ui_request" if !stopping && r.status_key == "huli" && r.status_text == "stuck" => {
                end = Err(STUCK.into());
                stopping = true;
                deadline = Some(Instant::now() + END);
                tell(json!({"type": "abort"}))?;
            }
            "extension_ui_request" if r.method == "select" || r.method == "input" => match Question::read(r.id.clone(), &r.title) {
                Some(q) => send(Update::Ask(Box::new(q))),
                None => tell(json!({"type": "extension_ui_response", "id": r.id, "cancelled": true}))?,
            },
            "message_start" if r.message.role == "user" && !begun => {
                begun = true;
                std::mem::take(&mut early).into_iter().try_for_each(&mut tell)?;
            }
            "message_start" if r.message.role == "user" => send(Update::Steered),
            "extension_error" => return Err(format!("the guard of the agent failed: {}", r.error)),
            "response" if !r.success && r.command == "compact" => {
                send(Update::Compacted(Err(r.error)));
                return Ok(());
            }
            "response" if !r.success && r.command == "prompt" => return Err(r.error),
            "response" if r.command == "compact" => return Ok(()),
            "agent_settled" => return end,
            _ => update(r).into_iter().for_each(send),
        }
    }
}

fn message(kind: &str, text: &str, files: &[File], more: &str, job: &Job) -> Value {
    let (mut text, media) = files::read_all(text, files, &job.files);
    // Its commands run in the project, so they find the tables where Huli has them.
    for (place, name) in files.iter().flat_map(|f| f.tables(&job.files)) {
        text = text.replace(&name, &place.display().to_string());
    }
    let images: Vec<Value> =
        media.into_iter().map(|(mime, data)| json!({"type": "image", "data": data, "mimeType": mime})).collect();
    json!({"type": kind, "message": text + more, "images": images})
}

/// What the model has to know about Python in this project. The guard makes the commands use it.
fn python(folder: &Path) -> String {
    let Some(env) = shell::venv(folder) else {
        return "When a task needs Python packages, or the user wants an environment for them, make it in the project \
            with python -m venv .venv. Every command after that uses it. Never install packages outside of it."
            .into();
    };
    let install = if env.join("bin/pip").exists() { "pip" } else { "uv pip" };
    let name = env.strip_prefix(folder).unwrap_or(&env).display();
    format!(
        "The Python environment in {name} is active in every command, so python is the one of it. Install packages with \
        {install} install, and never outside of it."
    )
}

fn ask(job: &Job) -> Value {
    match &job.task {
        Task::Ask { text, files } => {
            let changes = if job.changes { format!("\n\n{}", git::changes(&job.folder)) } else { String::new() };
            message("prompt", text, files, &changes, job)
        }
        Task::Compact(wish) if wish.is_empty() => json!({"type": "compact"}),
        Task::Compact(wish) => json!({"type": "compact", "customInstructions": wish}),
    }
}

/// The parts of the agent's records that Huli uses.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Record {
    #[serde(rename = "type")]
    kind: String,
    id: String,
    method: String,
    title: String,
    status_key: String,
    status_text: String,
    command: String,
    success: bool,
    #[serde(deserialize_with = "text")]
    error: String,
    #[serde(deserialize_with = "text")]
    error_message: String,
    assistant_message_event: Delta,
    message: Written,
    tool_call_id: String,
    tool_name: String,
    args: Value,
    result: Value,
    partial_result: Value,
    is_error: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Delta {
    #[serde(rename = "type")]
    kind: String,
    #[serde(deserialize_with = "text")]
    delta: String,
    #[serde(rename = "toolName", deserialize_with = "text")]
    tool: String,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Written {
    role: String,
    stop_reason: String,
    #[serde(deserialize_with = "text")]
    error_message: String,
    usage: Usage,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Usage {
    output: u64,
    total_tokens: u64,
}

/// A text, or nothing for any other value.
fn text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Value::deserialize(d)?.as_str().unwrap_or_default().to_owned())
}

fn update(r: Record) -> Option<Update> {
    let writes = r.message.role == "assistant";
    match r.kind.as_str() {
        "message_start" if writes => Some(Update::Message),
        "message_update" => match r.assistant_message_event.kind.as_str() {
            "thinking_delta" => Some(Update::Thinking(r.assistant_message_event.delta)),
            "text_delta" => Some(Update::Text(r.assistant_message_event.delta)),
            "text_start" => Some(Update::Paragraph),
            "toolcall_start" => Some(Update::Calling(r.assistant_message_event.tool)),
            "toolcall_delta" => Some(Update::Piece),
            _ => None,
        },
        "message_end" if writes => {
            let m = r.message;
            Some(Update::Written {
                tokens: m.usage.output,
                context: m.usage.total_tokens,
                cut: m.stop_reason == "length",
                error: (m.stop_reason == "error").then_some(m.error_message),
            })
        }
        "tool_execution_start" => {
            Some(Update::Tool(Tool { id: r.tool_call_id, name: r.tool_name, args: r.args, ..Default::default() }))
        }
        "tool_execution_update" => {
            let (output, lines) = output(&r.partial_result, true);
            (lines > 0).then_some(Update::Output(r.tool_call_id, output, lines))
        }
        "tool_execution_end" => {
            let (output, lines) = output(&r.result, r.tool_name == "bash");
            let check = r.result["details"]["check"].as_str().unwrap_or_default().to_owned();
            let errors = r.result["details"]["errors"].as_u64().unwrap_or(0) as usize;
            Some(Update::Tool(Tool { id: r.tool_call_id, name: r.tool_name, output, lines, failed: r.is_error, done: true, check, errors, ..Default::default() }))
        }
        "compaction_start" => Some(Update::Compacting),
        "compaction_end" => {
            let summary = r.result["summary"].as_str();
            Some(Update::Compacted(match summary {
                Some(s) => Ok((s.to_owned(), r.result["estimatedTokensAfter"].as_u64().unwrap_or(0))),
                None if r.error_message.is_empty() => Err("stopped".into()),
                None => Err(r.error_message),
            }))
        }
        _ => None,
    }
}

/// The text a tool returned, cut to what is worth keeping, and its number of lines. An edit
/// returns what it changed.
fn output(result: &Value, end: bool) -> (String, usize) {
    if let Some(patch) = result["details"]["patch"].as_str() {
        return (cut(patch.to_owned(), false), patch.lines().count());
    }
    let parts = result["content"].as_array().map_or(&[][..], |a| a);
    let mut all = String::new();
    for p in parts {
        if !all.is_empty() {
            all.push('\n');
        }
        all += p["text"].as_str().unwrap_or("[a picture]");
    }
    let lines = all.lines().count();
    (cut(all, end), lines)
}

/// Keeps the start of a long text, or its end.
pub fn cut(s: String, end: bool) -> String {
    cut_to(s, LONGEST_OUTPUT, end)
}

pub fn cut_to(mut s: String, longest: usize, end: bool) -> String {
    if s.len() > longest {
        if end {
            s = "…\n".to_owned() + &s[s.ceil_char_boundary(s.len() - longest)..];
        } else {
            s.truncate(s.floor_char_boundary(longest));
            s += "\n…";
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &str) -> Option<Update> {
        update(serde_json::from_str(line).unwrap())
    }

    #[test]
    fn every_tool_is_explained() {
        let mut given: Vec<&str> = TOOLS.split(',').chain([HELPER, ASK, web::SEARCH, web::READ]).collect();
        let mut told: Vec<&str> = ABOUT.iter().map(|(name, _)| *name).collect();
        given.sort_unstable();
        told.sort_unstable();
        assert_eq!(given, told);
    }

    #[test]
    fn understands_the_records_of_pi() {
        assert_eq!(read(r#"{"type":"message_start","message":{"role":"assistant","content":[]}}"#), Some(Update::Message));
        assert_eq!(read(r#"{"type":"message_start","message":{"role":"toolResult"}}"#), None);
        assert_eq!(
            read(r#"{"type":"message_update","usage":{},"assistantMessageEvent":{"type":"text_delta","contentIndex":0,"delta":"a\u2028b"}}"#),
            Some(Update::Text("a\u{2028}b".into()))
        );
        assert_eq!(
            read(r#"{"type":"message_update","assistantMessageEvent":{"type":"toolcall_end","toolCall":{"name":"read"}}}"#),
            None
        );
        assert_eq!(
            read(r#"{"type":"message_update","assistantMessageEvent":{"type":"toolcall_start","contentIndex":1,"id":"1","toolName":"write"}}"#),
            Some(Update::Calling("write".into()))
        );
        assert_eq!(
            read(r#"{"type":"message_end","message":{"role":"assistant","stopReason":"error","errorMessage":"full","usage":{"output":3,"totalTokens":9}}}"#),
            Some(Update::Written { tokens: 3, context: 9, cut: false, error: Some("full".into()) })
        );
        let done = read(r#"{"type":"tool_execution_end","toolCallId":"1","toolName":"ls","result":{"content":[{"type":"text","text":"a\nb"}]},"isError":false}"#);
        let Some(Update::Tool(t)) = done else { panic!() };
        assert_eq!((t.output.as_str(), t.lines, t.done, t.failed), ("a\nb", 2, true, false));
        assert_eq!(
            read(r#"{"type":"tool_execution_update","toolCallId":"1","toolName":"bash","partialResult":{"content":[{"type":"text","text":"a\nb"}]}}"#),
            Some(Update::Output("1".into(), "a\nb".into(), 2))
        );
        assert_eq!(read(r#"{"type":"tool_execution_update","toolCallId":"1","partialResult":{"content":[]}}"#), None);
        assert_eq!(
            read(r#"{"type":"compaction_end","reason":"threshold","result":{"summary":"s","estimatedTokensAfter":70}}"#),
            Some(Update::Compacted(Ok(("s".into(), 70))))
        );
        assert_eq!(read(r#"{"type":"compaction_end","aborted":true}"#), Some(Update::Compacted(Err("stopped".into()))));
    }

    #[test]
    fn long_output_is_cut_between_characters() {
        let (s, lines) = output(&json!({"content": [{"type": "text", "text": "ä\n".repeat(20_000)}]}), false);
        assert!(s.len() <= LONGEST_OUTPUT + 4 && s.ends_with('…'));
        assert_eq!(lines, 20_000);
        assert!(cut("ä".repeat(20_000) + "end", true).ends_with("end"));
    }

    #[test]
    fn a_session_allows_only_what_was_shown() {
        let ask = |v: Value| Question::read("7".into(), &v.to_string()).unwrap();
        let q = ask(json!({"huli": "ask", "tool": "edit", "path": "/p/a", "input": {"edits": [{"oldText": "a\nb", "newText": "a\nc"}]}}));
        assert_eq!(q.lines, [('…', "".into()), (' ', "a".into()), ('-', "b".into()), ('+', "c".into())]);
        assert_eq!(q.scope().as_deref(), Some("edits"));
        let q = ask(json!({"huli": "ask", "tool": "edit", "at": [7], "input": {"edits": [{"oldText": "a", "newText": "b"}, {"oldText": "", "newText": ""}]}}));
        assert_eq!(q.lines, [('…', "7".into()), ('-', "a".into()), ('+', "b".into())]);
        let q = ask(json!({"huli": "ask", "tool": "edit", "at": [7], "input": {"edits": [{"oldText": "same", "newText": "same"}]}}));
        assert!(q.lines.iter().any(|l| l.1.contains("same")), "something is always shown");
        assert_eq!(ask(json!({"huli": "ask", "tool": "write", "outside": true})).scope(), None);
        assert_eq!(ask(json!({"huli": "ask", "tool": "edit", "git": true})).scope(), None);
        let command = |c: &str| ask(json!({"huli": "ask", "tool": "bash", "input": {"command": c}})).scope();
        assert_eq!(command("ls"), command("ls"));
        assert_ne!(command("ls"), command("ls "));
        assert_ne!(command("ls"), Some("edits".into()));
        assert_eq!(Question::read("1".into(), "Pick one"), None);
    }
}
