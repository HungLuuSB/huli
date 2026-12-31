//! Runs the `pi` coding agent for Code mode.
//!
//! One process works on one question and ends with it. Its own record of the session is in
//! a file, which the next one continues. It gets settings of its own from Huli, so it knows
//! no other model than the one on this computer.

use crate::app::{Event, Events};
use crate::files::{self, File};
use crate::server;
use crate::store::{Sampling, Thinking, Tool, write};
use serde::Deserialize;
use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

const GUARD: &str = include_str!("../assets/guard.ts");
/// The tools for now: they only read.
const TOOLS: &str = "read,grep,find,ls";
/// Instead of the agent's own instructions, which are long and point to its manual.
const PROMPT: &str = "You are Huli, a coding assistant in the user's project folder. You have tools that read \
    the project. You cannot change files or run commands: when a change is wanted, show it as code and say where \
    it belongs. Search with grep or find first, then read only the parts you need. Do not guess what a file \
    contains. Answer briefly, and name files as path:line.";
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
    pub skills: PathBuf,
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
    /// The message is complete.
    Written { tokens: u64, context: u64, cut: bool, error: Option<String> },
    /// A tool starts, or has ended.
    Tool(Tool),
    Compacting,
    /// A summary replaced the older messages, or that failed.
    Compacted(Result<(String, u64), String>),
    /// The process has ended.
    Done(Option<String>),
}

enum In {
    Line(String),
    Stop,
    /// The agent closed its output.
    Closed,
}

/// A running agent. Dropping it ends the process.
pub struct Agent(Sender<In>);

impl Agent {
    pub fn start(id: u64, mut job: Job, events: Events) -> Self {
        // The agent runs in the project folder, where another path would mean something else.
        for path in [&mut job.session, &mut job.home, &mut job.skills] {
            if let Ok(full) = std::path::absolute(&*path) {
                *path = full;
            }
        }
        let (tx, rx) = channel();
        let lines = tx.clone();
        std::thread::spawn(move || {
            let end = run(&job, lines, &rx, &|u| events.send(Event::Agent(id, u))).err();
            events.send(Event::Agent(id, Update::Done(end)));
        });
        Self(tx)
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
    let log = job.home.join("agent.log");
    let mut child = spawn(job, &log)?;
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
        "thinkingLevelMap": {
            "off": "off", "minimal": null, "low": "low", "medium": null, "high": "high", "xhigh": "xhigh",
        },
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
    write(&job.home.join("guard.ts"), GUARD.as_bytes())?;
    fs::create_dir_all(job.session.parent().unwrap_or(&job.home))
}

fn spawn(job: &Job, log: &std::path::Path) -> Result<Child, String> {
    if !job.folder.is_dir() {
        return Err(format!("the folder {} is not there", job.folder.display()));
    }
    let log = fs::File::create(log).map_err(|e| format!("cannot write {}: {e}", log.display()))?;
    let mut c = Command::new(&job.command);
    c.args(["--mode", "rpc", "--offline", "--provider", "huli", "--tools", TOOLS])
        .args(["--no-extensions", "--no-mcp", "--no-skills", "--no-prompt-templates", "--no-themes", "--no-approve"])
        .args(["--model", &job.model, "--thinking", &job.thinking.name()])
        .args(["--system-prompt", PROMPT])
        .arg("--agent-dir")
        .arg(&job.home)
        .arg("--extension")
        .arg(job.home.join("guard.ts"))
        .arg("--session")
        .arg(&job.session);
    if job.skills.is_dir() {
        c.arg("--skill").arg(&job.skills);
    }
    c.current_dir(&job.folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(log)
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => {
                format!("Code mode needs the pi coding agent, and “{}” is not installed", job.command.display())
            }
            _ => format!("cannot start {}: {e}", job.command.display()),
        })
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
                tell(json!({"type": "abort"}))?;
                continue;
            }
            Err(RecvTimeoutError::Timeout) if deadline.is_none() => continue,
            Err(RecvTimeoutError::Timeout) if stopping => return Ok(()),
            Err(RecvTimeoutError::Timeout) => return Err("the agent did not start in time".into()),
            _ if stopping => return Ok(()),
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
            "extension_error" => return Err(format!("the guard of the agent failed: {}", r.error)),
            "response" if !r.success && r.command == "compact" => {
                send(Update::Compacted(Err(r.error)));
                return Ok(());
            }
            "response" if !r.success && r.command == "prompt" => return Err(r.error),
            "response" if r.command == "compact" => return Ok(()),
            "agent_settled" => return Ok(()),
            _ => update(r).into_iter().for_each(send),
        }
    }
}

fn ask(job: &Job) -> Value {
    match &job.task {
        Task::Ask { text, files } => {
            let (text, media) = files::read_all(text, files, &job.files);
            let images: Vec<Value> =
                media.into_iter().map(|(mime, data)| json!({"type": "image", "data": data, "mimeType": mime})).collect();
            json!({"type": "prompt", "message": text, "images": images})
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
    is_error: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Delta {
    #[serde(rename = "type")]
    kind: String,
    #[serde(deserialize_with = "text")]
    delta: String,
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
        "tool_execution_end" => {
            let (output, lines) = output(&r.result);
            Some(Update::Tool(Tool { id: r.tool_call_id, name: r.tool_name, output, lines, failed: r.is_error, done: true, ..Default::default() }))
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

/// The text a tool returned, cut to what is worth keeping, and its number of lines.
fn output(result: &Value) -> (String, usize) {
    let parts = result["content"].as_array().map_or(&[][..], |a| a);
    let mut all = String::new();
    for p in parts {
        if !all.is_empty() {
            all.push('\n');
        }
        all += p["text"].as_str().unwrap_or("[a picture]");
    }
    let lines = all.lines().count();
    if all.len() > LONGEST_OUTPUT {
        all.truncate(all.floor_char_boundary(LONGEST_OUTPUT));
        all += "\n…";
    }
    (all, lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &str) -> Option<Update> {
        update(serde_json::from_str(line).unwrap())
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
            read(r#"{"type":"message_end","message":{"role":"assistant","stopReason":"error","errorMessage":"full","usage":{"output":3,"totalTokens":9}}}"#),
            Some(Update::Written { tokens: 3, context: 9, cut: false, error: Some("full".into()) })
        );
        let done = read(r#"{"type":"tool_execution_end","toolCallId":"1","toolName":"ls","result":{"content":[{"type":"text","text":"a\nb"}]},"isError":false}"#);
        let Some(Update::Tool(t)) = done else { panic!() };
        assert_eq!((t.output.as_str(), t.lines, t.done, t.failed), ("a\nb", 2, true, false));
        assert_eq!(
            read(r#"{"type":"compaction_end","reason":"threshold","result":{"summary":"s","estimatedTokensAfter":70}}"#),
            Some(Update::Compacted(Ok(("s".into(), 70))))
        );
        assert_eq!(read(r#"{"type":"compaction_end","aborted":true}"#), Some(Update::Compacted(Err("stopped".into()))));
    }

    #[test]
    fn long_output_is_cut_between_characters() {
        let (s, lines) = output(&json!({"content": [{"type": "text", "text": "ä\n".repeat(20_000)}]}));
        assert!(s.len() <= LONGEST_OUTPUT + 4 && s.ends_with('…'));
        assert_eq!(lines, 20_000);
    }
}
