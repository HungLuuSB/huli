//! Runs a command that the user typed, in the folder of the project.
//!
//! It is the user's own command, so it runs with all of their rights and asks nothing. It has no
//! terminal: a program that wants to ask something there finds none.

use crate::agent;
use crate::store::{Message, Role};
use std::ffi::OsString;
use std::io::Read;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel, sync_channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The name of such a command among the tools of a message.
pub const RUN: &str = "run";
/// How long a command may take to end after it was asked to.
const GRACE: Duration = Duration::from_secs(1);
/// So often the window hears of new output.
const SOON: Duration = Duration::from_millis(100);
/// Something left in the background may keep the output open. It is not waited for.
const LEFT: Duration = Duration::from_millis(200);
/// The model gets no more than this of the commands before a message.
const LONGEST: usize = 20_000;

/// What a command has put out: the text, its number of lines, and at the end whether it failed.
pub struct Output {
    pub text: String,
    pub lines: usize,
    pub failed: Option<bool>,
}

/// A running command. Dropping it ends the command.
pub struct Shell {
    pub started: Instant,
    pub stopping: bool,
    stop: Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl Shell {
    pub fn start(command: String, folder: &Path, send: impl Fn(Output) + Send + 'static) -> Self {
        let (stop, stopped) = channel();
        let folder = folder.to_owned();
        let thread = std::thread::spawn(move || {
            let end = run(&command, &folder, &stopped, &send);
            send(end.unwrap_or_else(|e| Output { lines: 1, text: format!("cannot run this: {e}"), failed: Some(true) }));
        });
        Self { started: Instant::now(), stopping: false, stop, thread: Some(thread) }
    }

    pub fn stop(&mut self) {
        self.stopping = true;
        let _ = self.stop.send(());
    }

    /// Ends the command and waits for that.
    pub fn end(mut self) {
        self.stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(command: &str, folder: &Path, stopped: &Receiver<()>, send: &dyn Fn(Output)) -> std::io::Result<Output> {
    let (mut out, input) = std::io::pipe()?;
    let mut child = spawn(command, folder, input)?;
    // It leads its own group, which has the same number.
    let group = -(child.id() as i32);
    let signal = |s: i32| unsafe { libc::kill(group, s) };
    let (tx, rx) = sync_channel(16);
    std::thread::spawn(move || {
        let mut part = vec![0; 64 * 1024];
        while let Ok(n @ 1..) = out.read(&mut part) {
            // When nobody listens any more, a program in the background can still write.
            let _ = tx.send(part[..n].to_vec());
        }
    });
    let mut all = Collected::default();
    let (mut asked, mut ended): (Option<Instant>, Option<(ExitStatus, Instant)>) = (None, None);
    let (mut told, mut news, mut open) = (Instant::now(), false, true);
    let status = loop {
        match rx.recv_timeout(Duration::from_millis(30)) {
            Ok(part) => {
                all.add(&part);
                news = true;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                open = false;
                std::thread::sleep(Duration::from_millis(30));
            }
        }
        if ended.is_none() {
            if asked.is_none() && !matches!(stopped.try_recv(), Err(TryRecvError::Empty)) {
                signal(libc::SIGTERM);
                asked = Some(Instant::now());
            }
            if asked.is_some_and(|t| t.elapsed() > GRACE) {
                signal(libc::SIGKILL);
            }
            if has_ended(&child) {
                if asked.is_some() {
                    // Its number is still taken, so this reaches only what it started.
                    signal(libc::SIGKILL);
                }
                ended = Some((child.wait()?, Instant::now()));
            }
        }
        if let Some((status, at)) = ended
            && (!open || at.elapsed() > LEFT)
        {
            break status;
        }
        if news && told.elapsed() > SOON {
            send(Output { text: all.text(), lines: all.lines(), failed: None });
            (told, news) = (Instant::now(), false);
        }
    };
    let note = match (status.code(), status.signal()) {
        _ if asked.is_some() => "stopped".to_owned(),
        (Some(0), _) => String::new(),
        (Some(n), _) => format!("[exit code {n}]"),
        (_, n) => format!("[ended by signal {}]", n.unwrap_or(0)),
    };
    let (mut text, lines) = (all.text(), all.lines());
    if !note.is_empty() && !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(Output { failed: Some(!note.is_empty()), text: text + &note, lines })
}

/// The virtual environment of Python in this folder, or the one Huli was started in.
pub fn venv(folder: &Path) -> Option<PathBuf> {
    let own = [".venv", "venv"].iter().map(|n| folder.join(n));
    own.chain(std::env::var_os("VIRTUAL_ENV").map(PathBuf::from)).find(|v| v.join("bin/python").exists())
}

/// Where programs are looked for, first in this virtual environment.
pub fn path(venv: Option<&Path>) -> OsString {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let all = venv.map(|v| v.join("bin")).into_iter().chain(std::env::split_paths(&path));
    std::env::join_paths(all).unwrap_or(path)
}

fn spawn(command: &str, folder: &Path, out: std::io::PipeWriter) -> std::io::Result<Child> {
    let shell = std::env::var_os("SHELL").filter(|s| Path::new(s).is_file()).unwrap_or("/bin/sh".into());
    let mut c = Command::new(shell);
    c.arg("-c").arg(command).current_dir(folder).env("TERM", "dumb").stdin(Stdio::null()).stdout(out.try_clone()?).stderr(out);
    if let Some(v) = venv(folder) {
        // What its "activate" does.
        c.env("PATH", path(Some(&v))).env("VIRTUAL_ENV", v).env_remove("PYTHONHOME");
    }
    // Away from the terminal that Huli may have been started in, where a program could wait for an answer.
    unsafe {
        c.pre_exec(|| if libc::setsid() < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) });
    }
    c.spawn()
}

/// Whether the process has ended, without giving its number free.
fn has_ended(child: &Child) -> bool {
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let how = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    unsafe { libc::waitid(libc::P_PID, child.id(), &mut info, how) == 0 && info.si_pid() != 0 }
}

/// The end of a long output, and how many lines all of it had.
#[derive(Default)]
struct Collected {
    end: Vec<u8>,
    breaks: usize,
}

impl Collected {
    fn add(&mut self, part: &[u8]) {
        self.breaks += part.iter().filter(|b| **b == b'\n').count();
        self.end.extend(part);
        if self.end.len() > 512 * 1024 {
            self.end.drain(..self.end.len() - 128 * 1024);
        }
    }

    fn lines(&self) -> usize {
        self.breaks + usize::from(self.end.last().is_some_and(|b| *b != b'\n'))
    }

    fn text(&self) -> String {
        agent::cut(plain(&String::from_utf8_lossy(&self.end)), true)
    }
}

/// The text as a terminal would show it: without colors, and with only the last state of a line
/// that was written over.
fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut start = 0;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\n' => {
                out.push(c);
                start = out.len();
            }
            '\r' if chars.peek().is_some_and(|n| *n != '\n') => out.truncate(start),
            '\u{1b}' => match chars.next() {
                Some('[') => while chars.next().is_some_and(|c| !('@'..='~').contains(&c)) {},
                Some(']') => while chars.next().is_some_and(|c| c != '\u{7}' && c != '\u{1b}') {},
                _ => {}
            },
            '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// The results that the user wants the model to have, and that it has not got yet.
pub fn results(messages: &mut [Message]) -> String {
    let mut parts = Vec::new();
    let mut left = LONGEST;
    let own = messages.iter_mut().rev().filter(|m| m.role == Role::User).flat_map(|m| m.tools.iter_mut().rev());
    for t in own.filter(|t| t.name == RUN && t.done && t.share && !t.given) {
        let command = t.args["command"].as_str().unwrap_or_default();
        let output = if t.output.is_empty() { "(no output)" } else { t.output.trim_end() };
        let output = agent::cut_to(output.to_owned(), left, true);
        left = left.saturating_sub(output.len() + command.len());
        parts.push(format!("$ {command}\n{output}"));
        t.given = true;
        if left == 0 {
            break;
        }
    }
    if parts.is_empty() {
        return String::new();
    }
    parts.reverse();
    format!("\n\n[Before this message the user ran in the project folder:]\n{}", parts.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Tool;
    use serde_json::json;

    fn done(command: &str, stop: bool) -> (Output, Duration) {
        let (tx, rx) = channel();
        let start = Instant::now();
        let mut s = Shell::start(command.into(), &std::env::temp_dir(), move |o| drop(tx.send(o)));
        if stop {
            std::thread::sleep(Duration::from_millis(200));
            s.stop();
        }
        let end = rx.iter().find(|o| o.failed.is_some()).unwrap();
        (end, start.elapsed())
    }

    #[test]
    fn runs_and_tells_how_it_ended() {
        let (o, _) = done("echo out; echo err >&2; pwd", false);
        assert_eq!((o.text.as_str(), o.lines, o.failed), (&*format!("out\nerr\n{}\n", std::env::temp_dir().display()), 3, Some(false)));
        let (o, _) = done("printf half; exit 3", false);
        assert_eq!((o.text.as_str(), o.lines, o.failed), ("half\n[exit code 3]", 1, Some(true)));
        // There is nobody to answer.
        assert_eq!(done("read x < /dev/tty || echo none", false).0.text.lines().last(), Some("none"));
        assert_eq!(done("read x || echo end", false).0.text, "end\n");
    }

    #[test]
    fn stops_all_of_it_and_does_not_wait_for_the_background() {
        let (o, took) = done("trap '' TERM; echo on; sleep 61.7 & sleep 61.7; sleep 61.7", true);
        assert_eq!((o.text.as_str(), o.failed), ("on\nstopped", Some(true)));
        assert!(took < Duration::from_secs(4), "{took:?}");
        let left = Command::new("pgrep").args(["-f", "^sleep 61.7"]).output().unwrap();
        assert!(left.stdout.is_empty(), "{left:?}");
        let (o, took) = done("sleep 5 & echo go", false);
        assert_eq!(o.text, "go\n");
        assert!(took < Duration::from_secs(3), "{took:?}");
    }

    #[test]
    fn keeps_the_end_of_a_flood() {
        let (o, _) = done("seq 1 400000", false);
        assert_eq!(o.lines, 400_000);
        assert!(o.text.len() < 21_000 && o.text.starts_with('…') && o.text.ends_with("\n400000\n"));
    }

    #[test]
    fn shows_what_a_terminal_would() {
        assert_eq!(plain("\u{1b}[1;32mok\u{1b}[0m\r\n10%\r50%\r100%\n\u{1b}]0;title\u{7}a\tb\u{8}"), "ok\n100%\na\tb");
    }

    #[test]
    fn the_model_gets_each_shared_result_once() {
        let ran = |c: &str, output: &str, share: bool| {
            let mut m = Message::new(Role::User, format!("!{c}"));
            m.tools.push(Tool { name: RUN.into(), args: json!({"command": c}), output: output.into(), done: true, share, ..Default::default() });
            m
        };
        let mut all = [ran("a", "1\n", true), Message::new(Role::Assistant, "hi".into()), ran("secret", "x", false), ran("b", "", true)];
        assert!(results(&mut all).ends_with("project folder:]\n$ a\n1\n\n$ b\n(no output)"));
        assert_eq!(results(&mut all), "");
        all[2].tools[0].share = true;
        assert!(results(&mut all).ends_with("$ secret\nx"));
        // What had no room waits for the next message.
        let mut all = [ran("first", "x", true), ran("second", &"y".repeat(30_000), true)];
        let much = results(&mut all);
        assert!(much.len() < 20_200 && much.contains("$ second") && !much.contains("first"));
        assert!(results(&mut all).ends_with("$ first\nx"));
    }
}
