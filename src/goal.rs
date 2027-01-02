//! A task that goes on until it is done: first the model writes down what done means, then it works, and then
//! another look with fresh eyes goes through these points.

use crate::{agent, plan};
use serde::{Deserialize, Serialize};

/// So often the model goes on because a point is not true yet.
pub const ROUNDS: usize = 3;
/// More points are too much for one task.
const MOST: usize = 6;
/// Huli adds this to every list. The model may choose points that are easier than what the user wants, and it cannot change this one.
const ITSELF: &str = "What the task itself asks for is there, and not only a way to get it";
/// The one who judges gets no more of the report.
const LONGEST_REPORT: usize = 3_000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Goal {
    /// Empty until the model has written them down.
    pub points: Vec<Point>,
    /// How often the model went on.
    pub rounds: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Point {
    pub text: String,
    /// Nobody has looked at it while this is empty.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<State>,
    /// Where that can be seen, or what is missing.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub why: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    True,
    Open,
    /// Only the user can do something about it.
    Blocked,
}

/// The request for the points.
pub fn request(task: &str) -> String {
    format!(
        "{task}\n\n[First only find out what done means here, and change nothing. The tools bash, edit and write do not work yet, so \
         use read, ls, find and grep, and read only what this needs. End your answer with a numbered list of 1 to 5 points that are \
         true when the task is done, one line for each. Somebody who has not seen your work has to be able to check each one in the \
         files, such as “an empty name gives an error, and a test shows it”. Take only what the task asks for or clearly needs, no \
         steps of work, and no wishes of your own. If the task can mean more than one thing, take the simplest. For a question, the one \
         point is what the answer has to say. Commands have no internet, also later. If the task needs it, do not look for \
         a way around it: what cannot be done is said at the end. Huli itself adds one more point: that the result the task asks for is \
         there.]"
    )
}

/// The request for the work itself, once the points are there.
pub fn work(task: &str, goal: &Goal) -> String {
    format!(
        "Now do it. All tools work again. The task was:\n{task}\n\nIt is done when all of this is true:\n{}\nLater somebody else looks at \
         your changes and checks each point. Do not change anything that neither the task nor a point needs. When something cannot be done here, never put \
         something made up in its place: leave it, and say so in your report.",
        goal.list()
    )
}

/// The request for the one who judges. It gets the changes behind this.
pub fn judge(task: &str, goal: &Goal, check: &str, report: &str) -> String {
    format!(
        "Another agent worked on a task in this project. Find out whether it is done. Do not trust its report: look at the changes \
         below, and read the files where they do not show enough.\n\nThe task of the user:\n{task}\n\nIt is done when all of this is \
         true:\n{}\n{check}\n\nWhat the agent says about its work:\n{}\n\nJudge only these points. Something else that you would do \
         in another way is no reason for a no. End your answer with one line for each point, with its number, one of the words yes, no \
         or blocked, and the reason:\n1: yes | path:line that shows it\n2: no | what exactly is missing or wrong, and where\n3: blocked | \
         what only the user can decide or do, the rule of the project that forbids it, or that it needs the internet, which commands \
         do not have here\nSay no only when you can name what is wrong.\nThe last point is about the words of the user, and not about the other \
         points: look whether the result itself is there. When it is not, and it cannot be reached here, say blocked and what the user has to do, \
         also when everything is prepared for it. Any other point that is not true for the same reason is blocked too, \
         and not a no: a no sends the agent back to work, so it is only for what the agent can repair here.",
        goal.list(),
        agent::cut_to(report.trim().to_owned(), LONGEST_REPORT, true)
    )
}

/// What the model gets when points are open.
pub fn go_on(goal: &Goal) -> String {
    let open = |p: &Point| p.state == Some(State::Open);
    let reasons: String = goal.points.iter().enumerate().filter(|(_, p)| open(p)).map(|(i, p)| format!("{}. {}\n   {}\n", i + 1, p.text, p.why)).collect();
    format!(
        "Somebody else has looked at your changes, and says that this is not true yet:\n{reasons}\nLook at each one in the files first. \
         If it is right, repair it, and run the tests that fit. If it is wrong, change nothing for it, and name the place that shows it. \
         What was true has to stay true."
    )
}

impl Goal {
    /// Takes the points from the answer of the model. The task itself is always the last one, and without a list the only one.
    pub fn set(&mut self, answer: &str) {
        let mut all = plan::steps(answer);
        all.truncate(MOST);
        all.push(ITSELF.into());
        self.points = all.into_iter().map(|text| Point { text, ..Default::default() }).collect();
    }

    fn list(&self) -> String {
        self.points.iter().enumerate().map(|(i, p)| format!("{}. {}\n", i + 1, p.text)).collect()
    }

    /// What was said about the points is not about these files any more.
    pub fn forget(&mut self) {
        self.points.iter_mut().for_each(|p| (p.state, p.why) = (None, String::new()));
    }

    /// Takes over what the one who judges has said. A point without a clear word stays without one.
    pub fn hear(&mut self, answer: &str) {
        self.forget();
        let mut last: Option<usize> = None;
        for line in answer.lines() {
            if let Some((n, state, why)) = verdict(line) {
                last = n.checked_sub(1).filter(|i| *i < self.points.len());
                if let Some(p) = last.and_then(|i| self.points.get_mut(i)) {
                    (p.state, p.why) = (Some(state), why);
                }
            } else if let Some(p) = last.and_then(|i| self.points.get_mut(i)).filter(|p| p.why.is_empty()) {
                // Some write the reason below it.
                p.why = bare(line).to_owned();
            }
        }
    }

    pub fn count(&self, state: Option<State>) -> usize {
        self.points.iter().filter(|p| p.state == state).count()
    }
}

fn bare(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || "*_`|:-–—,.".contains(c))
}

/// A line such as "2: no | the test is missing".
fn verdict(line: &str) -> Option<(usize, State, String)> {
    let line = line.trim_start_matches(|c: char| c.is_whitespace() || "*#-_|".contains(c));
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let n = line[..digits].parse().ok()?;
    let rest = line[digits..].trim_start_matches(|c: char| c.is_whitespace() || "*_`|:.)".contains(c));
    let end = rest.find(|c: char| !c.is_alphabetic()).unwrap_or(rest.len());
    let state = match rest[..end].to_lowercase().as_str() {
        "yes" => State::True,
        "no" => State::Open,
        "blocked" => State::Blocked,
        _ => return None,
    };
    // "1. no test was removed" only says the point again.
    let after = rest[end..].trim_start_matches(['*', '_', '`', ' ']);
    let clear = after.chars().next().is_none_or(|c| "|:-–—,.(".contains(c));
    clear.then(|| (n, state, after.trim_start_matches(|c: char| c.is_whitespace() || "*_|:-–—,.".contains(c)).trim_end().to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn goal(points: &[&str]) -> Goal {
        Goal { points: points.iter().map(|p| Point { text: (*p).into(), ..Default::default() }).collect(), rounds: 0 }
    }

    #[test]
    fn the_points_are_what_the_model_lists() {
        let mut g = Goal::default();
        g.set("I read it.\n\n1. **An empty name** gives an error\n2. a test shows it\n");
        assert_eq!(g.points.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["An empty name gives an error", "a test shows it", ITSELF]);
        g.set("I do not know.");
        assert_eq!(g.points.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), [ITSELF]);
        g.set(&(1..10).map(|i| format!("{i}. x\n")).collect::<String>());
        assert_eq!((g.points.len(), g.points[MOST].text.as_str()), (MOST + 1, ITSELF));
    }

    #[test]
    fn hears_a_verdict_in_many_forms() {
        let mut g = goal(&["a", "b", "c", "d", "e", "f"]);
        g.hear(
            "I looked. 1. no test was removed\n1: yes | src/a.rs:4\n2: no | maybe\n\n**2. No** – the test is missing, see `b.rs`\n- 3) blocked: AGENTS.md forbids it\n\
             | 4 | yes | it is |\n5. **yes**\n   src/e.rs:1\n9: no | not a point",
        );
        let all: Vec<_> = g.points.iter().map(|p| (p.state, p.why.as_str())).collect();
        assert_eq!(all[0], (Some(State::True), "src/a.rs:4"));
        assert_eq!(all[1], (Some(State::Open), "the test is missing, see `b.rs`"));
        assert_eq!(all[2], (Some(State::Blocked), "AGENTS.md forbids it"));
        assert_eq!(all[3].0, Some(State::True));
        assert_eq!(all[4], (Some(State::True), "src/e.rs:1"));
        assert_eq!(all[5], (None, ""), "nobody said something about it");
        assert_eq!((g.count(Some(State::True)), g.count(Some(State::Open)), g.count(None)), (3, 1, 1));
        let more = go_on(&g);
        assert!(more.contains("2. b\n   the test is missing") && !more.contains("1. a") && !more.contains("3. c"), "{more}");
        g.hear("It all looks good to me!");
        assert_eq!(g.count(None), 6, "that is not clear enough");
    }
}
