//! A plan for the agent: it only reads and writes down the steps, the user changes and starts
//! them, and then it gets one step after the other.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plan {
    pub steps: Vec<String>,
    /// How many steps are done, once the user has started it.
    pub done: Option<usize>,
}

const MOST: usize = 20;

/// The request for a plan, or for a change of the one before.
pub fn request(task: &str) -> String {
    format!(
        "{task}\n\n[Only make a plan for this now. The tools bash, edit and write do not work \
         until the user agrees, so use read, ls, find and grep, and read only what the plan needs. Ask if something \
         important is unclear. End your answer with the plan as a numbered list, one line for each \
         step, with 1 to 8 steps. Each step is one piece of work with its files, that can be done after the ones \
         before it. Leave out a step for a last test, that happens anyway. If there was a plan before, write the \
         whole list again with what is different now.]"
    )
}

impl Plan {
    /// The plan as a numbered list.
    fn list(&self) -> String {
        self.steps.iter().enumerate().map(|(i, s)| format!("{}. {s}\n", i + 1)).collect()
    }

    /// The next piece of work: how the chat shows it, and what the model gets.
    pub fn next(&self) -> Option<(String, String)> {
        let done = self.done?;
        let Some(step) = self.steps.get(done) else {
            let prompt = format!(
                "All steps of this plan are done:\n{}\nCheck the result now. Run the tests of the project if it has \
                 any, and repair what the plan broke. Then say in at most four sentences what is different now, and \
                 what is still open.",
                self.list()
            );
            return Some(("check the result".into(), prompt));
        };
        let (n, all) = (done + 1, self.steps.len());
        let prompt = format!(
            "The user has approved this plan:\n{}\nDo step {n} now, and nothing of the later steps: {step}\n\nWhen it is \
             done, say in one sentence what you did. If it cannot be done, begin your answer with \"stuck:\" and say why.",
            self.list()
        );
        Some((format!("step {n} of {all}: {step}"), prompt))
    }

    /// Whether the user can still change it.
    pub fn is_draft(&self) -> bool {
        self.done.is_none()
    }
}

/// Whether the model says that it could not do a step.
pub fn is_stuck(reply: &str) -> bool {
    reply.trim_start_matches(|c: char| !c.is_alphabetic()).get(..5).is_some_and(|s| s.eq_ignore_ascii_case("stuck"))
}

/// The last numbered list of a reply.
pub fn steps(reply: &str) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    let mut open = false;
    let mut code = false;
    for line in reply.lines() {
        let text = line.trim_start();
        if text.starts_with("```") {
            code = !code;
            continue;
        }
        let inset = line.len() - text.len();
        if code || text.is_empty() {
            continue;
        }
        let bare = text.trim_start_matches(['*', '#', ' ']);
        let digits = bare.bytes().take_while(u8::is_ascii_digit).count();
        let step = bare[digits..].strip_prefix(['.', ')']).filter(|r| digits > 0 && digits < 3 && r.starts_with([' ', '*']));
        match step {
            Some(step) if inset < 3 => {
                if !open || bare[..digits] == *"1" {
                    all.clear();
                }
                open = true;
                all.push(clean(step));
            }
            // Details of a step belong to it, other text ends the list.
            _ if open && inset > 1 => {
                if let Some(last) = all.last_mut() {
                    *last = format!("{last} {}", clean(text.trim_start_matches(['-', '*', '•'])));
                }
            }
            _ => open = false,
        }
    }
    all.retain(|s| !s.is_empty());
    all.truncate(MOST);
    all
}

fn clean(step: &str) -> String {
    step.replace("**", "").trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_steps() {
        let reply = "I read it. 2 things:\n1. old\n2. list\n\nThe plan:\n\n1. **Fix** `a.rs`: the sum\n   - and its test\n\n2) Add 3. thing\n```\n3. not this\n```\n**3. Say so**\n\nShall I?";
        assert_eq!(steps(reply), ["Fix `a.rs`: the sum and its test", "Add 3. thing", "Say so"]);
        assert_eq!(steps("Which file do you mean?"), [""; 0]);
        assert_eq!(steps("In 2026. Yes.\n2026. no\n1.5 is not one"), [""; 0]);
        assert_eq!(steps("# Plan\n1. ä\n2. b"), ["ä", "b"]);
        assert_eq!(steps(&"1. x\n2. y\n".repeat(3)), ["x", "y"]);
    }

    #[test]
    fn goes_step_by_step_and_checks_at_the_end() {
        let mut p = Plan { steps: vec!["a".into(), "b".into()], done: None };
        assert!(p.next().is_none() && p.is_draft());
        p.done = Some(1);
        let (shown, prompt) = p.next().unwrap();
        assert_eq!(shown, "step 2 of 2: b");
        assert!(prompt.contains("1. a\n2. b\n") && prompt.contains("Do step 2 now"));
        p.done = Some(2);
        assert_eq!(p.next().unwrap().0, "check the result");
    }

    #[test]
    fn hears_that_it_is_stuck() {
        assert!(is_stuck("stuck: no file") && is_stuck("**Stuck:** no") && !is_stuck("Done.") && !is_stuck("ä") && !is_stuck("It was stuck"));
    }
}
