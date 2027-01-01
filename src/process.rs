//! Starts and stops the model server.
//!
//! One thread owns the child process from start to exit, so a stop signal can only
//! ever reach the process Huli started. There is no lookup by name or port.

use crate::app::{Event, Events};
use crate::http::Conn;
use crate::store::{Config, SERVER, expand};
use std::ffi::OsStr;
use std::fs::File;
use std::io::ErrorKind;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const GRACE: Duration = Duration::from_secs(10);

/// What starts the server: a program and its arguments.
pub struct Start {
    program: PathBuf,
    model: Option<PathBuf>,
    args: Vec<String>,
}

impl Start {
    pub fn new(c: &Config) -> Self {
        let program = expand(c.server_command.trim());
        if !takes_model(c) {
            return Self { program, model: None, args: Vec::new() };
        }
        let model = expand(c.model_file.trim());
        let args = ["serve", "--gpu", "--addr", &format!("127.0.0.1:{}", c.port), "--ctx", &c.model_ctx.to_string(), "--model"];
        Self { program, model: Some(model), args: args.map(str::to_owned).to_vec() }
    }
}

/// Whether Huli tells the program which model to load. A script knows it by itself.
pub fn takes_model(c: &Config) -> bool {
    Path::new(c.server_command.trim()).file_name().is_some_and(|n| n == SERVER)
}

/// The programs that can start a server besides the one that is chosen.
pub fn others(c: &Config) -> Vec<String> {
    let mut all: Vec<String> = c.other_servers.lines().map(|l| l.trim().to_owned()).collect();
    all.retain(|p| !p.is_empty() && p != c.server_command.trim());
    all.sort_by_key(|p| (name(p), p.clone()));
    all.dedup();
    all
}

/// Chooses another program for the next start. The one before stays in the list.
pub fn choose(c: &mut Config, program: &str) {
    let mut all = others(c);
    all.push(c.server_command.trim().to_owned());
    all.retain(|p| p != program);
    (c.server_command, c.other_servers) = (program.to_owned(), all.join("\n"));
}

/// A program without its folder.
pub fn name(program: &str) -> String {
    Path::new(program.trim()).file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// The program, also from the user's own folder, which the desktop does not always search.
fn find(program: &Path, path: &OsStr, own: &Path) -> PathBuf {
    let own = own.join(program);
    let known = std::env::split_paths(path).any(|d| d.join(program).is_file());
    if program.components().count() == 1 && !known && own.is_file() { own } else { program.to_owned() }
}

/// What the program that listens on this port was started with: each option and its value. The
/// server may be the user's own, so this only reads. Nothing when it belongs to someone else.
pub fn arguments(port: u16) -> Option<Vec<(String, String)>> {
    let all = ["/proc/net/tcp", "/proc/net/tcp6"].map(|f| std::fs::read_to_string(f).unwrap_or_default());
    let sockets: Vec<PathBuf> = all.iter().flat_map(|t| t.lines()).filter_map(|l| listener(l, port)).collect();
    let is_it = |p: &Path| {
        let files = p.join("fd").read_dir().into_iter().flatten().flatten();
        files.filter_map(|f| f.path().read_link().ok()).any(|l| sockets.contains(&l))
    };
    let mut programs = Path::new("/proc").read_dir().ok()?.flatten().map(|p| p.path());
    let line = std::fs::read(programs.find(|p| is_it(p))?.join("cmdline")).ok()?;
    let line = String::from_utf8_lossy(&line);
    Some(options(line.trim_end_matches('\0').split('\0')))
}

/// The socket of a line of the kernel's list, when it listens on this port.
fn listener(line: &str, port: u16) -> Option<PathBuf> {
    let parts: Vec<&str> = line.split_whitespace().collect();
    let (address, state, inode) = (parts.get(1)?, parts.get(3)?, parts.get(9)?);
    let here = u16::from_str_radix(address.rsplit(':').next()?, 16) == Ok(port);
    (here && *state == "0A").then(|| format!("socket:[{inode}]").into())
}

fn options<'a>(words: impl Iterator<Item = &'a str>) -> Vec<(String, String)> {
    let mut all = vec![("program".to_owned(), String::new())];
    for w in words {
        let (name, value) = w.split_once('=').unwrap_or((w, ""));
        if name.starts_with('-') && name.parse::<f64>().is_err() {
            all.push((name.trim_start_matches('-').to_owned(), value.to_owned()));
        } else if let Some((_, value)) = all.last_mut() {
            *value += if value.is_empty() { "" } else { " " };
            *value += w;
        }
    }
    for (name, value) in &mut all {
        if value.is_empty() {
            *value = "on".into();
        } else if ["key", "token", "password", "secret"].iter().any(|s| name.ends_with(s)) {
            *value = "(hidden)".into();
        }
    }
    all
}

pub struct Server {
    stop: Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    /// Starts the server, with its output in `log`. A failure arrives as
    /// `Event::ServerExited`.
    pub fn start(start: Start, port: u16, log: PathBuf, events: Events) -> Self {
        let (stop, stopped): (Sender<()>, Receiver<()>) = channel();
        let thread = std::thread::spawn(move || {
            let mut child = match spawn(&start, port, &log) {
                Ok(child) => child,
                Err(e) => return events.send(Event::ServerExited(Some(e))),
            };
            let mut asked: Option<Instant> = None;
            let status = loop {
                match child.try_wait() {
                    Ok(Some(status)) => break Some(status),
                    Err(_) => break None,
                    Ok(None) => {}
                }
                if asked.is_some_and(|t| t.elapsed() > GRACE) {
                    let _ = child.kill();
                }
                match stopped.recv_timeout(Duration::from_millis(200)) {
                    Ok(()) | Err(RecvTimeoutError::Disconnected) if asked.is_none() => {
                        // The child has not been waited for, so its id still belongs to it.
                        unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
                        asked = Some(Instant::now());
                    }
                    Err(RecvTimeoutError::Disconnected) => std::thread::sleep(Duration::from_millis(100)),
                    _ => {}
                }
            };
            let problem = match status {
                _ if asked.is_some() => None,
                Some(s) if s.success() => Some("the server ended by itself".to_owned()),
                Some(s) => {
                    let how = match (s.code(), s.signal()) {
                        (Some(c), _) => format!("exit code {c}"),
                        (_, Some(n)) => format!("signal {n}"),
                        _ => "unknown reason".into(),
                    };
                    Some(format!("the server stopped ({how}): {}", last_line(&log)))
                }
                None => Some("lost track of the server process".into()),
            };
            events.send(Event::ServerExited(problem));
        });
        Self { stop, thread: Some(thread) }
    }

    /// Asks the process to end. `Event::ServerExited` follows.
    pub fn stop(&self) {
        let _ = self.stop.send(());
    }
}

impl Drop for Server {
    /// Huli is closing: end the server it started and wait for it.
    fn drop(&mut self) {
        self.stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn spawn(start: &Start, port: u16, log: &Path) -> Result<Child, String> {
    if Conn::open(port, None).is_ok() {
        return Err(format!("a server already runs on port {port}"));
    }
    if let Some(m) = start.model.as_ref().filter(|m| !m.is_file()) {
        return Err(format!("the model {} is not there. choose another one in the server settings", m.display()));
    }
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    let out = File::create(log).map_err(|e| format!("cannot write {}: {e}", log.display()))?;
    let err = out.try_clone().map_err(|e| e.to_string())?;
    let program = find(&start.program, &std::env::var_os("PATH").unwrap_or_default(), &expand("~/.local/bin"));
    Command::new(&program)
        .args(&start.args)
        .args(&start.model)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .spawn()
        .map_err(|e| match e.kind() {
            ErrorKind::NotFound if start.model.is_some() => {
                format!("cannot find {}. install it from github.com/RustingStudio/RustingStrata", program.display())
            }
            _ => format!("cannot start {}: {e}", program.display()),
        })
}

fn last_line(log: &Path) -> String {
    let text = std::fs::read(log).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let line = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no output").trim();
    line.chars().take(200).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_a_server_was_started_with() {
        let line = "rustingstrata serve --gpu --addr 127.0.0.1:8080 --model /m/a b.gguf --api-key abc --seed -1 --mtp=1 --api-key=x";
        // A path with a space is one word.
        let words = line.replace("a b", "a\u{1}b").split(' ').map(|w| w.replace('\u{1}', " ")).collect::<Vec<_>>();
        let all = options(words.iter().map(String::as_str));
        let all: Vec<_> = all.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
        let expected = [
            ("program", "rustingstrata serve"),
            ("gpu", "on"),
            ("addr", "127.0.0.1:8080"),
            ("model", "/m/a b.gguf"),
            ("api-key", "(hidden)"),
            ("seed", "-1"),
            ("mtp", "1"),
            ("api-key", "(hidden)"),
        ];
        assert_eq!(all, expected);
        let own = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = own.local_addr().unwrap().port();
        assert!(arguments(port).unwrap()[0].1.starts_with(&std::env::args().next().unwrap()));
        drop(own);
        assert_eq!(arguments(port), None);
    }

    #[test]
    fn finds_programs_outside_the_path() {
        let dir = std::env::temp_dir().join(format!("huli-find-{}", std::process::id()));
        let (path, own) = (dir.join("path"), dir.join("own"));
        for f in [path.join("both"), own.join("both"), own.join("mine")] {
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, "").unwrap();
        }
        let find = |p: &str| find(Path::new(p), path.as_os_str(), &own);
        assert_eq!(find("mine"), own.join("mine"));
        assert_eq!(find("both"), Path::new("both"), "the path comes first");
        assert_eq!(find("none"), Path::new("none"));
        assert_eq!(find("/x/mine"), Path::new("/x/mine"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
