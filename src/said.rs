//! The few marks that the user can write: **bold**, *italic*, `code`, and blocks of code between two lines
//! with ```. Everything else stays as it was typed, so that pasted text loses nothing.

use crate::highlight;
use crate::markdown::color;
use crate::theme::{bold, regular, t};
use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{Align, Color32};
use std::ops::Range;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Look {
    bold: bool,
    italic: bool,
    code: bool,
    /// One of the marks itself.
    mark: bool,
}

/// A part of a message that is done.
pub enum Part {
    Text(LayoutJob),
    Code { lang: String, text: String },
}

/// A part of the text: lines, or a block of code with its language and the two lines around it.
#[derive(Debug, PartialEq)]
enum Piece<'a> {
    Lines(Range<usize>),
    Code { lang: &'a str, open: Range<usize>, code: Range<usize>, close: Range<usize> },
}

fn pieces(s: &str) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    let (mut at, mut from) = (0, 0);
    let mut open: Option<(&str, Range<usize>)> = None;
    for line in s.split_inclusive('\n') {
        let (here, trimmed) = (at..at + line.len(), line.trim());
        at = here.end;
        match &open {
            None => {
                if let Some(lang) = trimmed.strip_prefix("```").filter(|l| !l.contains('`')) {
                    if from < here.start {
                        out.push(Piece::Lines(from..here.start));
                    }
                    open = Some((lang.split_whitespace().next().unwrap_or_default(), here));
                }
            }
            Some((lang, first)) if trimmed == "```" => {
                out.push(Piece::Code { lang, open: first.clone(), code: first.end..here.start, close: here.clone() });
                (open, from) = (None, here.end);
            }
            Some(_) => {}
        }
    }
    // A block that is not closed goes on to the end.
    match open {
        Some((lang, first)) => out.push(Piece::Code { lang, open: first.clone(), code: first.end..s.len(), close: s.len()..s.len() }),
        None if from < s.len() => out.push(Piece::Lines(from..s.len())),
        None => {}
    }
    out
}

/// How many times the sign at the start comes in a row.
fn run(s: &str, sign: char) -> usize {
    s.len() - s.trim_start_matches(sign).len()
}

/// A sign that belongs to the one next to it.
fn tight(c: char) -> bool {
    c.is_alphanumeric() || c == '/'
}

/// Where the marks that `n` signs begin are closed, in the text after them.
fn end(rest: &str, sign: char, n: usize) -> Option<usize> {
    let mut longer = None;
    let mut at = 0;
    while let Some(i) = rest[at..].find(sign).map(|i| at + i) {
        let many = run(&rest[i..], sign);
        at = i + many;
        let inside = rest[..i].chars().next_back();
        let fits = match sign {
            '`' => inside.is_some(),
            // Not after a space, and not inside of a word, a path, a calculation or a comment.
            _ => inside.is_some_and(|c| !c.is_whitespace() && c != '/') && !rest[at..].starts_with(tight),
        };
        if fits && many == n {
            return Some(i);
        }
        if fits && many > n && sign != '`' {
            longer = longer.or(Some(at - n));
        }
    }
    longer
}

/// The looks of one line.
fn looks(line: &str, from: usize, look: Look, out: &mut Vec<(Range<usize>, Look)>) {
    let (mut at, mut plain) = (0, 0);
    let mut before = None;
    while let Some(c) = line[at..].chars().next() {
        let n = if matches!(c, '*' | '`') { run(&line[at..], c) } else { 0 };
        let rest = &line[at + n.max(c.len_utf8())..];
        let opens = match c {
            '`' => true,
            '*' => n <= 3 && !rest.starts_with([' ', '\t', '\n', '\r', '/']) && !before.is_some_and(tight),
            _ => false,
        };
        if let Some(close) = opens.then(|| end(rest, c, n)).flatten() {
            let (start, stop) = (at + n, at + n + close);
            out.push((from + plain..from + at, look));
            out.push((from + at..from + start, Look { mark: true, ..look }));
            match c {
                '`' => out.push((from + start..from + stop, Look { code: true, ..look })),
                _ => looks(&line[start..stop], from + start, Look { bold: look.bold || n > 1, italic: look.italic || n != 2, ..look }, out),
            }
            out.push((from + stop..from + stop + n, Look { mark: true, ..look }));
            (at, plain, before) = (stop + n, stop + n, Some(c));
        } else {
            at += n.max(c.len_utf8());
            before = Some(c);
        }
    }
    out.push((from + plain..from + line.len(), look));
}

fn lines(s: &str, range: &Range<usize>) -> Vec<(Range<usize>, Look)> {
    let (mut out, mut at) = (Vec::new(), range.start);
    for line in s[range.clone()].split_inclusive('\n') {
        looks(line, at, Look::default(), &mut out);
        at += line.len();
    }
    out.retain(|(r, _)| !r.is_empty());
    out
}

fn format(look: Look, line_height: Option<f32>) -> TextFormat {
    let t = t();
    TextFormat {
        font_id: if look.bold { bold(t.text) } else { regular(t.text) },
        color: if look.mark { t.muted } else { t.ink },
        background: if look.code { t.bg } else { Color32::TRANSPARENT },
        italics: look.italic,
        line_height,
        valign: if look.code { Align::Center } else { Align::default() },
        ..Default::default()
    }
}

/// The text of the message box: all of it, with the marks dim.
pub fn draft(s: &str) -> LayoutJob {
    let mut job = LayoutJob::default();
    let dim = Look { mark: true, ..Default::default() };
    for piece in pieces(s) {
        match piece {
            Piece::Lines(range) => {
                for (r, look) in lines(s, &range) {
                    job.append(&s[r], 0.0, format(look, None));
                }
            }
            Piece::Code { lang, open, code, close } => {
                job.append(&s[open], 0.0, format(dim, None));
                for (r, token) in highlight::tokens(&lang.to_lowercase(), &s[code.clone()]) {
                    job.append(&s[code.clone()][r], 0.0, TextFormat { color: color(token), ..format(Look::default(), None) });
                }
                job.append(&s[close], 0.0, format(dim, None));
            }
        }
    }
    if job.text.is_empty() {
        job.append(s, 0.0, format(Look::default(), None));
    }
    job
}

/// A message that is sent: the marks are gone, and its blocks of code stand alone.
pub fn parts(s: &str) -> Vec<Part> {
    let t = t();
    let height = Some((t.text * t.line_height).round());
    let all = pieces(s);
    let blocks = all.len() > 1;
    let mut out = Vec::new();
    for piece in all {
        match piece {
            Piece::Lines(mut range) => {
                if blocks {
                    // The empty lines next to a block are there already.
                    let text = &s[range.clone()];
                    let first = text.len() - text.trim_start_matches('\n').len();
                    range = range.start + first..range.start + first.max(text.trim_end().len());
                }
                let mut job = LayoutJob::default();
                for (r, look) in lines(s, &range).into_iter().filter(|(_, l)| !l.mark) {
                    job.append(&s[r], 0.0, format(look, height));
                }
                if !job.text.is_empty() {
                    out.push(Part::Text(job));
                }
            }
            Piece::Code { lang, code, .. } => out.push(Part::Code { lang: lang.to_lowercase(), text: s[code].trim_end_matches('\n').to_owned() }),
        }
    }
    out
}

/// One line without its marks.
pub fn plain(s: &str) -> String {
    lines(s, &(0..s.len())).into_iter().filter(|(_, l)| !l.mark).map(|(r, _)| &s[r]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text with its looks: `b`, `i` and `c`, and without the marks.
    fn seen(s: &str) -> String {
        let all = lines(s, &(0..s.len()));
        assert_eq!(all.iter().map(|(r, _)| &s[r.clone()]).collect::<String>(), s, "nothing is lost");
        let name = |l: Look| [(l.bold, "b"), (l.italic, "i"), (l.code, "c")].into_iter().filter(|(on, _)| *on).map(|(_, n)| n).collect::<String>();
        all.iter().filter(|(_, l)| !l.mark).map(|(r, l)| if *l == Look::default() { s[r.clone()].to_owned() } else { format!("[{}:{}]", name(*l), &s[r.clone()]) }).collect()
    }

    #[test]
    fn a_few_marks_change_the_look() {
        assert_eq!(seen("a **big** and *red* `fox`!"), "a [b:big] and [i:red] [c:fox]!");
        assert_eq!(seen("***both***, (**in**), **two words**"), "[bi:both], ([b:in]), [b:two words]");
        assert_eq!(seen("**a *b* c** *d **e** f*"), "[b:a ][bi:b][b: c] [i:d ][bi:e][i: f]");
        assert_eq!(seen("**a *b***"), "[b:a ][bi:b]");
        assert_eq!(seen("`a*b*c` ``a ` b`` ```one line```"), "[c:a*b*c] [c:a ` b] [c:one line]");
        assert_eq!(seen("*cáo đỏ* **狐**"), "[i:cáo đỏ] [b:狐]");
        assert_eq!(plain("In `a.py`, add **one** of 2*3"), "In a.py, add one of 2*3");
        assert_eq!(seen("*one*\n**two**"), "[i:one]\n[b:two]");
    }

    #[test]
    fn everything_else_stays_as_it_was_typed() {
        for s in [
            "2*3*4 and 2 * 3 * 4", "ls *.rs *.toml", "def f(*args, **kwargs):", "__init__.py and snake_case_name", "* one\n* two", "**", "****", "` `` *",
            "a ** b ** c", "**open\nclosed**", "/* a */ /* b */", "src/*/den/*.rs", "char **argv, *p;", "# not a heading", "", "it costs 5*", "*", "a`b",
        ] {
            assert_eq!(seen(s), s);
        }
    }

    #[test]
    fn code_stands_in_blocks() {
        let s = "why?\n```Rust\nfn a() {}\n\n```\nand **this**";
        let all = pieces(s);
        assert!(matches!(&all[..], [Piece::Lines(_), Piece::Code { lang: "Rust", .. }, Piece::Lines(_)]), "{all:?}");
        let all = parts(s);
        assert!(matches!(&all[1], Part::Code { lang, text } if lang == "rust" && text == "fn a() {}"));
        let text = |p: &Part| match p {
            Part::Text(j) => j.text.clone(),
            Part::Code { text, .. } => text.clone(),
        };
        assert_eq!([text(&all[0]), text(&all[2])], ["why?", "and this"]);
        // Nothing is lost while it is written, in no state between.
        let more = format!("{s} ``` x\n```\n*a* ```\n  ```py x\n狐\n```");
        for (i, _) in more.char_indices().chain([(more.len(), ' ')]) {
            assert_eq!(draft(&more[..i]).text, more[..i]);
            parts(&more[..i]);
        }
        assert!(matches!(&parts("```\nnot closed")[..], [Part::Code { text, .. }] if text == "not closed"));
        assert!(parts("").is_empty());
    }
}
