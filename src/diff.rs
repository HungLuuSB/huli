//! Compares two texts line by line.

/// Lines around a change that are shown with it.
const AROUND: usize = 3;
/// Larger comparisons only find what is the same at both ends.
const LARGEST: usize = 4_000_000;

/// A line, with '-' when it goes, '+' when it comes, ' ' when it stays, or '…' for a gap.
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
    for (i, (kind, line)) in all.iter().enumerate() {
        while next < changed.len() && changed[next] + AROUND < i {
            next += 1;
        }
        if changed.get(next).is_some_and(|c| c.abs_diff(i) <= AROUND) {
            out.push((*kind, (*line).to_owned()));
        } else if out.last().is_none_or(|l| l.0 != '…') {
            out.push(('…', String::new()));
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
        assert_eq!(show("a\nb\nc", "a\nx\nc"), " a|-b|+x| c");
        assert_eq!(show("a\nb\nc\nd", "b\nc\ny\nd"), "-a| b| c|+y| d");
        assert_eq!(show("", "a\nb"), "+a|+b");
        assert_eq!(show("a", ""), "-a");
        assert_eq!(show("a", "a"), "…");
        let long: String = (0..20).map(|i| format!("{i}\n")).collect();
        assert_eq!(show(&long, &long.replace("10\n", "ten\n")), "…| 7| 8| 9|-10|+ten| 11| 12| 13|…");
    }
}
