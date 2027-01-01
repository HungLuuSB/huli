//! Extensions: programs of the user that add an icon with a panel, and commands.
//!
//! An extension is a folder with an `extension.json`, which names the program to run. Huli writes
//! what the user does to its input, and reads what to show from its output, one JSON object in
//! each line. Huli draws everything itself, and tells an extension nothing about the chats.

use eframe::egui;
use serde::Deserialize;
use serde_json::{Value, json};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// What Huli can show. 2 has lines with times, and pictures that fill the page.
const VERSION: u32 = 2;
/// The longest line that is read.
const LONGEST: u64 = 1024 * 1024;
/// How long a program may take to end by itself.
const GRACE: Duration = Duration::from_millis(1500);

/// Lines on a grid of 24 by 24.
pub type Drawing = Vec<Vec<(f32, f32)>>;

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Extension {
    /// The name of its folder.
    #[serde(skip)]
    pub id: String,
    pub name: String,
    pub about: String,
    pub icon: Drawing,
    /// The program and its arguments. It starts in the folder of the extension.
    pub run: Vec<String>,
    pub commands: Vec<Own>,
    /// Whether it opens in place of the conversation, and not at the side.
    pub page: bool,
    #[serde(skip)]
    pub folder: PathBuf,
}

/// A command for the message box.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Own {
    /// Without the slash.
    pub name: String,
    pub about: String,
    /// Whether a text follows.
    pub text: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extensions {
    pub all: Vec<Extension>,
    /// The folders that can't be used, and why.
    pub broken: Vec<(String, String)>,
}

/// The extensions in this folder.
pub fn load(folder: &Path) -> Extensions {
    let mut list = Extensions::default();
    let mut folders: Vec<PathBuf> = fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    folders.sort();
    for folder in folders {
        let id = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if id.starts_with('.') {
            continue;
        }
        let text = match fs::metadata(folder.join("extension.json")) {
            Ok(m) if m.is_file() && m.len() < LONGEST => fs::read_to_string(folder.join("extension.json")).map_err(|e| e.to_string()),
            _ => Err("there is no extension.json in it".into()),
        };
        match text.and_then(|t| parse(&t)) {
            Ok(e) => list.all.push(Extension { id, folder, ..e }),
            Err(why) => list.broken.push((id, why)),
        }
    }
    list.all.sort_by(|a, b| a.name.cmp(&b.name));
    list
}

fn parse(text: &str) -> Result<Extension, String> {
    let mut e: Extension = serde_json::from_str(text).map_err(|e| e.to_string())?;
    e.name = e.name.trim().to_owned();
    if e.name.is_empty() || e.name.chars().count() > 30 || e.name.chars().any(char::is_control) {
        return Err("its name has to have 1 to 30 letters".into());
    }
    if e.run.first().is_none_or(|p| p.trim().is_empty()) {
        return Err("it does not say which program to run".into());
    }
    let word = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if let Some(c) = e.commands.iter().find(|c| !word(&c.name)) {
        return Err(format!("its command “{}” has to have only small letters, digits and -", c.name));
    }
    if e.icon.iter().flatten().any(|(x, y)| !(0.0..=24.0).contains(x) || !(0.0..=24.0).contains(y)) {
        return Err("its icon has points outside of 0 to 24".into());
    }
    Ok(e)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    #[default]
    Normal,
    Title,
    /// Larger than a title.
    Heading,
    Dim,
    Error,
}

/// A part of the panel.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Item {
    Text {
        text: String,
        #[serde(default)]
        style: Style,
        /// With one, a click on it is told.
        #[serde(default)]
        id: String,
    },
    /// A picture file, as a square. A size up to 1 is a share of the room that is left, in the middle of it,
    /// with a title and a note below.
    Image {
        file: String,
        #[serde(default = "normal")]
        size: f32,
        #[serde(default)]
        id: String,
        #[serde(default)]
        title: String,
        #[serde(default)]
        note: String,
        /// Whether it is a circle. Only for one that fills the page.
        #[serde(default)]
        round: bool,
    },
    Button {
        id: String,
        #[serde(default)]
        text: String,
        #[serde(default)]
        icon: String,
        #[serde(default = "yes")]
        enabled: bool,
        /// Turned on.
        #[serde(default)]
        on: bool,
        /// Shows that with a dot, and not with a border.
        #[serde(default)]
        dot: bool,
        /// The one that matters most, as a full circle.
        #[serde(default)]
        main: bool,
    },
    /// Items next to each other.
    Row {
        items: Vec<Item>,
        #[serde(default)]
        align: Place,
    },
    /// Items below each other, in columns next to each other.
    Columns {
        columns: Vec<Vec<Item>>,
        /// How wide each one is, compared to the others.
        #[serde(default)]
        widths: Vec<f32>,
    },
    Slider {
        id: String,
        value: f32,
        max: f32,
        /// The Unix time at which it was at 0. It then moves on by itself, a second for each.
        #[serde(default)]
        start: Option<f64>,
        /// Shown below it, at both ends.
        #[serde(default)]
        from: String,
        #[serde(default)]
        to: String,
        /// In front of it. A click on it is told.
        #[serde(default)]
        icon: String,
        /// Without one, it takes the room that is left. With one, a row without enough room leaves it out.
        #[serde(default)]
        width: f32,
    },
    Input {
        id: String,
        #[serde(default)]
        hint: String,
        /// Whether Enter empties it.
        #[serde(default)]
        clear: bool,
        /// Whether it gets the cursor when it shows up.
        #[serde(default)]
        focus: bool,
    },
    List { id: String, items: Vec<Entry> },
    /// Cards with pictures.
    Grid {
        id: String,
        items: Vec<Entry>,
        /// How many rows of them are shown. 0 is all.
        #[serde(default)]
        rows: usize,
    },
    /// Texts with a time, such as the lyrics of a song. Huli marks the one of now, and keeps it in the middle.
    Lines {
        id: String,
        items: Vec<Timed>,
        /// When it was at 0, as a Unix time. Without it, it stands still.
        #[serde(default)]
        start: Option<f64>,
        /// Where it stands still, in seconds.
        #[serde(default)]
        place: f64,
        /// Shown after the last one.
        #[serde(default)]
        below: Vec<Item>,
    },
    Line,
}

impl Item {
    /// Whether it takes all the room that is left, so that nothing scrolls around it.
    pub fn fills(&self) -> bool {
        match self {
            Item::Lines { .. } => true,
            Item::Image { size, .. } => *size <= 1.0,
            Item::Columns { columns, .. } => columns.iter().flatten().any(Item::fills),
            _ => false,
        }
    }
}

/// How loud a song is over its time. Without a file, there is none.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Sound {
    /// 20 times for each second one byte for each of 48 pitches, from low to high.
    pub file: String,
    /// The same as for lines.
    pub start: Option<f64>,
    pub place: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Timed {
    /// In seconds. Without it, the text is only there to read.
    pub at: Option<f64>,
    /// With it, its words light up one after the other.
    pub end: Option<f64>,
    pub text: String,
    /// When each of them is heard. Without them, it is estimated.
    pub words: Vec<Timed>,
}

fn yes() -> bool {
    true
}

fn normal() -> f32 {
    48.0
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    #[default]
    Start,
    Center,
    End,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub id: String,
    pub text: String,
    pub note: String,
    pub on: bool,
    /// A picture file.
    pub image: String,
    /// At the right, such as a time.
    pub end: String,
    /// Small buttons at the right, while the pointer is there.
    pub actions: Vec<Act>,
    /// Whether a text that is too long slides by under the pointer.
    pub slide: bool,
    /// The buttons stand right behind the text, and not at the end.
    pub near: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Act {
    pub id: String,
    pub icon: String,
    /// What it does, for the tooltip.
    pub text: String,
    /// Whether it shows without the pointer too.
    pub on: bool,
}

/// What an extension can say.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Said {
    /// The whole panel, or the middle of the page.
    show: Option<Vec<Item>>,
    /// What stays above the middle of a page while that scrolls.
    top: Option<Vec<Item>>,
    /// The left and the lower part of a page.
    side: Option<Vec<Item>>,
    bar: Option<Vec<Item>>,
    /// A picture file whose colors lie behind a page.
    backdrop: Option<String>,
    /// What is heard, for the backdrop and the large pictures of the page.
    sound: Option<Sound>,
    /// A small line below the conversation.
    dock: Option<Vec<Item>>,
    /// What can be set, for a page of its own in the settings.
    settings: Option<Vec<Item>>,
    /// What `show` is about. Each one keeps its own place while scrolling.
    view: Option<String>,
    /// Shows the page.
    open: bool,
    /// A mark on its icon.
    mark: Option<bool>,
    /// A text for the message box. Only the user sends it.
    insert: Option<String>,
    /// A short message, shown for a moment.
    say: Option<String>,
}

/// What is known about a running extension.
#[derive(Debug, Default)]
pub struct Shown {
    pub items: Arc<Vec<Item>>,
    pub top: Arc<Vec<Item>>,
    pub side: Arc<Vec<Item>>,
    pub bar: Arc<Vec<Item>>,
    pub dock: Arc<Vec<Item>>,
    pub settings: Arc<Vec<Item>>,
    pub view: String,
    pub backdrop: String,
    pub sound: Sound,
    pub open: bool,
    /// How often any of that was sent.
    pub count: u64,
    pub mark: bool,
    pub insert: String,
    pub say: Option<String>,
    /// Why it does not run any more.
    pub ended: Option<String>,
    /// A line that Huli could not read.
    pub problem: Option<String>,
}

enum End {
    /// The user turned it off, or Huli closes.
    Wanted,
    /// It closed its output.
    Alone,
}

/// A running extension. Dropping it ends its program, and everything that started.
pub struct Running {
    /// What it was started with. Another one needs a new start.
    pub extension: Extension,
    pub shown: Arc<Mutex<Shown>>,
    /// Dropping this closes its input.
    to: Option<Sender<Value>>,
    ends: Sender<End>,
    thread: Option<JoinHandle<()>>,
}

impl Running {
    /// `data` is a folder in which it can keep something.
    pub fn start(extension: &Extension, data: PathBuf, ctx: egui::Context) -> Self {
        let (to, events) = channel::<Value>();
        let (ends, end_of) = channel();
        let shown = Arc::new(Mutex::new(Shown::default()));
        let (e, state, back) = (extension.clone(), shown.clone(), ends.clone());
        let thread = std::thread::spawn(move || {
            let mut child = match spawn(&e, &data) {
                Ok(child) => child,
                Err(why) => {
                    state.lock().unwrap().ended = Some(why);
                    return ctx.request_repaint();
                }
            };
            if let Some(mut stdin) = child.stdin.take() {
                // It may not read, so nobody waits for this.
                std::thread::spawn(move || events.iter().try_for_each(|e| writeln!(stdin, "{e}")));
            }
            if let Some(out) = child.stdout.take() {
                let (state, ctx) = (state.clone(), ctx.clone());
                std::thread::spawn(move || {
                    read(out, &state, &ctx);
                    let _ = back.send(End::Alone);
                });
            }
            let by_itself = matches!(end_of.recv(), Ok(End::Alone));
            let code = end(&mut child, by_itself);
            if by_itself {
                let last = fs::read_to_string(data.join("log")).unwrap_or_default();
                let last = last.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_default().trim().to_owned();
                let how = code.map_or_else(|| "it was stopped".to_owned(), |c| format!("it has ended with the code {c}"));
                state.lock().unwrap().ended = Some(if last.is_empty() { how } else { format!("{how}: {last}") });
                ctx.request_repaint();
            }
        });
        let running = Self { extension: extension.clone(), shown, to: Some(to), ends, thread: Some(thread) };
        running.tell(json!({"event": "start", "version": VERSION}));
        running
    }

    pub fn tell(&self, what: Value) {
        if let Some(to) = &self.to {
            let _ = to.send(what);
        }
    }

    /// Asks it to end, without waiting for that.
    pub fn stop(&mut self) {
        self.to = None;
        let _ = self.ends.send(End::Wanted);
    }

    /// Ends it in the background, while the window goes on.
    pub fn end(mut self) {
        self.stop();
        self.thread.take();
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn spawn(e: &Extension, data: &Path) -> Result<Child, String> {
    let what = |e: std::io::Error| format!("cannot write to {}: {e}", data.display());
    fs::create_dir_all(data).map_err(what)?;
    let log = File::create(data.join("log")).map_err(what)?;
    // A path belongs to the folder, a name is searched as usual.
    let program = match e.run[0].as_str() {
        p if p.contains('/') => e.folder.join(crate::store::expand(p)),
        p => p.into(),
    };
    Command::new(&program)
        .args(&e.run[1..])
        .current_dir(&e.folder)
        .env("HULI_DATA", data)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(log)
        // Its own group, so that everything it starts ends with it.
        .process_group(0)
        .spawn()
        .map_err(|e| format!("cannot start {}: {e}", program.display()))
}

fn read(out: impl Read, state: &Mutex<Shown>, ctx: &egui::Context) {
    let mut out = BufReader::new(out);
    loop {
        let mut line = Vec::new();
        match out.by_ref().take(LONGEST).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) if line.trim_ascii().is_empty() => continue,
            Ok(_) => {}
        }
        let said = serde_json::from_slice::<Said>(&line);
        let mut s = state.lock().unwrap();
        match said {
            Ok(said) => {
                s.problem = None;
                let parts = [said.show, said.top, said.side, said.bar, said.dock, said.settings];
                let Shown { items, top, side, bar, dock, settings, count, .. } = &mut *s;
                for (new, old) in parts.into_iter().zip([items, top, side, bar, dock, settings]) {
                    if let Some(new) = new {
                        *old = Arc::new(new);
                        *count += 1;
                    }
                }
                s.view = said.view.unwrap_or(std::mem::take(&mut s.view));
                s.backdrop = said.backdrop.unwrap_or(std::mem::take(&mut s.backdrop));
                s.sound = said.sound.unwrap_or(std::mem::take(&mut s.sound));
                s.open |= said.open;
                s.mark = said.mark.unwrap_or(s.mark);
                s.say = said.say.map(|t| t.chars().take(200).collect()).or(s.say.take());
                let room = (64 * 1024usize).saturating_sub(s.insert.len());
                s.insert.extend(said.insert.iter().flat_map(|t| t.chars()).take(room));
            }
            Err(e) => s.problem = Some(format!("huli does not understand what it says: {e}")),
        }
        drop(s);
        ctx.request_repaint_after(Duration::from_millis(30));
    }
}

/// Ends the program and its group. Returns its exit code.
fn end(child: &mut Child, by_itself: bool) -> Option<i32> {
    // It leads its group, which has the same number. That stays taken until `wait`.
    let group = -(child.id() as i32);
    let start = Instant::now();
    let mut asked = false;
    while !has_ended(child) && start.elapsed() < GRACE {
        // Its closed input is the first sign, a signal the second.
        if !asked && start.elapsed() > Duration::from_millis(if by_itself { 0 } else { 300 }) {
            unsafe { libc::kill(group, libc::SIGTERM) };
            asked = true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    unsafe { libc::kill(group, libc::SIGKILL) };
    child.wait().ok().and_then(|s| s.code())
}

/// Whether the process has ended, without giving its number free.
fn has_ended(child: &Child) -> bool {
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let how = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    unsafe { libc::waitid(libc::P_PID, child.id(), &mut info, how) == 0 && info.si_pid() != 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait(what: &str, mut ok: impl FnMut() -> bool) {
        let start = Instant::now();
        while !ok() {
            assert!(start.elapsed() < Duration::from_secs(5), "{what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_folder_describes_an_extension() {
        let dir = std::env::temp_dir().join(format!("huli-extensions-{}", std::process::id()));
        for (id, text) in [("den", r#"{"name": "Den", "run": ["sh", "den.sh"], "icon": [[[4, 4], [20, 20]]]}"#), ("odd", r#"{"name": "Odd"}"#), ("none", "")] {
            fs::create_dir_all(dir.join(id)).unwrap();
            if !text.is_empty() {
                fs::write(dir.join(id).join("extension.json"), text).unwrap();
            }
        }
        let list = load(&dir);
        assert_eq!(list.all.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["den"]);
        let why = [("none".to_owned(), "there is no extension.json in it".to_owned()), ("odd".to_owned(), "it does not say which program to run".to_owned())];
        assert_eq!(list.broken, why);
        for bad in [r#"{"name": "x", "run": ["x"], "icon": [[[4, 99]]]}"#, r#"{"name": "x", "run": ["x"], "commands": [{"name": "A b"}]}"#, r#"{"name": "", "run": ["x"]}"#] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn it_shows_what_it_says_and_ends_with_all_it_started() {
        let dir = std::env::temp_dir().join(format!("huli-extension-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        // It ignores the end of its input, and has started something else.
        let script = "sleep 60 & echo $! > pid\nread a; read b\necho '{\"show\": [{\"type\": \"text\", \"text\": \"hi\"}], \"mark\": true}'\necho nonsense\necho \"$b\" > got\nwait";
        let e = Extension { name: "x".into(), run: vec!["sh".into(), "-c".into(), script.into()], folder: dir.clone(), ..Default::default() };
        let r = Running::start(&e, dir.join("data"), egui::Context::default());
        r.tell(json!({"event": "open"}));
        wait("the panel", || r.shown.lock().unwrap().problem.is_some());
        let s = r.shown.lock().unwrap();
        assert!(s.mark && *s.items == [Item::Text { text: "hi".into(), style: Style::Normal, id: String::new() }] && s.ended.is_none());
        drop(s);
        wait("the event", || fs::read_to_string(dir.join("got")).is_ok_and(|g| g == "{\"event\":\"open\"}\n"));
        let pid: i32 = fs::read_to_string(dir.join("pid")).unwrap().trim().parse().unwrap();
        drop(r);
        wait("its child to end", || unsafe { libc::kill(pid, 0) } != 0);

        let e = Extension { run: vec!["sh".into(), "-c".into(), "echo a bad den >&2; exit 3".into()], ..e };
        let r = Running::start(&e, dir.join("data"), egui::Context::default());
        wait("its end", || r.shown.lock().unwrap().ended.as_deref() == Some("it has ended with the code 3: a bad den"));
        let e = Extension { run: vec!["/no/den".into()], ..e };
        let r = Running::start(&e, dir.join("data"), egui::Context::default());
        wait("the failure", || r.shown.lock().unwrap().ended.as_deref().is_some_and(|e| e.starts_with("cannot start /no/den")));
        fs::remove_dir_all(&dir).unwrap();
    }
}
