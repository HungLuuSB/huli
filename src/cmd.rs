//! Runs commands of the model in a chat, so that it does not have to calculate in its head.
//!
//! They run in a sandbox of their own: without internet, and without any file of the user, except the tables
//! that were added to this chat, which can only be read. Only the programs of the system are there, Python
//! among them, and nothing stays after the end.

use crate::app::{Event, Events};
use crate::web::{self, Running, Slot};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const CMD: &str = "cmd";
/// Those of the system: others may lie in the home folder, which the sandbox does not have.
const SHELL: &str = "/usr/bin/bash";
const PYTHON: &str = "/usr/bin/python3";
const LONGEST: Duration = Duration::from_secs(20);
/// The model gets so many characters of what was printed.
const MOST: usize = 12_000;
/// Memory for one program, in bytes, and for the files of all.
const MEMORY: u64 = 2 << 30;
const ROOM: &str = "134217728";

/// Says that it is ready, and then runs the command that comes in. Just before that, a stop can miss the inner part of
/// the sandbox, which goes on for a moment, but gets no command any more. The limit is for programs at the same time,
/// and counts only those in the sandbox.
const BEGIN: &str = "printf '\\1'; ulimit -u 200; exec /usr/bin/bash --noprofile --norc -c \"$(cat)\" < /dev/null";
const READY: u8 = 1;

/// Whether it can run here.
pub fn is_here(sandbox: bool) -> bool {
    sandbox && Path::new(SHELL).exists()
}

/// A table of the chat: where it is, and where the commands find it.
pub type Table = (PathBuf, String);

/// The tool for a chat request, with the tables that were added to the chat.
pub fn tool(tables: &[Table]) -> Value {
    let python = if Path::new(PYTHON).exists() { "python3 is there: python3 - <<'EOF' takes a longer program, which has to print its result. " } else { "" };
    let about = format!(
        "Run a bash command on Linux and get what it prints. Use it for every calculation, and for dates, counting, sorting and \
         converting, instead of doing that in your head. {python}Each run starts fresh, has no internet and none of the user's \
         files, so put the data into the command."
    );
    let about = match tables.len() {
        0 => about,
        n => {
            let some: Vec<&str> = tables.iter().rev().take(20).map(|t| t.1.as_str()).collect();
            format!("{about} Only the tables of this chat are there, as CSV: {}{}", some.join(", "), if n > 20 { " and more in /data" } else { "" })
        }
    };
    json!({"type": "function", "function": {"name": CMD, "description": about, "parameters": {
        "type": "object", "properties": {"command": {"type": "string", "description": "the command"}}, "required": ["command"]}}})
}

/// Runs the command, and reports what it printed as [`Event::Web`] with these two numbers.
pub fn start(id: u64, question: String, args: &Value, tables: Vec<Table>, events: Events) -> Running {
    let slot = Slot::default();
    let (running, command) = (Running::of(&slot), args["command"].as_str().unwrap_or_default().to_owned());
    std::thread::spawn(move || events.send(Event::Web(id, question, run(&slot, &command, &tables, LONGEST))));
    running
}

fn sandbox(tables: &[Table]) -> Command {
    let mut c = Command::new("bwrap");
    // Where these are links into /usr, the same folder is there twice.
    for place in ["/usr", "/bin", "/lib", "/lib64", "/etc/ld.so.cache", "/etc/localtime", "/etc/alternatives"] {
        c.args(["--ro-bind-try", place, place]);
    }
    c.args(["--proc", "/proc", "--dev", "/dev", "--size", ROOM, "--tmpfs", "/tmp"]);
    for (from, to) in tables {
        c.arg("--ro-bind-try").args([from.as_os_str(), to.as_ref()]);
    }
    c.args(["--remount-ro", "/", "--chdir", "/tmp"]);
    c.args(["--unshare-all", "--die-with-parent", "--new-session", "--clearenv"]);
    for (name, value) in [("PATH", "/usr/bin:/bin"), ("HOME", "/tmp"), ("LANG", "C.UTF-8"), ("OPENBLAS_NUM_THREADS", "1")] {
        c.args(["--setenv", name, value]);
    }
    c.args(["--", SHELL, "--noprofile", "--norc", "-c", BEGIN]);
    c
}

fn run(slot: &Slot, command: &str, tables: &[Table], longest: Duration) -> Result<String, String> {
    if command.trim().is_empty() {
        return Err("“command” is missing".into());
    }
    let (mut out, input) = std::io::pipe().map_err(|e| e.to_string())?;
    let mut c = sandbox(tables);
    // Until the sandbox is almost complete, all of it is in this group.
    c.process_group(0).stdin(Stdio::piped()).stdout(input.try_clone().map_err(|e| e.to_string())?).stderr(input);
    unsafe {
        c.pre_exec(|| {
            let most = libc::rlimit { rlim_cur: MEMORY, rlim_max: MEMORY };
            libc::setrlimit(libc::RLIMIT_AS, &most);
            Ok(())
        });
    }
    let mut child = c.spawn().map_err(|e| format!("the sandbox cannot be started: {e}"))?;
    drop(c); // has the other end of the pipe
    let mut stdin = child.stdin.take();
    {
        let mut s = slot.lock().unwrap();
        if s.0 {
            web::end(&mut child);
        }
        s.1 = Some(child);
    }
    // After the time is over, its end is the end of what is read here.
    let (end, ended) = std::sync::mpsc::channel::<()>();
    let (watched, began) = (slot.clone(), Instant::now());
    let watch = std::thread::spawn(move || {
        let late = ended.recv_timeout(longest).is_err_and(|e| e == std::sync::mpsc::RecvTimeoutError::Timeout);
        if late && let Some(c) = &mut watched.lock().unwrap().1 {
            web::end(c);
        }
        late
    });
    let (mut text, mut part, mut more) = (Vec::new(), vec![0; 64 * 1024], false);
    let mut first = [0];
    if out.read_exact(&mut first).is_ok() {
        let stopped = {
            let mut s = slot.lock().unwrap();
            s.0 || s.1.as_mut().is_none_or(|c| !matches!(c.try_wait(), Ok(None)))
        };
        match (first[0], stdin.take()) {
            (READY, Some(mut i)) if !stopped => {
                let command = command.to_owned();
                std::thread::spawn(move || i.write_all(command.as_bytes()));
            }
            (READY, _) => {}
            (other, _) => text.push(other), // it could not begin, and says why
        }
    }
    drop(stdin);
    while let Ok(n @ 1..) = out.read(&mut part) {
        // All of it is read, so that the program can end, but no more is kept than is needed.
        let room = (MOST * 4).saturating_sub(text.len());
        more |= n > room;
        text.extend_from_slice(&part[..n.min(room)]);
    }
    drop(end);
    let late = watch.join().unwrap_or(false);
    let child = slot.lock().unwrap().1.take();
    let status = child.ok_or("stopped")?.wait().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&text);
    let mut shown: String = text.chars().take(MOST).collect();
    if more || shown.len() < text.len() {
        shown += "\n[the rest was left out. print less]";
    }
    let shown = shown.trim_end().to_owned();
    let with = |note: String| if shown.is_empty() { note } else { format!("{shown}\n{note}") };
    match () {
        _ if slot.lock().unwrap().0 => Err("stopped".into()),
        _ if late => Err(with(format!("[ended after {} seconds, which is the limit. find a faster way]", began.elapsed().as_secs()))),
        _ if status.signal().is_some() => Err(with("[it was ended by the system]".into())),
        _ if !status.success() => Err(with(format!("[it ended with code {}]", status.code().unwrap_or(1)))),
        _ if shown.is_empty() => Ok("[it ran, and printed nothing]".into()),
        _ => Ok(shown),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(command: &str) -> Result<String, String> {
        run(&Slot::default(), command, &[], Duration::from_secs(5))
    }

    fn py(code: &str) -> Result<String, String> {
        sh(&format!("python3 - <<'EOF'\n{code}\nEOF"))
    }

    #[test]
    fn it_is_described_in_few_words() {
        assert!(tool(&[]).to_string().len() < 800);
        assert!(tool(&[("/x/a.csv".into(), "/data/a.csv".into())]).to_string().contains("as CSV: /data/a.csv"));
    }

    #[test]
    #[ignore = "needs bubblewrap"]
    fn commands_run_and_say_what_is_wrong() {
        assert_eq!(sh("echo $((21 * 3))").unwrap(), "63");
        assert_eq!(sh("printf 'b\\na\\nb\\n' | sort | uniq -c | awk '{print $2, $1}'").unwrap(), "a 1\nb 2");
        assert_eq!(sh("echo $(( ($(date -d 2027-04-30 +%s) - $(date -d 2027-01-02 +%s)) / 86400 ))").unwrap(), "118");
        assert_eq!(sh("python3 -c 'print(round(0.1 + 0.2, 2))'").unwrap(), "0.3");
        assert_eq!(py("def f(n):\n    return n if n < 2 else f(n - 1) + f(n - 2)\nprint([f(i) for i in range(8)])").unwrap(), "[0, 1, 1, 2, 3, 5, 8, 13]");
        assert_eq!(sh("echo \"it's\" 'a \"fox\"' > x; cat x").unwrap(), "it's a \"fox\"");
        assert_eq!(sh("cat").unwrap(), "[it ran, and printed nothing]", "it waits for nobody");
        assert_eq!(sh("x=1").unwrap(), "[it ran, and printed nothing]");
        let e = py("a = 1\nprint('first', flush=True)\na / 0").unwrap_err();
        assert!(e.starts_with("first\nTraceback") && e.contains("line 3") && e.ends_with("ZeroDivisionError: division by zero\n[it ended with code 1]"), "{e}");
        let e = sh("nothing-like-this").unwrap_err();
        assert!(e.contains("command not found") && e.ends_with("[it ended with code 127]"), "{e}");
        assert!(sh("echo 'a").unwrap_err().contains("unexpected EOF"));
        assert!(sh(" ").is_err());
        let long = sh("yes | head -c 400000").unwrap();
        assert!(long.len() < MOST + 100 && long.ends_with("print less]"));
    }

    #[test]
    #[ignore = "needs bubblewrap"]
    fn commands_reach_nothing_of_the_user() {
        let home = std::env::var("HOME").unwrap();
        let secret = std::env::temp_dir().join(format!("huli-cmd-{}", std::process::id()));
        std::fs::write(&secret, "secret").unwrap();
        for path in [home.as_str(), "/home", "/root", "/run", "/var", "/etc/passwd", "/sys", secret.to_str().unwrap()] {
            assert_eq!(sh(&format!("[ -e '{path}' ] || echo none")).unwrap(), "none", "{path}");
        }
        let env = sh("env | cut -d= -f1 | sort | tr '\\n' ' '").unwrap();
        assert_eq!(env, "HOME LANG OPENBLAS_NUM_THREADS PATH PWD SHLVL _");
        assert!(sh("echo x > /dev/tcp/127.0.0.1/1").is_err());
        assert_eq!(sh("wc -l < /proc/net/dev").unwrap(), "3", "only its own");
        assert!(sh("touch /usr/x").is_err() && sh("touch /x").is_err() && sh("touch x").is_ok());
        assert!(sh("ls -d /proc/[0-9]* | wc -l").unwrap().parse::<u32>().unwrap() < 7);
        std::fs::remove_file(secret).unwrap();
    }

    #[test]
    #[ignore = "needs bubblewrap"]
    fn commands_read_the_tables_of_the_chat() {
        let file = std::env::temp_dir().join(format!("huli-cmd-table-{}.csv", std::process::id()));
        std::fs::write(&file, "shop,n\nnorth,2\nsouth,40\n").unwrap();
        let tables = [(file.clone(), "/data/Đơn-hàng.csv".to_owned()), ("/gone.csv".into(), "/data/gone.csv".into())];
        let see = |command: &str| run(&Slot::default(), command, &tables, Duration::from_secs(5));
        let sum = "python3 -c 'import csv; print(sum(int(r[\"n\"]) for r in csv.DictReader(open(\"/data/Đơn-hàng.csv\"))))'";
        assert_eq!(see(sum).unwrap(), "42");
        assert_eq!(see("ls /data").unwrap(), "Đơn-hàng.csv", "one that is gone does not stop the others");
        assert!(see("echo x >> /data/Đơn-hàng.csv").is_err() && see("rm /data/Đơn-hàng.csv").is_err() && see("touch /data/x").is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap().lines().count(), 3);
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    #[ignore = "needs bubblewrap"]
    fn commands_have_limits() {
        let began = Instant::now();
        let e = run(&Slot::default(), "echo begin; while :; do :; done", &[], Duration::from_secs(1)).unwrap_err();
        assert!(e.starts_with("begin\n[ended after 1 second"), "{e}");
        assert!(began.elapsed() < Duration::from_secs(3));
        assert!(py("x = bytearray(3 << 30)").unwrap_err().contains("MemoryError"));
        assert!(sh("head -c 300M /dev/zero > big").unwrap_err().contains("No space left"));
        // One that starts others ends with all of them, and it can't start very many.
        let e = run(&Slot::default(), "sleep 61 & while :; do :; done", &[], Duration::from_secs(1)).unwrap_err();
        assert!(e.contains("[ended after"), "{e}");
        let many = py("import subprocess\ntry:\n    for i in range(400): subprocess.Popen(['sleep', '61'])\nexcept BlockingIOError: print(i > 50)").unwrap();
        assert_eq!(many, "True");
        let slot = Slot::default();
        let (running, other) = (Running::of(&slot), slot.clone());
        let t = std::thread::spawn(move || run(&other, "while :; do :; done", &[], Duration::from_secs(9)));
        std::thread::sleep(Duration::from_millis(300));
        drop(running);
        assert_eq!(t.join().unwrap().unwrap_err(), "stopped");
    }

    #[test]
    #[ignore = "needs bubblewrap"]
    fn nothing_goes_on_after_a_very_early_stop() {
        let name = format!("77{}", std::process::id());
        for ms in (0..8).chain(0..8).chain(0..8) {
            let slot = Slot::default();
            let (running, other, command) = (Running::of(&slot), slot.clone(), format!("sleep {name}"));
            let t = std::thread::spawn(move || run(&other, &command, &[], Duration::from_secs(9)));
            while slot.lock().unwrap().1.is_none() {
                std::thread::yield_now();
            }
            std::thread::sleep(Duration::from_millis(ms));
            drop(running);
            assert_eq!(t.join().unwrap().unwrap_err(), "stopped");
        }
        std::thread::sleep(Duration::from_millis(200));
        let left = Command::new("pgrep").args(["-f", &format!("sleep {name}")]).output().unwrap();
        assert!(left.stdout.is_empty(), "{}", String::from_utf8_lossy(&left.stdout));
    }
}
