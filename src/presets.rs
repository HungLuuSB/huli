//! Presets: instructions and settings for the model under one name, each in a JSON file that can be
//! shared. They never change what the model may do, where anything is sent, or which program runs.

use crate::store::{Config, Thinking};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// The settings themselves, without a preset.
pub const OWN: &str = "huli";
const BUILT_IN: [&str; 3] =
    [include_str!("../assets/presets/coder.json"), include_str!("../assets/presets/senior.json"), include_str!("../assets/presets/teacher.json")];
/// Larger files would fill the context by themselves.
const LARGEST: u64 = 64 * 1024;
const LONGEST_NAME: usize = 40;

/// What is not in a preset stays as it is in the settings.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preset {
    pub name: String,
    /// One text, or a list of lines. JSON has no texts of several lines.
    #[serde(deserialize_with = "joined", serialize_with = "split", skip_serializing_if = "String::is_empty")]
    pub instructions: String,
    /// New chats with this model get the preset by themselves. A part of its name is enough.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking: Option<Thinking>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thinking_budget: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    top_p: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    top_k: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    min_p: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    repeat_penalty: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    presence_penalty: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    frequency_penalty: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dry_multiplier: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stop: Option<String>,
    /// Everything else in the file. It has no effect, and stays there when the preset is changed.
    #[serde(flatten)]
    other: BTreeMap<String, Value>,
    /// Nothing for one that comes with Huli.
    #[serde(skip)]
    file: Option<PathBuf>,
}

fn joined<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged, expecting = "instructions have to be a text or a list of texts")]
    enum Text {
        One(String),
        Lines(Vec<String>),
    }
    Ok(match Text::deserialize(d)? {
        Text::One(s) => s,
        Text::Lines(l) => l.join("\n"),
    })
}

fn split<S: Serializer>(text: &str, s: S) -> Result<S::Ok, S::Error> {
    s.collect_seq(text.lines())
}

/// Names of models are written in many ways.
fn plain(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

impl Preset {
    /// The instructions and the parameters of these settings. Parameters that the server chooses stay out.
    pub fn of(name: &str, c: &Config, model: Option<String>) -> Self {
        let (s, number, count) = (&c.sampling, |v: f32| (v != 0.0).then_some(v), |n: u32| (n != 0).then_some(n));
        Self {
            name: name.trim().to_owned(),
            instructions: c.system_prompt.trim().to_owned(),
            model,
            thinking: Some(c.thinking),
            thinking_budget: count(c.thinking_budget),
            temperature: Some(c.temperature),
            top_p: number(s.top_p),
            top_k: count(s.top_k),
            min_p: number(s.min_p),
            repeat_penalty: number(s.repeat_penalty),
            presence_penalty: number(s.presence_penalty),
            frequency_penalty: number(s.frequency_penalty),
            dry_multiplier: number(s.dry_multiplier),
            max_tokens: count(s.max_tokens),
            stop: Some(s.stop.clone()).filter(|s| !s.is_empty()),
            ..Self::default()
        }
    }

    /// Takes over what the user has changed while it was over the settings. The rest stays unsaid.
    pub fn take(&mut self, before: &Config, after: &Config) {
        fn put<T: Clone + PartialEq>(to: &mut Option<T>, before: &T, after: &T) {
            if before != after {
                *to = Some(after.clone());
            }
        }
        put(&mut self.thinking_budget, &before.thinking_budget, &after.thinking_budget);
        put(&mut self.temperature, &before.temperature, &after.temperature);
        let (b, a) = (&before.sampling, &after.sampling);
        put(&mut self.top_p, &b.top_p, &a.top_p);
        put(&mut self.top_k, &b.top_k, &a.top_k);
        put(&mut self.min_p, &b.min_p, &a.min_p);
        put(&mut self.repeat_penalty, &b.repeat_penalty, &a.repeat_penalty);
        put(&mut self.presence_penalty, &b.presence_penalty, &a.presence_penalty);
        put(&mut self.frequency_penalty, &b.frequency_penalty, &a.frequency_penalty);
        put(&mut self.dry_multiplier, &b.dry_multiplier, &a.dry_multiplier);
        put(&mut self.max_tokens, &b.max_tokens, &a.max_tokens);
        put(&mut self.stop, &b.stop, &a.stop);
    }

    /// Puts it over the settings.
    pub fn apply(&self, c: &mut Config) {
        fn put<T: Clone>(to: &mut T, from: &Option<T>) {
            from.iter().for_each(|v| *to = v.clone());
        }
        let share = |v: Option<f32>, most: f32| v.map(|v| v.clamp(0.0, most));
        if !self.instructions.trim().is_empty() {
            c.system_prompt = self.instructions.trim().to_owned();
        }
        put(&mut c.thinking, &self.thinking);
        put(&mut c.thinking_budget, &self.thinking_budget);
        put(&mut c.temperature, &share(self.temperature, 2.0));
        let s = &mut c.sampling;
        put(&mut s.top_p, &share(self.top_p, 1.0));
        put(&mut s.top_k, &self.top_k);
        put(&mut s.min_p, &share(self.min_p, 1.0));
        put(&mut s.repeat_penalty, &share(self.repeat_penalty, 2.0));
        put(&mut s.presence_penalty, &share(self.presence_penalty, 2.0));
        put(&mut s.frequency_penalty, &share(self.frequency_penalty, 2.0));
        put(&mut s.dry_multiplier, &share(self.dry_multiplier, 2.0));
        put(&mut s.max_tokens, &self.max_tokens);
        put(&mut s.stop, &self.stop);
    }

    pub fn is_for(&self, model: &str) -> bool {
        self.model.as_deref().map(plain).is_some_and(|m| !m.is_empty() && plain(model).contains(&m))
    }

    pub fn is_built_in(&self) -> bool {
        self.file.is_none()
    }

    /// The file that holds it, if it has one.
    pub fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    /// Its settings, in words.
    pub fn facts(&self) -> String {
        // Through its text, because that has the short form of the numbers.
        let all: Value = serde_json::to_string(self).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        let all = all.as_object().into_iter().flatten().filter(|(k, _)| !["name", "instructions"].contains(&k.as_str()) && !self.other.contains_key(*k));
        all.map(|(k, v)| format!("{} {}", k.replace('_', " "), v.as_str().map_or_else(|| v.to_string(), str::to_owned))).collect::<Vec<_>>().join(" · ")
    }

    /// What the file has that a preset can't set.
    pub fn ignored(&self) -> String {
        self.other.keys().map(|k| k.chars().take(LONGEST_NAME).collect()).collect::<Vec<String>>().join(", ")
    }

    /// Writes it into the folder, over the file it has there already.
    pub fn save(&self, folder: &Path) -> std::io::Result<()> {
        let known = load(folder).all.into_iter().find(|p| plain(&p.name) == plain(&self.name)).and_then(|p| p.file);
        let path = known.unwrap_or_else(|| {
            let name: String = self.name.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
            folder.join(format!("{name}.json"))
        });
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        crate::store::write(&path, (text + "\n").as_bytes())
    }
}

/// Why a name can't be used.
pub fn refused(name: &str) -> Option<&'static str> {
    match plain(name).as_str() {
        "" => Some("it has no name"),
        OWN => Some("the name huli belongs to your settings"),
        _ if name.chars().count() > LONGEST_NAME => Some("its name is longer than 40 letters"),
        _ if name.chars().any(char::is_control) => Some("its name has to be one line"),
        _ => None,
    }
}

/// What is in the folder for the presets, and what comes with Huli.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Presets {
    pub all: Vec<Preset>,
    /// The files that can't be used, and why.
    pub broken: Vec<(String, String)>,
}

/// A file with the name of a built-in preset takes its place.
pub fn load(folder: &Path) -> Presets {
    let mut all: Vec<Preset> = BUILT_IN.iter().map(|p| parse(p).expect("the built-in presets are valid")).collect();
    let mut broken = Vec::new();
    let mut files: Vec<PathBuf> = fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).collect();
    files.retain(|f| f.extension().is_some_and(|e| e == "json"));
    files.sort();
    for file in files {
        match read(&file) {
            Ok(p) => {
                let p = Preset { file: Some(file.clone()), ..p };
                match all.iter_mut().find(|o| plain(&o.name) == plain(&p.name)) {
                    Some(o) if o.file.is_none() => *o = p,
                    Some(_) => broken.push((name(&file), "another one has the same name".into())),
                    None => all.push(p),
                }
            }
            Err(why) => broken.push((name(&file), why)),
        }
    }
    Presets { all, broken }
}

fn name(file: &Path) -> String {
    file.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn read(file: &Path) -> Result<Preset, String> {
    match fs::metadata(file) {
        Ok(m) if m.is_file() && m.len() > LARGEST => return Err("it is larger than 64 KB".into()),
        Ok(m) if m.is_file() => {}
        _ => return Err("it is not a file".into()),
    }
    parse(&fs::read_to_string(file).map_err(|_| "it can't be read")?)
}

fn parse(text: &str) -> Result<Preset, String> {
    let mut p: Preset = serde_json::from_str(text).map_err(|e| e.to_string())?;
    p.name = p.name.trim().to_owned();
    match refused(&p.name) {
        Some(why) => Err(why.into()),
        None => Ok(p),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preset_changes_only_what_it_may() {
        let text = r#"{"name": " Fox ", "instructions": ["one", "two"], "thinking": "low", "temperature": 9, "top_k": 20,
            "access": "full", "server_command": "rm", "web": true, "model": "fox 1b"}"#;
        let p = parse(text).unwrap();
        let own = Config { system_prompt: "own".into(), ..Config::default() };
        let mut c = own.clone();
        p.apply(&mut c);
        assert_eq!((c.system_prompt.as_str(), c.thinking, c.temperature, c.sampling.top_k), ("one\ntwo", Thinking::Low, 2.0, 20));
        assert_eq!((c.access, &c.server_command, c.web), (own.access, &own.server_command, own.web));
        assert_eq!(p.ignored(), "access, server_command, web");
        assert_eq!(p.facts(), "model fox 1b · temperature 9.0 · thinking low · top k 20");
        assert!(p.is_for("Fox-1B-IQ2") && !p.is_for("Hen-1B") && !Preset::default().is_for("Fox"));
        // Only what was changed becomes its own.
        let mut mine: Preset = parse(r#"{"name": "x", "top_k": 20}"#).unwrap();
        let mut before = own.clone();
        mine.apply(&mut before);
        let mut after = before.clone();
        (after.sampling.top_k, after.sampling.min_p) = (0, 0.1);
        mine.take(&before, &after);
        assert_eq!(mine.facts(), "min p 0.1 · top k 0");
        assert!(serde_json::to_string(&p).unwrap().contains(r#""server_command":"rm""#), "kept when it is changed");
        // What it does not say stays.
        let mut c = own.clone();
        parse(r#"{"name": "x", "instructions": "a text"}"#).unwrap().apply(&mut c);
        assert_eq!(c, Config { system_prompt: "a text".into(), ..own });
        assert!(parse(r#"{"name": "Huli"}"#).is_err() && parse("{}").is_err() && parse(r#"{"name": "x", "thinking": "a lot"}"#).is_err());
    }

    #[test]
    fn presets_are_saved_and_read_again() {
        let dir = std::env::temp_dir().join(format!("huli-presets-{}", std::process::id()));
        let names = |p: &Presets| p.all.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&load(&dir)), ["coder huli", "senior huli", "teacher huli"]);
        let c = Config { system_prompt: "line\nline".into(), temperature: 0.3, ..Config::default() };
        let p = Preset::of("../Wise Fox", &c, Some("Fox-1B".into()));
        p.save(&dir).unwrap();
        p.save(&dir).unwrap();
        Preset::of("teacher huli", &c, None).save(&dir).unwrap();
        fs::write(dir.join("zz.json"), "{").unwrap();
        fs::write(dir.join("notes.txt"), "x").unwrap();
        let all = load(&dir);
        let files = fs::read_dir(&dir).unwrap().count();
        let text = fs::read_to_string(dir.join("---wise-fox.json"));
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!((names(&all), files), (vec!["coder huli".into(), "senior huli".into(), "teacher huli".into(), "../Wise Fox".into()], 4));
        let mut again = Config { system_prompt: String::new(), ..Config::default() };
        all.all[3].apply(&mut again);
        assert_eq!(again, c);
        assert!(text.unwrap().contains("\"temperature\": 0.3") && !all.all[2].is_built_in() && all.all[0].is_built_in());
        assert!(all.broken.len() == 1 && all.broken[0].0 == "zz.json");
    }
}
