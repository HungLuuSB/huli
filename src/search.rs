//! Finds words in the messages of the saved chats, a little at a time, so that typing stays quick.

use crate::store::Chat;
use std::collections::HashMap;
use std::ops::Range;
use std::time::{Duration, Instant};

/// About so many letters are shown before the words.
const BEFORE: usize = 14;
const AFTER: usize = 60;

/// The newest message of a chat that has the words.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub message: usize,
    /// How far down in it they are, from 0 to 1.
    pub down: f32,
    /// What is there: the text before them, themselves, and the text after them.
    pub text: [String; 3],
}

#[derive(Default)]
pub struct Search {
    words: Vec<char>,
    /// What was found by chat, and the state of the chat then.
    known: HashMap<String, ((i64, usize), Option<Hit>)>,
}

fn small(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Where these words are first, in small or large letters.
fn find(text: &str, words: &[char]) -> Option<Range<usize>> {
    let first = *words.first()?;
    text.char_indices().filter(|(_, c)| small(*c) == first).find_map(|(at, _)| {
        let mut rest = text[at..].char_indices();
        let same = words.iter().all(|w| rest.next().is_some_and(|(_, c)| small(c) == *w));
        same.then(|| at..rest.next().map_or(text.len(), |(n, _)| at + n))
    })
}

fn look(chat: &Chat, words: &[char]) -> Option<Hit> {
    let messages = chat.messages.iter().enumerate().rev();
    messages.filter_map(|(i, m)| Some((i, &m.text, find(&m.text, words)?))).next().map(|(message, text, at)| {
        let line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        // Without the signs of Markdown.
        let plain = |s: &str| s.replace(['`', '*'], "");
        let start = text[..at.start].char_indices().rev().nth(BEFORE - 1).map_or(0, |(i, _)| i);
        // Begins with a whole word, if there is one.
        let start = match text[start..at.start].find(char::is_whitespace) {
            Some(n) if start > 0 => start + n,
            _ => start,
        };
        let rest = &text[at.end..];
        let end = rest.char_indices().nth(AFTER).map_or(rest.len(), |(i, _)| i);
        let (before, after) = (plain(&text[start..at.start]), plain(&rest[..end]));
        let mut shown = [line(&before), line(&text[at.clone()]), line(&after)];
        if before.ends_with(char::is_whitespace) && !shown[0].is_empty() {
            shown[0].push(' ');
        }
        if after.starts_with(char::is_whitespace) {
            shown[2].insert(0, ' ');
        }
        Hit { message, down: at.start as f32 / text.len() as f32, text: shown }
    })
}

impl Search {
    /// Looks for the words in these chats, for about this long. Returns whether all are done.
    pub fn look<'a>(&mut self, words: &str, chats: impl Iterator<Item = &'a Chat>, time: Duration) -> bool {
        let words: Vec<char> = words.trim().chars().map(small).collect();
        if words != self.words {
            self.known.clear();
            self.words = words;
        }
        // One letter is everywhere.
        if self.words.len() < 2 {
            return true;
        }
        let start = Instant::now();
        for chat in chats {
            let state = (chat.updated, chat.messages.len());
            if self.known.get(&chat.id).is_some_and(|(s, _)| *s == state) {
                continue;
            }
            if start.elapsed() > time {
                return false;
            }
            self.known.insert(chat.id.clone(), (state, look(chat, &self.words)));
        }
        true
    }

    pub fn hit(&self, chat: &str) -> Option<&Hit> {
        self.known.get(chat)?.1.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Message, Role};

    #[test]
    fn words_are_found_in_the_newest_message() {
        let mut chat = Chat::new("foxes");
        for text in ["Where do foxes sleep?", "A fox sleeps in\nits **Hang ổ**, a den.", "thanks"] {
            chat.messages.push(Message::new(Role::User, text.into()));
        }
        let mut s = Search::default();
        let long = Duration::from_secs(9);
        assert!(s.look("SLEEP", [&chat].into_iter(), long));
        let hit = s.hit(&chat.id).unwrap();
        assert_eq!((hit.message, hit.text.concat()), (1, "A fox sleeps in its Hang ổ, a den.".into()));
        assert_eq!(hit.text[1], "sleep");
        s.look("hang Ổ", [&chat].into_iter(), long);
        assert_eq!(s.hit(&chat.id).unwrap().text, ["in its ", "Hang ổ", ", a den."].map(str::to_owned));
        s.look("ổ*x", [&chat].into_iter(), long);
        assert_eq!(s.hit(&chat.id), None);
        // It looks again when something was added.
        chat.messages.push(Message::new(Role::User, "ổ*x".into()));
        s.look("ổ*x", [&chat].into_iter(), long);
        assert_eq!(s.hit(&chat.id).unwrap().message, 3);
        s.look("o", [&chat].into_iter(), long);
        assert_eq!(s.hit(&chat.id), None);
        // Without time it goes on later.
        assert!(!s.look("fox", [&chat].into_iter(), Duration::ZERO));
    }

    #[test]
    #[ignore = "only measures"]
    fn many_chats_take_little_time() {
        let mut chats = Vec::new();
        for _ in 0..1000 {
            let mut chat = Chat::new("x");
            chat.messages = vec![Message::new(Role::User, "The den of a fox is a hole in the ground. ".repeat(24)); 50];
            chats.push(chat);
        }
        let start = Instant::now();
        assert!(Search::default().look("the fox sleeps", chats.iter(), Duration::from_secs(60)));
        println!("50 MB: {:?}", start.elapsed());
    }
}
