//! Runs small Python programs of the model in a chat, so that it does not have to calculate in its head.
//!
//! They run in a sandbox of their own: without internet, and without any file of the user. Only the
//! programs of the system are there, and nothing stays after the end.

use crate::app::{Event, Events};
use crate::web::{Running, Slot};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const PYTHON: &str = "python";
/// The one of the system: others may lie in the home folder, which the sandbox does not have.
const PROGRAM: &str = "/usr/bin/python3";
const LONGEST: Duration = Duration::from_secs(20);
/// The model gets so many characters of what was printed.
const MOST: usize = 12_000;
/// Memory for one program, in bytes, and for the files it writes.
const MEMORY: u64 = 2 << 30;
const ROOM: &str = "134217728";

/// Shows the value of the last line too, as Python does when it is used by hand. Models often forget to
/// print it. An error names the lines of the program, and not those of this one.
const RUNNER: &str = r#"
import ast, linecache, sys, traceback
source = sys.stdin.read()
linecache.cache["program"] = (len(source), None, source.splitlines(True), "program")
names = {"__name__": "__main__"}
try:
    tree = ast.parse(source, "program")
    last = tree.body.pop() if tree.body and isinstance(tree.body[-1], ast.Expr) else None
    exec(compile(tree, "program", "exec"), names)
    if last:
        value = eval(compile(ast.Expression(last.value), "program", "eval"), names)
        if value is not None:
            print(value)
except Exception as e:
    sys.stdout.flush()
    first = e.__traceback__.tb_next
    while first and first.tb_frame.f_code.co_filename != "program":
        first = first.tb_next
    traceback.print_exception(type(e), e, first)
    sys.exit(1)
"#;

/// Whether it can run here.
pub fn is_here(sandbox: bool) -> bool {
    sandbox && Path::new(PROGRAM).exists()
}

/// The tool for a chat request.
pub fn tool() -> Value {
    let about = "Run a Python program and get what it prints. Use it for every calculation, and for dates, counting, sorting and \
        converting, instead of doing that in your head. Each run starts fresh, has no internet and none of the user's files, so put \
        the data into the program.";
    json!({"type": "function", "function": {"name": PYTHON, "description": about, "parameters": {
        "type": "object", "properties": {"code": {"type": "string", "description": "the program"}}, "required": ["code"]}}})
}

/// Runs the program, and reports what it printed as [`Event::Web`] with these two numbers.
pub fn start(id: u64, question: String, args: &Value, events: Events) -> Running {
    let slot = Slot::default();
    let (running, code) = (Running::of(&slot), args["code"].as_str().unwrap_or_default().to_owned());
    std::thread::spawn(move || events.send(Event::Web(id, question, run(&slot, &code, LONGEST))));
    running
}

fn command() -> Command {
    let mut c = Command::new("bwrap");
    // Where these are links into /usr, the same folder is there twice.
    for place in ["/usr", "/bin", "/lib", "/lib64", "/etc/ld.so.cache", "/etc/localtime", "/etc/alternatives"] {
        c.args(["--ro-bind-try", place, place]);
    }
    c.args(["--proc", "/proc", "--dev", "/dev", "--size", ROOM, "--tmpfs", "/tmp", "--remount-ro", "/", "--chdir", "/tmp"]);
    c.args(["--unshare-all", "--die-with-parent", "--new-session", "--clearenv"]);
    for (name, value) in [("PATH", "/usr/bin:/bin"), ("HOME", "/tmp"), ("LANG", "C.UTF-8"), ("OPENBLAS_NUM_THREADS", "1")] {
        c.args(["--setenv", name, value]);
    }
    c.args(["--", PROGRAM, "-I", "-B", "-c", RUNNER]);
    c
}

fn run(slot: &Slot, code: &str, longest: Duration) -> Result<String, String> {
    if code.trim().is_empty() {
        return Err("“code” is missing".into());
    }
    let (mut out, input) = std::io::pipe().map_err(|e| e.to_string())?;
    let mut c = command();
    c.stdin(Stdio::piped()).stdout(input.try_clone().map_err(|e| e.to_string())?).stderr(input);
    unsafe {
        c.pre_exec(|| {
            let most = libc::rlimit { rlim_cur: MEMORY, rlim_max: MEMORY };
            libc::setrlimit(libc::RLIMIT_AS, &most);
            Ok(())
        });
    }
    let mut child = c.spawn().map_err(|e| format!("Python cannot be started: {e}"))?;
    drop(c); // has the other end of the pipe
    let mut stdin = child.stdin.take();
    {
        let mut s = slot.lock().unwrap();
        if s.0 {
            let _ = child.kill();
        }
        s.1 = Some(child);
    }
    let code = code.to_owned();
    std::thread::spawn(move || stdin.as_mut().map(|i| i.write_all(code.as_bytes())));
    // After the time is over, its end is the end of what is read here.
    let (end, ended) = std::sync::mpsc::channel::<()>();
    let (watched, began) = (slot.clone(), Instant::now());
    let watch = std::thread::spawn(move || {
        let late = ended.recv_timeout(longest).is_err_and(|e| e == std::sync::mpsc::RecvTimeoutError::Timeout);
        if late && let Some(c) = &mut watched.lock().unwrap().1 {
            let _ = c.kill();
        }
        late
    });
    let (mut text, mut part, mut more) = (Vec::new(), vec![0; 64 * 1024], false);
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
        _ if !status.success() => Err(with(String::new()).trim_end().to_owned()),
        _ if shown.is_empty() => Ok("[it ran, and printed nothing]".into()),
        _ => Ok(shown),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn py(code: &str) -> Result<String, String> {
        run(&Slot::default(), code, Duration::from_secs(5))
    }

    #[test]
    fn it_is_described_in_few_words() {
        assert!(tool().to_string().len() < 700);
    }

    #[test]
    #[ignore = "needs bubblewrap"]
    fn programs_run_and_say_what_is_wrong() {
        assert_eq!(py("x = 0.1 + 0.2\nprint(round(x, 2))").unwrap(), "0.3");
        assert_eq!(py("from datetime import date\n(date(2027, 4, 30) - date(2027, 1, 2)).days").unwrap(), "118", "also without print");
        assert_eq!(py("def f(n):\n    return n if n < 2 else f(n - 1) + f(n - 2)\n[f(i) for i in range(8)]").unwrap(), "[0, 1, 1, 2, 3, 5, 8, 13]");
        assert_eq!(py("x = 1").unwrap(), "[it ran, and printed nothing]");
        let e = py("a = 1\nprint('first')\na / 0").unwrap_err();
        assert!(e.starts_with("first\nTraceback") && e.contains("line 3") && e.ends_with("ZeroDivisionError: division by zero"), "{e}");
        let e = py("for x in range(3) print(x)").unwrap_err();
        assert!(e.contains("line 1") && e.contains("SyntaxError") && !e.contains("<string>"), "{e}");
        assert!(py(" ").is_err());
        let long = py("print('ab\\n' * 200000)").unwrap();
        assert!(long.len() < MOST + 100 && long.ends_with("print less]"));
    }

    #[test]
    #[ignore = "needs bubblewrap"]
    fn programs_reach_nothing_of_the_user() {
        let home = std::env::var("HOME").unwrap();
        let secret = std::env::temp_dir().join(format!("huli-python-{}", std::process::id()));
        std::fs::write(&secret, "secret").unwrap();
        for path in [home.as_str(), "/home", "/root", "/run", "/var", "/etc/passwd", "/sys", secret.to_str().unwrap()] {
            assert_eq!(py(&format!("import os\nos.path.exists({path:?})")).unwrap(), "False", "{path}");
        }
        assert_eq!(py("import os\nsorted(k for k in os.environ if k not in ('PWD', 'LC_CTYPE'))").unwrap(), "['HOME', 'LANG', 'OPENBLAS_NUM_THREADS', 'PATH']");
        assert!(py("import socket\nsocket.create_connection(('127.0.0.1', 1), 1)").is_err());
        let net = py("open('/proc/net/dev').read()").unwrap();
        assert_eq!(net.lines().count(), 3, "only its own: {net}");
        assert!(py("open('/usr/x', 'w')").is_err() && py("open('/x', 'w')").is_err() && py("open('x', 'w').write('1')").is_ok());
        let seen = py("import os\nlen([p for p in os.listdir('/proc') if p.isdigit()])").unwrap();
        assert!(seen.parse::<u32>().unwrap() < 5, "{seen}");
        std::fs::remove_file(secret).unwrap();
    }

    #[test]
    #[ignore = "needs bubblewrap"]
    fn programs_have_limits() {
        let began = Instant::now();
        let e = run(&Slot::default(), "print('begin', flush=True)\nwhile True: pass", Duration::from_secs(1)).unwrap_err();
        assert!(e.starts_with("begin\n[ended after 1 second"), "{e}");
        assert!(began.elapsed() < Duration::from_secs(3));
        assert!(py("x = bytearray(3 << 30)").unwrap_err().contains("MemoryError"));
        assert!(py("with open('big', 'wb') as f:\n    for _ in range(300): f.write(bytes(1 << 20))").unwrap_err().contains("No space left"));
        // One that starts others ends with all of them.
        let e = run(&Slot::default(), "import subprocess\nsubprocess.Popen(['sleep', '61'])\nwhile True: pass", Duration::from_secs(1)).unwrap_err();
        assert!(e.contains("[ended after"), "{e}");
        let slot = Slot::default();
        let (running, other) = (Running::of(&slot), slot.clone());
        let t = std::thread::spawn(move || run(&other, "while True: pass", Duration::from_secs(9)));
        std::thread::sleep(Duration::from_millis(300));
        drop(running);
        assert_eq!(t.join().unwrap().unwrap_err(), "stopped");
    }
}
