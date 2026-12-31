//! Compares two texts line by line.

/// Lines around a change that are shown with it.
const AROUND: usize = 3;
/// Larger comparisons only find what is the same at both ends.
const LARGEST: usize = 4_000_000;

/// A line, with '-' when it goes, '+' when it comes, ' ' when it stays. '…' is a gap, and its text
/// is the number of the next line in the new text, if that is known.
pub type Line = (char, String);

pub fn lines(before: &str, after: &str) -> Vec<Line> {
    let (a, b): (Vec<&str>, Vec<&str>) = (before.lines().collect(), after.lines().collect());
    let start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let end = a[start..].iter().rev().zip(b[start..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (old, new) = (&a[start..a.len() - end], &b[start..b.len() - end]);
    let mut all: Vec<(char, &str)> = a[..start].iter().map(|l| (' ', *l)).collect();
    if old.len() * new.len() > LARGEST {
        all.extend(old.iter().map(|l| ('-', *l)));
        all.extend(new.iter().map(|l| ('+', *l)));
    } else {
        // The longest common part of the rest from every pair of positions.
        let width = new.len() + 1;
        let mut same = vec![0u32; (old.len() + 1) * width];
        for i in (0..old.len()).rev() {
            for j in (0..new.len()).rev() {
                same[i * width + j] = match old[i] == new[j] {
                    true => same[(i + 1) * width + j + 1] + 1,
                    false => same[(i + 1) * width + j].max(same[i * width + j + 1]),
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < old.len() || j < new.len() {
            if i < old.len() && j < new.len() && old[i] == new[j] {
                all.push((' ', old[i]));
                (i, j) = (i + 1, j + 1);
            } else if j == new.len() || i < old.len() && same[(i + 1) * width + j] >= same[i * width + j + 1] {
                all.push(('-', old[i]));
                i += 1;
            } else {
                all.push(('+', new[j]));
                j += 1;
            }
        }
    }
    all.extend(a[a.len() - end..].iter().map(|l| (' ', *l)));
    shorten(&all)
}

/// Leaves out unchanged lines that are far from a change.
fn shorten(all: &[(char, &str)]) -> Vec<Line> {
    let changed: Vec<usize> = all.iter().enumerate().filter(|(_, l)| l.0 != ' ').map(|(i, _)| i).collect();
    let mut out: Vec<Line> = Vec::new();
    let mut next = 0;
    let mut number = 1;
    let mut gap = true;
    for (i, (kind, line)) in all.iter().enumerate() {
        while next < changed.len() && changed[next] + AROUND < i {
            next += 1;
        }
        if changed.get(next).is_some_and(|c| c.abs_diff(i) <= AROUND) {
            if std::mem::take(&mut gap) {
                out.push(('…', number.to_string()));
            }
            out.push((*kind, (*line).to_owned()));
        } else {
            gap = true;
        }
        number += usize::from(*kind != '-');
    }
    out
}

/// Moves the numbers of a part to its place in a file. Nobody knows them for line 0.
pub fn place(lines: &mut [Line], first: usize) {
    for (_, number) in lines.iter_mut().filter(|l| l.0 == '…') {
        *number = match number.parse::<usize>() {
            Ok(n) if first > 0 => (n + first - 1).to_string(),
            _ => String::new(),
        };
    }
}

/// Reads the unified format, as an edit returns it.
pub fn read(patch: &str) -> Vec<Line> {
    let mut out = Vec::new();
    for line in patch.lines() {
        if let Some(hunk) = line.strip_prefix("@@") {
            let number = hunk.split('+').nth(1).and_then(|n| n.split([',', ' ']).next()).unwrap_or_default();
            out.push(('…', number.to_owned()));
        } else if !out.is_empty() {
            // Before the first hunk are only the names of the files.
            match line.chars().next() {
                Some(kind @ ('+' | '-' | ' ')) => out.push((kind, line[1..].to_owned())),
                None => out.push((' ', String::new())),
                // "No newline at end of file"
                _ => {}
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(a: &str, b: &str) -> String {
        lines(a, b).into_iter().map(|(k, l)| format!("{k}{l}")).collect::<Vec<_>>().join("|")
    }

    #[test]
    fn finds_what_changed() {
        assert_eq!(show("a\nb\nc", "a\nx\nc"), "…1| a|-b|+x| c");
        assert_eq!(show("a\nb\nc\nd", "b\nc\ny\nd"), "…1|-a| b| c|+y| d");
        assert_eq!(show("", "a\nb"), "…1|+a|+b");
        assert_eq!(show("a", ""), "…1|-a");
        assert_eq!(show("a", "a"), "");
        let long: String = (0..20).map(|i| format!("{i}\n")).collect();
        assert_eq!(show(&long, &long.replace("10\n", "ten\n")), "…8| 7| 8| 9|-10|+ten| 11| 12| 13");
    }

    #[test]
    fn reads_what_an_edit_returns() {
        let patch = "--- a/x\n+++ b/x\n@@ -3,2 +4,3 @@ fn x\n a\n-b\n+--c\n+d\n\\ No newline at end of file\n@@ -9 +11 @@\n-e\n";
        let mut lines = read(patch);
        let show = |lines: &[Line]| lines.iter().map(|(k, l)| format!("{k}{l}")).collect::<Vec<_>>().join("|");
        assert_eq!(show(&lines), "…4| a|-b|+--c|+d|…11|-e");
        place(&mut lines, 10);
        assert_eq!(show(&lines), "…13| a|-b|+--c|+d|…20|-e");
        place(&mut lines, 0);
        assert_eq!(show(&lines), "…| a|-b|+--c|+d|…|-e");
        assert!(read("not a patch").is_empty());
    }
}
