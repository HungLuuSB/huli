//! The line at the start of a new chat. It fits the time of day, and sometimes the day.

use chrono::{DateTime, Datelike, TimeZone, Timelike, Weekday};

// A name always stands after a comma, so that a line also works without one.
const ALWAYS: [&str; 4] = [
    "What's on your mind{}?",
    "Ready when you are{}.",
    "What are we making today{}?",
    "Ears up{}. I'm listening.",
];
const NIGHT: [&str; 5] = [
    "Working late today, are we{}?",
    "Still up{}?",
    "Foxes are awake at this hour too{}.",
    "The quiet hours are the good ones{}.",
    "One more bug before bed{}?",
];
const MORNING: [&str; 5] = [
    "Good morning{}!",
    "Coffee first{}?",
    "A fresh day and an empty page{}.",
    "Early fox gets the bug{}.",
    "What's first today{}?",
];
const AFTERNOON: [&str; 4] = [
    "Good afternoon{}!",
    "Back at it{}?",
    "Where were we{}?",
    "How is the day going{}?",
];
const EVENING: [&str; 4] = [
    "Good evening{}!",
    "One last idea for today{}?",
    "Winding down or warming up{}?",
    "The day is done. Are we{}?",
];

/// A line for this moment. Another `turn` is another line, and the next one is never the same.
pub fn line<Z: TimeZone>(now: &DateTime<Z>, name: &str, turn: usize) -> String {
    let hour = now.hour();
    let mut all: Vec<&str> = match hour {
        5..12 => MORNING.to_vec(),
        12..18 => AFTERNOON.to_vec(),
        18..23 => EVENING.to_vec(),
        _ => NIGHT.to_vec(),
    };
    match now.weekday() {
        Weekday::Mon if (5..12).contains(&hour) => all.push("Monday again{}. We can do this."),
        Weekday::Fri if (12..23).contains(&hour) => all.push("Almost the weekend{}!"),
        Weekday::Sat | Weekday::Sun if (5..23).contains(&hour) => all.push("A weekend project{}?"),
        _ => {}
    }
    all.extend(ALWAYS);
    let special = match (now.month(), now.day()) {
        (1, 1) => Some("Happy New Year{}!"),
        (2, 29) => Some("See you again on this day in four years{}."),
        (12, 31) => Some("Last one for this year{}?"),
        _ => None,
    };
    // Every second time, so that the others still have their turn.
    let line = match special {
        Some(line) if turn.is_multiple_of(2) => line,
        _ => all[turn % all.len()],
    };
    let name: String = name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(40).collect();
    line.replace("{}", &if name.is_empty() { name } else { format!(", {name}") })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    #[test]
    fn a_greeting_fits_the_moment() {
        let all = |y, m, d, h| {
            let now = Utc.with_ymd_and_hms(y, m, d, h, 0, 0).unwrap();
            (0..40).map(|turn| line(&now, " Fox ", turn)).collect::<Vec<_>>()
        };
        let has = |all: &[String], line: &str| all.iter().any(|l| l == line);
        // A Wednesday.
        let (morning, night) = (all(2027, 1, 6, 9), all(2027, 1, 6, 2));
        assert!(has(&morning, "Good morning, Fox!") && !has(&morning, "Working late today, are we, Fox?"));
        assert!(has(&night, "Working late today, are we, Fox?") && !has(&night, "Good morning, Fox!"));
        assert!(has(&all(2027, 1, 4, 9), "Monday again, Fox. We can do this.") && !has(&morning, "Monday again, Fox. We can do this."));
        assert!(has(&all(2027, 1, 9, 15), "A weekend project, Fox?"));
        let first = all(2027, 1, 1, 9);
        assert!(first[0] == "Happy New Year, Fox!" && has(&first, "Good morning, Fox!"));
        for lines in [&morning, &night, &first] {
            assert!(lines.windows(2).all(|l| l[0] != l[1]), "never the same twice");
        }
        let now = Utc.with_ymd_and_hms(2027, 1, 6, 9, 0, 0).unwrap();
        for turn in 0..40 {
            let text = line(&now, "", turn);
            assert!(!text.contains(['{', '}']) && ![",?", ",.", ",!", " ?"].iter().any(|s| text.contains(s)), "{text}");
        }
    }
}
