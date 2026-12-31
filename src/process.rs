//! Starts and stops the model server.
//!
//! One thread owns the child process from start to exit, so a stop signal can only
//! ever reach the process Huli started. There is no lookup by name or port.

use crate::app::{Event, Events};
use crate::http::Conn;
use std::fs::File;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const GRACE: Duration = Duration::from_secs(10);

pub struct Server {
    stop: Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    /// Starts `command`, with its output in `log`. A failure arrives as
    /// `Event::ServerExited`.
    pub fn start(command: PathBuf, port: u16, log: PathBuf, events: Events) -> Self {
        let (stop, stopped): (Sender<()>, Receiver<()>) = channel();
        let thread = std::thread::spawn(move || {
            let mut child = match spawn(&command, port, &log) {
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

fn spawn(command: &Path, port: u16, log: &Path) -> Result<Child, String> {
    if Conn::open(port, None).is_ok() {
        return Err(format!("a server already runs on port {port}"));
    }
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    let out = File::create(log).map_err(|e| format!("cannot write {}: {e}", log.display()))?;
    let err = out.try_clone().map_err(|e| e.to_string())?;
    Command::new(command)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .spawn()
        .map_err(|e| format!("cannot start {}: {e}", command.display()))
}

fn last_line(log: &Path) -> String {
    let text = std::fs::read(log).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let line = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no output").trim();
    line.chars().take(200).collect()
}
