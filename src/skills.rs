//! Skills: folders with a `SKILL.md` that holds instructions for one kind of task.
//! In a chat, "/name question" sends the instructions together with the question.

use std::fs;
use std::path::{Path, PathBuf};

/// Larger files would fill the context by themselves.
const LARGEST: u64 = 128 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Skill {
    pub name: String,
    pub about: String,
    path: PathBuf,
    body: String,
}

impl Skill {
    /// A rough count of the tokens this adds to a message.
    pub fn tokens(&self) -> u64 {
        self.body.chars().count() as u64 / 4
    }

    /// The instructions.
    pub fn text(&self) -> &str {
        self.body.trim()
    }

    /// The message to send for a question that uses this skill, and whether the chat has tools.
    pub fn prompt(&self, question: &str, tools: bool) -> String {
        let folder = self.path.parent().unwrap_or(Path::new("/")).display();
        let can = match tools {
            true => "You cannot open the files of the user in this chat, and only have the tools that you are given.",
            false => "There are no tools in this chat: you cannot run commands or open files. Tell the user what to do instead.",
        };
        let mut s = format!(
            "<skill name=\"{}\" location=\"{}\">\nReferences are relative to {folder}.\n\n{}\n</skill>\n\n{can}",
            self.name,
            self.path.display(),
            self.body.trim(),
        );
        if !question.is_empty() {
            s += "\n\n";
            s += question;
        }
        s
    }
}

/// What is in the folder for the skills.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Skills {
    pub all: Vec<Skill>,
    /// The folders that can't be used, and why.
    pub broken: Vec<(String, &'static str)>,
}

/// All skills in these folders. The first one with a name wins. Only the first folder may be missing.
pub fn load(all: &[PathBuf]) -> Skills {
    let mut skills = Skills::default();
    let mut folders = Vec::new();
    for (i, folder) in all.iter().enumerate() {
        let entries = match fs::read_dir(folder) {
            Ok(entries) => entries,
            Err(_) if i == 0 => continue,
            Err(_) => {
                skills.broken.push((folder.display().to_string(), "there is no such folder"));
                continue;
            }
        };
        let mut found: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        found.sort();
        folders.extend(found);
    }
    for folder in folders {
        let name = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if name.starts_with('.') || !folder.is_dir() {
            continue;
        }
        match read(folder.join("SKILL.md")) {
            Ok(s) if skills.all.iter().any(|other| other.name == s.name) => skills.broken.push((name, "another skill has the same name")),
            Ok(s) => skills.all.push(s),
            Err(why) => skills.broken.push((name, why)),
        }
    }
    skills.all.sort_by(|a, b| a.name.cmp(&b.name));
    skills
}

fn read(path: PathBuf) -> Result<Skill, &'static str> {
    match fs::metadata(&path) {
        Ok(m) if m.is_file() && m.len() > LARGEST => return Err("its SKILL.md is larger than 128 KB"),
        Ok(m) if m.is_file() => {}
        _ => return Err("there is no SKILL.md in it"),
    }
    let text = fs::read_to_string(&path).map_err(|_| "its SKILL.md can't be read")?;
    parse(path, &text).ok_or("its SKILL.md has to start with a name, in small letters, and a description")
}

fn parse(path: PathBuf, text: &str) -> Option<Skill> {
    let text = text.replace("\r\n", "\n");
    let (head, body) = text.strip_prefix("---\n")?.split_once("\n---")?;
    let name = field(head, "name").or_else(|| Some(path.parent()?.file_name()?.to_str()?.to_owned()))?;
    let valid = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    if name.is_empty() || !name.chars().all(valid) {
        return None;
    }
    let about = field(head, "description").filter(|d| !d.is_empty())?;
    Some(Skill { name, about, path, body: body.split_once('\n').map_or("", |b| b.1).to_owned() })
}

/// A text value of the YAML header, also when it is folded over several lines.
fn field(head: &str, key: &str) -> Option<String> {
    let mut lines = head.lines().skip_while(|l| !l.strip_prefix(key).is_some_and(|r| r.starts_with(':')));
    let first = lines.next()?[key.len() + 1..].trim();
    let first = if first.starts_with(['>', '|']) { "" } else { first };
    let more = lines.take_while(|l| l.starts_with([' ', '\t']) || l.is_empty()).map(str::trim);
    let value = std::iter::once(first).chain(more).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
    let quoted = ['"', '\''].iter().find_map(|q| value.strip_prefix(*q)?.strip_suffix(*q));
    Some(quoted.unwrap_or(&value).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn several_folders_give_their_skills() {
        let dir = std::env::temp_dir().join(format!("huli-skills-{}", std::process::id()));
        let [own, more, gone] = ["own", "more", "gone"].map(|n| dir.join(n));
        for (folder, name, about) in [(&own, "tidy", "mine"), (&more, "tidy", "theirs"), (&more, "bake", "a cake")] {
            fs::create_dir_all(folder.join(name)).unwrap();
            fs::write(folder.join(name).join("SKILL.md"), format!("---\nname: {name}\ndescription: {about}\n---\nx")).unwrap();
        }
        let s = load(&[own, more, gone.clone()]);
        assert_eq!(s.all.iter().map(|s| (s.name.as_str(), s.about.as_str())).collect::<Vec<_>>(), [("bake", "a cake"), ("tidy", "mine")]);
        assert_eq!(s.broken, [(gone.display().to_string(), "there is no such folder"), ("tidy".into(), "another skill has the same name")]);
        assert_eq!(load(&[gone]), Skills::default());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reads_names_and_folded_descriptions() {
        let p = PathBuf::from("/s/tidy/SKILL.md");
        let s = parse(p.clone(), "---\nname: tidy\ndescription: >\n  Clean up\n  a folder.\nlicense: MIT\n---\n\nDo it.\n").unwrap();
        assert_eq!((s.name.as_str(), s.about.as_str(), s.body.trim()), ("tidy", "Clean up a folder.", "Do it."));
        let sent = s.prompt("my desk", false);
        assert!(sent.contains("There are no tools") && !s.prompt("my desk", true).contains("There are no tools"));
        assert!(sent.starts_with("<skill name=\"tidy\" location=\"/s/tidy/SKILL.md\">") && sent.ends_with("\n\nmy desk"));
        assert_eq!(parse(p.clone(), "---\ndescription: \"a: b\"\n---\nx").unwrap().about, "a: b");
        assert_eq!(parse(p.clone(), "---\nname: tidy\n---\nx"), None, "no description");
        assert_eq!(parse(p, "just text"), None);
    }
}
