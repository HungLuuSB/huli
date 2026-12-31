//! Completes the last word of a command, as Tab does in a terminal: programs and files.

use crate::shell;
use crate::store::expand;
use std::collections::BTreeSet;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// More than this nobody reads through.
const MOST: usize = 200;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    /// The text before the word.
    pub before: String,
    /// What all options start with.
    pub shared: String,
    /// The word in each of its possible forms. A folder ends with "/", and the rest with a space.
    pub options: Vec<String>,
}

/// The last word of a command.
#[derive(Debug, PartialEq)]
struct Word {
    start: usize,
    /// What it means, without quotes.
    value: String,
    /// The quote that is still open.
    quote: Option<char>,
    /// It names the program to run.
    program: bool,
}

fn word(line: &str) -> Word {
    let mut w = Word { start: 0, value: String::new(), quote: None, program: true };
    let mut chars = line.char_indices();
    while let Some((i, c)) = chars.next() {
        let next = i + c.len_utf8();
        match (w.quote, c) {
            (Some(q), _) if c == q => w.quote = None,
            (Some('\''), _) => w.value.push(c),
            (_, '\\') => w.value.extend(chars.next().map(|(_, c)| c)),
            (Some(_), _) => w.value.push(c),
            (None, '\'' | '"') => w.quote = Some(c),
            (None, '|' | '&' | ';' | '(' | '\n') => w = Word { start: next, value: String::new(), quote: None, program: true },
            (None, '<' | '>' | '=') => w = Word { start: next, value: String::new(), quote: None, program: false },
            (None, _) if c.is_whitespace() => {
                // The program after "sudo" is one too.
                let program = w.program && (w.start == i || w.value == "sudo");
                w = Word { start: next, value: String::new(), quote: None, program };
            }
            _ => w.value.push(c),
        }
    }
    w
}

/// Writes a word so that the shell reads it as it is.
fn quoted(value: &str, quote: Option<char>, whole: bool) -> String {
    let plain = |q| !value.contains(q) && (q == '\'' || !value.contains(['$', '`', '\\', '!']));
    if let Some(q) = quote.filter(|q| plain(*q)) {
        return format!("{q}{value}{}", if whole { q.to_string() } else { String::new() });
    }
    let (home, rest) = value.split_at(if value.starts_with("~/") { 2 } else { 0 });
    let mut out = home.to_owned();
    for c in rest.chars() {
        if c.is_whitespace() || "\\'\"$&;|<>()[]{}*?!#~`".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn is_program(path: &Path) -> bool {
    path.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Looks for what the end of the text can become. The command in it starts after `skip` bytes.
pub fn find(text: &str, skip: usize, folder: &Path) -> Found {
    let w = word(&text[skip..]);
    let mut all = BTreeSet::new();
    if w.program && !w.value.contains('/') {
        if w.value.is_empty() {
            return Found::default();
        }
        let path = shell::path(shell::venv(folder).as_deref());
        for e in std::env::split_paths(&path).filter_map(|d| d.read_dir().ok()).flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with(&w.value) && !all.contains(&name) && is_program(&e.path()) {
                all.insert(name);
            }
        }
    } else {
        let (place, typed) = w.value.rfind('/').map_or(("", w.value.as_str()), |i| w.value.split_at(i + 1));
        for e in folder.join(expand(place)).read_dir().into_iter().flatten().flatten() {
            let Ok(name) = e.file_name().into_string() else { continue };
            if !name.starts_with(typed) || name.starts_with('.') && !typed.starts_with('.') {
                continue;
            }
            let is_folder = e.path().is_dir();
            if !w.program || is_folder || is_program(&e.path()) {
                all.insert(format!("{place}{name}{}", if is_folder { "/" } else { "" }));
            }
        }
    }
    let mut options: Vec<String> = all
        .iter()
        .map(|v| {
            let whole = !v.ends_with('/');
            quoted(v, w.quote, whole) + if whole { " " } else { "" }
        })
        .collect();
    let shared = shared(&options);
    options.truncate(MOST);
    Found { before: text[..skip + w.start].to_owned(), shared, options }
}

/// What all of these start with.
fn shared(all: &[String]) -> String {
    let Some(mut s) = all.first().map(|s| s.trim_end()) else { return String::new() };
    for o in all {
        let same = s.char_indices().zip(o.chars()).find(|((_, a), b)| a != b).map_or(s.len().min(o.len()), |((i, _), _)| i);
        s = &s[..same];
    }
    // Not the half of an escaped character.
    let half = s.chars().rev().take_while(|c| *c == '\\').count() % 2;
    s[..s.len() - half].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_last_word() {
        let of = |line: &str| {
            let w = word(line);
            (line[w.start..].to_owned(), w.value, w.program)
        };
        let is = |raw: &str, value: &str, program| (raw.to_owned(), value.to_owned(), program);
        assert_eq!(of("car"), is("car", "car", true));
        assert_eq!(of("  sudo pac"), is("pac", "pac", true));
        assert_eq!(of("cat a/b"), is("a/b", "a/b", false));
        assert_eq!(of("cat a | gr"), is("gr", "gr", true));
        assert_eq!(of("x && y "), is("", "", false));
        assert_eq!(of(r"cat my\ fi"), is(r"my\ fi", "my fi", false));
        assert_eq!(of("cat 'my fi"), is("'my fi", "my fi", false));
        assert_eq!(of("x --to=sr"), is("sr", "sr", false));
        assert_eq!(of("echo ä>ü"), is("ü", "ü", false));
    }

    #[test]
    fn completes_files_and_programs() {
        let dir = std::env::temp_dir().join(format!("huli-complete-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src/deep")).unwrap();
        std::fs::create_dir_all(dir.join(".venv/bin")).unwrap();
        for f in ["my den.txt", "my dens.txt", "it's", ".hidden", "src/main.rs", "src/map.rs", ".venv/bin/python", ".venv/bin/huli-own-tool"] {
            std::fs::write(dir.join(f), "").unwrap();
        }
        std::fs::set_permissions(dir.join(".venv/bin/huli-own-tool"), PermissionsExt::from_mode(0o755)).unwrap();
        let find = |s: &str| {
            let f = find(s, 1, &dir);
            (f.before, f.shared, f.options)
        };
        let found = |before: &str, shared: &str, options: &[&str]| (before.to_owned(), shared.to_owned(), options.iter().map(|o| o.to_string()).collect::<Vec<_>>());
        assert_eq!(find("!cat sr"), found("!cat ", "src/", &["src/"]));
        assert_eq!(find("!cat src/ma"), found("!cat ", "src/ma", &["src/main.rs ", "src/map.rs "]));
        assert_eq!(find("!cat my"), found("!cat ", r"my\ den", &[r"my\ den.txt ", r"my\ dens.txt "]));
        assert_eq!(find("!cat \"my dens"), found("!cat ", "\"my dens.txt\"", &["\"my dens.txt\" "]));
        assert_eq!(find("!cat i"), found("!cat ", r"it\'s", &[r"it\'s "]));
        assert_eq!(find("!cat .h").2, [".hidden "]);
        assert!(!find("!cat ").2.iter().any(|o| o.starts_with('.')));
        assert_eq!(find("!huli-own"), found("!", "huli-own-tool", &["huli-own-tool "]), "programs of the venv count");
        assert!(find("!l").2.contains(&"ls ".to_owned()));
        assert_eq!(find("!").2.len(), 0);
        assert_eq!(find("!./s").2, ["./src/"]);
        assert_eq!(find("!cat nothing").2.len(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
