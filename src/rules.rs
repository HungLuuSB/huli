//! Decides which of the agent's wishes need an answer from the user.

use crate::agent::{ASK, Answer, HELPER, Question};
use crate::python::PYTHON;
use crate::store::{Access, Config};
use crate::web;
use serde_json::json;

/// What to answer by itself. `None` asks the user.
///
/// `sandbox` says whether commands can run without internet and with write access only to
/// the project, and `failed` that this very command already failed there.
pub fn answer(q: &Question, config: &Config, sandbox: bool, failed: bool) -> Option<Answer> {
    if web::is_web(&q.tool) {
        return online(q, config.access);
    }
    match (config.access, q.tool.as_str()) {
        (Access::Ask, _) => None,
        (Access::Full, _) => Some(Answer::Allow),
        (Access::Auto, "bash") => {
            let command = q.input["command"].as_str()?;
            match () {
                _ if list(&config.ask_first).any(|rule| mentions(command, &rule)) => None,
                _ if list(&config.run_freely).any(|rule| is_plain(command, &rule)) => Some(Answer::Allow),
                _ if !sandbox || failed => None,
                _ => Some(Answer::Sandbox),
            }
        }
        (Access::Auto, "edit" | "write") if !q.outside && !q.git => Some(Answer::Allow),
        (Access::Auto, _) => None,
    }
}

/// The same for a task from the queue, where nobody can be asked, whatever the access is. It may do what
/// it wants in its copy of the project, and commands only run in the sandbox.
pub fn alone(q: &Question, config: &Config, sandbox: bool) -> Answer {
    let allowed = match q.tool.as_str() {
        tool if web::is_web(tool) => online(q, Access::Auto).is_some(),
        "bash" => match q.input["command"].as_str() {
            Some(command) if list(&config.run_freely).any(|rule| is_plain(command, &rule)) => true,
            Some(_) if sandbox => return Answer::Sandbox,
            _ => false,
        },
        "edit" | "write" => !q.outside && !q.git,
        _ => false,
    };
    if allowed { Answer::Allow } else { Answer::Deny }
}

/// The same for the web. A page that nobody named yet may be an address the model made up, and
/// could carry something private out in its name.
pub fn online(q: &Question, access: Access) -> Option<Answer> {
    match access {
        Access::Ask => None,
        Access::Auto => (q.tool == web::SEARCH || q.known).then_some(Answer::Allow),
        Access::Full => Some(Answer::Allow),
    }
}

/// Whether a tool of Code mode works by itself, in a few words for the user.
pub fn standing(tool: &str, config: &Config, sandbox: bool) -> &'static str {
    let known = Question { tool: tool.into(), input: json!({"command": "any"}), known: true, ..Default::default() };
    let new = Question { known: false, ..known.clone() };
    let free = |q: &Question| answer(q, config, sandbox, false);
    match tool {
        web::SEARCH | web::READ if !config.web => "off",
        PYTHON if !config.python => "off",
        PYTHON => "in the sandbox",
        // These can only read. Outside of the project they ask, except with full access.
        "read" | "ls" | "find" | "grep" | HELPER | ASK => "allowed",
        _ => match (free(&known), free(&new)) {
            (Some(Answer::Sandbox), _) => "in the sandbox",
            (Some(Answer::Allow), Some(Answer::Allow)) => "allowed",
            (Some(Answer::Allow), _) => "asks for new pages",
            _ => "asks first",
        },
    }
}

/// The rules of a setting, each as its words.
fn list(rules: &str) -> impl Iterator<Item = Vec<&str>> {
    rules.split(',').map(|r| r.split_whitespace().collect::<Vec<_>>()).filter(|r| !r.is_empty())
}

/// Whether the words stand next to each other anywhere in a command, also with a path
/// before a program's name.
fn mentions(command: &str, rule: &[&str]) -> bool {
    let words: Vec<&str> = command
        .split(|c: char| !(c.is_alphanumeric() || "_-./+".contains(c)))
        .filter(|w| !w.is_empty())
        .map(|w| w.rsplit('/').next().unwrap_or(w))
        .collect();
    words.windows(rule.len()).any(|w| w == rule)
}

/// Whether it is one simple command that starts with these words: nothing in it can start
/// another one.
fn is_plain(command: &str, rule: &[&str]) -> bool {
    let simple = command.chars().all(|c| c.is_alphanumeric() || " _-./:=@%+,".contains(c));
    let words: Vec<&str> = command.split(' ').filter(|w| !w.is_empty()).collect();
    simple && words.starts_with(rule)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(access: Access) -> Config {
        Config { access, ask_first: "rm, git push".into(), run_freely: "cargo test, ls".into(), ..Default::default() }
    }

    fn bash(command: &str) -> Question {
        Question { tool: "bash".into(), input: json!({"command": command}), ..Default::default() }
    }

    #[test]
    fn a_task_asks_nobody_and_stays_in_its_copy() {
        let edit = |outside, git| Question { tool: "edit".into(), outside, git, ..Default::default() };
        let read = Question { tool: "read".into(), outside: true, ..Default::default() };
        for access in [Access::Ask, Access::Auto, Access::Full] {
            let c = config(access);
            assert_eq!(alone(&edit(false, false), &c, true), Answer::Allow);
            assert_eq!([edit(true, false), edit(false, true), read.clone()].map(|q| alone(&q, &c, true)), [Answer::Deny; 3]);
            // Words that ask first elsewhere only reach the copy here.
            assert_eq!(["rm -r src", "curl x"].map(|c2| alone(&bash(c2), &c, true)), [Answer::Sandbox; 2]);
            assert_eq!((alone(&bash("make"), &c, false), alone(&bash("cargo test --lib"), &c, false)), (Answer::Deny, Answer::Allow));
        }
    }

    #[test]
    fn tells_what_a_tool_may_do() {
        let all = |c: &Config, sandbox| ["read", "edit", "bash", web::SEARCH, web::READ].map(|t| standing(t, c, sandbox));
        assert_eq!(all(&config(Access::Ask), true), ["allowed", "asks first", "asks first", "off", "off"]);
        let on = |access| Config { web: true, ..config(access) };
        assert_eq!(all(&on(Access::Ask), true), ["allowed", "asks first", "asks first", "asks first", "asks first"]);
        assert_eq!(all(&on(Access::Auto), true), ["allowed", "allowed", "in the sandbox", "allowed", "asks for new pages"]);
        assert_eq!(standing("bash", &on(Access::Auto), false), "asks first");
        assert_eq!(all(&on(Access::Full), true), ["allowed"; 5]);
    }

    #[test]
    fn asks_about_everything_at_first() {
        assert_eq!(Config::default().access, Access::Ask);
        assert_eq!(answer(&bash("ls"), &config(Access::Ask), true, false), None);
        assert_eq!(answer(&Question { tool: "edit".into(), ..Default::default() }, &config(Access::Ask), true, false), None);
    }

    #[test]
    fn auto_follows_the_rules() {
        let c = config(Access::Auto);
        let command = |s: &str| answer(&bash(s), &c, true, false);
        assert_eq!(command("python x.py | head"), Some(Answer::Sandbox));
        assert_eq!(command("cargo test --lib"), Some(Answer::Allow));
        for s in ["cargo test; id", "cargo test $(id)", "cargo test\nid", "cargo test `id`", "cargo test > x", "cargo test & id", "cargo tester", "x cargo test"] {
            assert_eq!(command(s), Some(Answer::Sandbox), "{s}");
        }
        for s in ["rm a", "ls && rm -rf .", "/bin/rm a", "x=$(rm a)", "\"rm\" a", "git push", "cd a;git push -f", "ls rm"] {
            assert_eq!(command(s), None, "{s}");
        }
        assert_eq!(command("rmdir a"), Some(Answer::Sandbox));
        assert_eq!(answer(&bash("curl x"), &c, true, true), None, "failed in the sandbox");
        assert_eq!(answer(&bash("curl x"), &c, false, false), None, "no sandbox");
        let file = |tool: &str, outside, git| answer(&Question { tool: tool.into(), outside, git, ..Default::default() }, &c, true, false);
        assert_eq!(file("edit", false, false), Some(Answer::Allow));
        assert_eq!(file("write", true, false), None);
        assert_eq!(file("edit", false, true), None);
        assert_eq!(file("read", true, false), None);
    }

    #[test]
    fn auto_opens_only_pages_that_were_named() {
        let web = |tool: &str, known| Question { tool: tool.into(), known, ..Default::default() };
        let c = config(Access::Auto);
        assert_eq!(answer(&web("web_search", false), &c, true, false), Some(Answer::Allow));
        assert_eq!(answer(&web("web_read", true), &c, true, false), Some(Answer::Allow));
        assert_eq!(answer(&web("web_read", false), &c, true, false), None);
        assert_eq!(answer(&web("web_search", true), &config(Access::Ask), true, false), None);
    }

    #[test]
    fn full_never_asks() {
        let q = Question { tool: "write".into(), outside: true, git: true, ..Default::default() };
        assert_eq!(answer(&q, &config(Access::Full), false, false), Some(Answer::Allow));
        assert_eq!(answer(&bash("rm x"), &config(Access::Full), true, false), Some(Answer::Allow));
    }
}
