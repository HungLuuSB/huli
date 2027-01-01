//! What fills the context of a chat. The server only gives the sum, so the parts are estimates that
//! add up to it.

use crate::store::{Chat, Message, Role};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The instructions with the descriptions of the tools.
    Instructions,
    Summary,
    Questions,
    Files,
    Thinking,
    Replies,
    Results,
}

impl Part {
    pub const ALL: [Self; 7] = [Self::Instructions, Self::Summary, Self::Questions, Self::Files, Self::Thinking, Self::Replies, Self::Results];

    pub fn name(self) -> &'static str {
        match self {
            Self::Instructions => "instructions",
            Self::Summary => "summary",
            Self::Questions => "questions",
            Self::Files => "files",
            Self::Thinking => "thinking",
            Self::Replies => "replies",
            Self::Results => "tool results",
        }
    }
}

/// About so many tokens a text has.
fn tokens(text: &str) -> f64 {
    text.chars().count() as f64 / 4.0
}

/// What came before the first question: the first reply knows how much the model has read until then.
pub fn instructions(chat: &Chat) -> Option<u64> {
    let first = chat.messages.iter().position(|m| m.role == Role::Assistant && m.context > 0 && m.tokens > 0)?;
    let read = chat.messages[first].context.saturating_sub(chat.messages[first].tokens);
    Some(read.saturating_sub(chat.messages[..first].iter().map(Message::estimate).sum()))
}

/// About how many tokens the model has to read before it can go on: what came after its last message,
/// or everything after a summary. `system` is the length of the instructions, for the first question.
pub fn unread(chat: &Chat, system: Option<u64>) -> Option<u64> {
    let seen = chat.compact.as_ref().map_or(0, |c| c.seen).min(chat.messages.len());
    let new = &chat.messages[seen..];
    let sum = |all: &[Message]| all.iter().map(Message::estimate).sum::<u64>();
    Some(match (new.iter().rposition(|m| m.context > 0), &chat.compact) {
        (Some(i), _) => new[i].tools.iter().map(|t| tokens(&t.output) as u64 + 15).sum::<u64>() + sum(&new[i + 1..]),
        (None, Some(c)) => c.context + sum(new),
        (None, None) => system? + sum(new),
    })
}

/// The tokens of each part, in the order of [`Part::ALL`]. `system` is the length of the instructions
/// in tokens, for a chat whose first reply says nothing.
pub fn parts(chat: &Chat, system: u64) -> [u64; 7] {
    let used = chat.context().0;
    let mut all = [0.0; 7];
    let mut add = |part: Part, tokens: f64| all[part as usize] += tokens;
    if let Some(c) = &chat.compact {
        add(Part::Summary, tokens(&c.summary));
    }
    for m in chat.sent() {
        add(Part::Results, m.tools.iter().map(|t| tokens(&t.output) + 15.0).sum());
        add(Part::Files, m.files.iter().map(|f| if f.tokens > 0 { f.tokens as f64 } else { 1000.0 }).sum());
        if m.role == Role::User {
            add(Part::Questions, tokens(if m.prompt.is_empty() { &m.text } else { &m.prompt }));
            continue;
        }
        let thinking = tokens(&m.thinking);
        let said = tokens(&m.text) + m.tools.iter().map(|t| tokens(&t.args.to_string())).sum::<f64>();
        // The server has counted both together.
        let scale = if m.tokens > 0 && thinking + said > 0.0 { m.tokens as f64 / (thinking + said) } else { 1.0 };
        add(Part::Thinking, thinking * scale);
        add(Part::Replies, said * scale);
    }
    let sum: f64 = all.iter().sum();
    let fixed = if sum > 0.0 { instructions(chat).unwrap_or(system).min(used) } else { used };
    let scale = if sum > 0.0 { (used - fixed) as f64 / sum } else { 0.0 };
    let mut out = all.map(|n| (n * scale).round() as u64);
    out[Part::Instructions as usize] = fixed;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Compact, Tool};

    #[test]
    fn the_parts_add_up_to_what_the_server_counts() {
        let mut chat = Chat::new("x");
        assert_eq!(parts(&chat, 50), [0; 7]);
        chat.messages.push(Message::new(Role::User, "a".repeat(400)));
        let mut reply = Message::new(Role::Assistant, "b".repeat(100));
        reply.thinking = "c".repeat(300);
        (reply.tokens, reply.context) = (200, 2300);
        reply.tools = vec![Tool { output: "d".repeat(1000), ..Default::default() }];
        chat.messages.push(reply);
        let n = parts(&chat, 50);
        assert_eq!(n[Part::Instructions as usize], 2000);
        // The result of the tool is not counted by the server yet, so all shrink a little.
        assert!(n[Part::Thinking as usize] > 2 * n[Part::Replies as usize]);
        assert!(n.iter().sum::<u64>().abs_diff(2300) < 4, "{n:?}");

        // A summary takes the place of what came before it.
        chat.compact = Some(Compact { summary: "e".repeat(400), from: 2, seen: 2, context: 2100 });
        assert_eq!(parts(&chat, 50), [2000, 100, 0, 0, 0, 0, 0]);
        // The server has to read all of it again, and then only what is new.
        chat.messages.push(Message::new(Role::User, "f".repeat(80)));
        assert_eq!(unread(&chat, None), Some(2120));
        chat.messages.push(Message { context: 2200, tools: vec![Tool { output: "g".repeat(400), ..Default::default() }], ..Message::new(Role::Assistant, "h".repeat(40)) });
        assert_eq!(unread(&chat, None), Some(115));
        let first = Chat { messages: vec![Message::new(Role::User, "a".repeat(40))], ..Chat::new("x") };
        assert_eq!((unread(&first, None), unread(&first, Some(500))), (None, Some(510)));
        chat.messages.clear();
        chat.compact = None;
        chat.messages.push(Message::new(Role::User, "hello".into()));
        assert_eq!(parts(&chat, 50), [0; 7]);
    }
}
