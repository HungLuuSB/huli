//! Tables that are added to a chat: Excel, OpenDocument and CSV. The model gets an overview with what Huli has counted,
//! and every row lies in the sandbox of its commands. So it does not have to add up hundreds of numbers in its head.

use calamine::{Data, DataRef, Dimensions, Reader, SheetVisible, Sheets};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use std::collections::HashMap;
use std::io::Cursor;

/// The endings of files with tables.
pub const TABLES: [&str; 8] = ["xlsx", "xlsm", "xlsb", "xls", "ods", "csv", "tsv", "tab"];
/// Where the commands of the model find the rows.
pub const PLACE: &str = "/data/";
/// More than this is no table that somebody wants to talk about. A few stray cells at the far end would fill the memory.
const MOST_ROWS: usize = 500_000;
const MOST_COLUMNS: usize = 1000;
const MOST_CELLS: usize = 5_000_000;
/// A table up to this many bytes is shown with all of its rows, and a larger one with the first few.
const SHORT: usize = 8 * 1024;
const FIRST: usize = 8;
/// All tables of a file together take about this much room.
const ROOM: usize = 28 * 1024;
/// So many columns are described.
const DESCRIBED: usize = 60;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Kind {
    #[default]
    Empty,
    Number(f64),
    /// A number that Excel shows in percent. 32.1 is 32.1%.
    Percent(f64),
    Date(NaiveDateTime),
    Text,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Cell {
    text: String,
    kind: Kind,
}

impl Cell {
    fn text(text: impl Into<String>) -> Self {
        let text = text.into();
        let kind = if text.trim().is_empty() { Kind::Empty } else { Kind::Text };
        Self { text: if kind == Kind::Empty { String::new() } else { text }, kind }
    }

    fn number(n: f64, percent: bool) -> Self {
        let n = if percent { exact(n * 100.0) } else { exact(n) };
        Self { text: n.to_string(), kind: if percent { Kind::Percent(n) } else { Kind::Number(n) } }
    }

    fn date(d: NaiveDateTime) -> Self {
        let text = if d.time() == NaiveTime::MIN { d.format("%Y-%m-%d") } else { d.format("%Y-%m-%d %H:%M:%S") };
        Self { text: text.to_string(), kind: Kind::Date(d) }
    }

    /// Something of a CSV file, which does not say what it is.
    fn guess(text: &str) -> Self {
        let t = text.trim();
        let digits = t.strip_prefix('-').unwrap_or(t);
        // A number with a zero in front is a name, such as a phone number.
        let plain = digits.starts_with(|c: char| c.is_ascii_digit()) && !(digits.len() > 1 && digits.starts_with('0') && !digits.starts_with("0."));
        let kind = match t.parse::<f64>() {
            _ if t.is_empty() => Kind::Empty,
            Ok(n) if plain && n.is_finite() => Kind::Number(n),
            _ => day(t).map_or(Kind::Text, Kind::Date),
        };
        Self { text: t.to_owned(), kind }
    }

    fn is_empty(&self) -> bool {
        self.kind == Kind::Empty
    }

    /// A share that was typed as text, such as 12,5%. With three digits behind the comma nobody knows what it means.
    fn share(&self) -> Option<Self> {
        let digits = self.text.trim().strip_suffix('%').filter(|_| self.kind == Kind::Text)?.trim_end();
        let (whole, part) = digits.split_once([',', '.']).unwrap_or((digits, "0"));
        let number = |t: &str| !t.is_empty() && t.chars().all(|c| c.is_ascii_digit());
        let n: f64 = format!("{whole}.{part}").parse().ok()?;
        (number(whole.strip_prefix('-').unwrap_or(whole)) && number(part) && part.len() != 3).then(|| Self { text: n.to_string(), kind: Kind::Percent(n) })
    }

    /// The number, if the dot stands for thousands. Excel keeps a 41.250 of another language as 41.25.
    fn thousands(&self) -> Option<f64> {
        match self.kind {
            Kind::Number(n) if n.abs() < 1000.0 && n.fract() == 0.0 => Some(n),
            Kind::Number(n) if n.abs() < 1000.0 => Some((n * 1000.0).round()).filter(|t| (t - n * 1000.0).abs() < 1e-6),
            Kind::Text => {
                let t = self.text.trim();
                let mut parts = t.split('.');
                let first = parts.next().is_some_and(|p| (1..=3).contains(&p.len()));
                let rest: Vec<&str> = parts.collect();
                let all = first && rest.len() > 1 && rest.iter().all(|p| p.len() == 3) && t.chars().all(|c| c.is_ascii_digit() || c == '.');
                all.then(|| t.replace('.', "").parse().ok()).flatten()
            }
            _ => None,
        }
    }

    fn value(&self) -> Option<f64> {
        if let Kind::Number(n) = self.kind { Some(n) } else { None }
    }
}

/// Without the noise of a calculation, such as 0.30000000000000004. Excel shows no more digits either.
fn exact(n: f64) -> f64 {
    format!("{n:.14e}").parse().unwrap_or(n)
}

fn day(t: &str) -> Option<NaiveDateTime> {
    let date = |t| NaiveDate::parse_from_str(t, "%Y-%m-%d").ok().map(|d| d.and_time(NaiveTime::MIN));
    let time = |form| NaiveDateTime::parse_from_str(t, form).ok();
    date(t).or_else(|| time("%Y-%m-%d %H:%M:%S")).or_else(|| time("%Y-%m-%d %H:%M")).or_else(|| time("%Y-%m-%dT%H:%M:%S"))
}

struct Sheet {
    name: String,
    hidden: bool,
    rows: Vec<Vec<Cell>>,
    /// Cells that were made one: the first and last row, and the first and last column.
    merged: Vec<[usize; 4]>,
    /// Whether the rest was left out.
    cut: bool,
}

/// A file with tables, ready for the model.
#[derive(Debug, PartialEq)]
pub struct Tables {
    /// What the model reads.
    pub text: String,
    /// The name and the content of a CSV file for each table.
    pub files: Vec<(String, String)>,
}

/// Reads the tables. `mark` makes the names of the files different from those of every other file.
pub fn read(name: &str, extension: &str, bytes: Vec<u8>, mark: &str) -> Result<Tables, String> {
    let sheets = match extension {
        "csv" | "tsv" | "tab" => vec![separated(name, &bytes)],
        _ => workbook(bytes)?,
    };
    let stem = name.rsplit_once('.').map_or(name, |n| n.0);
    describe(name, stem, sheets, mark)
}

/// Puts cells at their places, without the empty rows and columns around them and between them.
fn arrange(cells: Vec<(u32, u32, Cell)>, merged: &[Dimensions]) -> (Vec<Vec<Cell>>, Vec<[usize; 4]>) {
    let mut columns: Vec<u32> = cells.iter().map(|c| c.1).collect();
    columns.sort_unstable();
    columns.dedup();
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    let mut numbers: Vec<u32> = Vec::new();
    for (r, c, cell) in cells {
        if numbers.last() != Some(&r) {
            rows.push(vec![Cell::default(); columns.len()]);
            numbers.push(r);
        }
        if let (Some(row), Ok(at)) = (rows.last_mut(), columns.binary_search(&c)) {
            row[at] = cell;
        }
    }
    // Only what has its text in a row that is still there.
    let places = merged.iter().filter_map(|m| {
        let (top, side) = (numbers.binary_search(&m.start.0).ok()?, columns.binary_search(&m.start.1).ok()?);
        Some([top, numbers.partition_point(|r| *r <= m.end.0) - 1, side, columns.partition_point(|c| *c <= m.end.1) - 1])
    });
    let places = places.collect();
    (rows, places)
}

fn workbook(bytes: Vec<u8>) -> Result<Vec<Sheet>, String> {
    let bad = |e: &dyn std::fmt::Display| match e.to_string() {
        e if e.to_lowercase().contains("password") => "it has a password. Save it without one first".to_owned(),
        e => format!("its tables can't be read: {e}"),
    };
    let mut book = calamine::open_workbook_auto_from_rs(Cursor::new(bytes)).map_err(|e| bad(&e))?;
    let all: Vec<(String, bool)> = book.sheets_metadata().iter().map(|s| (s.name.clone(), s.visible != SheetVisible::Visible)).collect();
    let (mut sheets, mut left) = (Vec::new(), MOST_CELLS);
    for (name, hidden) in all {
        let mut cells = Vec::new();
        let mut cut = false;
        let mut take = |r: u32, c: u32, cell: Cell| {
            if cell.is_empty() {
                return true;
            }
            if c as usize >= MOST_COLUMNS || left == 0 {
                cut = true;
                return left > 0;
            }
            left -= 1;
            cells.push((r, c, cell));
            true
        };
        if let Sheets::Xlsx(x) = &mut book {
            // One by one: a single cell in the last row would otherwise need room for a million rows.
            let Ok(mut reader) = x.worksheet_cells_reader(&name) else { continue }; // a page with only a chart
            let percent: Vec<bool> = reader.styles().iter().map(|s| s.number_format.as_ref().is_some_and(|f| f.format_code.contains('%'))).collect();
            while let Some((cell, style)) = reader.next_cell_with_style_id().map_err(|e| bad(&e))? {
                let (r, c) = cell.get_position();
                let share = percent.get(style).copied().unwrap_or(false);
                if !take(r, c, from_ref(cell.get_value(), share)) {
                    break;
                }
            }
        } else {
            let Ok(range) = book.worksheet_range(&name) else { continue };
            let (top, side) = range.start().unwrap_or_default();
            for (r, c, d) in range.used_cells() {
                if !take(top + r as u32, side + c as u32, from_data(d)) {
                    break;
                }
            }
        }
        let merged = match &mut book {
            Sheets::Xlsx(x) => x.merge_cells_by_sheet_name(&name).unwrap_or_default(),
            Sheets::Xlsb(x) => x.merge_cells_by_sheet_name(&name).unwrap_or_default(),
            Sheets::Xls(x) => x.merge_cells_by_sheet_name(&name).unwrap_or_default(),
            _ => Vec::new(),
        };
        let (mut rows, merged) = arrange(cells, &merged);
        cut |= rows.len() > MOST_ROWS;
        rows.truncate(MOST_ROWS);
        sheets.push(Sheet { name, hidden, rows, merged, cut });
    }
    Ok(sheets)
}

fn from_ref(d: &DataRef, percent: bool) -> Cell {
    match d {
        DataRef::Int(n) => Cell::number(*n as f64, percent),
        DataRef::Float(n) => Cell::number(*n, percent),
        DataRef::SharedString(s) => Cell::text(*s),
        d => from_data(&Data::from(d.clone())),
    }
}

fn from_data(d: &Data) -> Cell {
    match d {
        Data::Int(n) => Cell::number(*n as f64, false),
        Data::Float(n) => Cell::number(*n, false),
        Data::String(s) => Cell::text(s.as_str()),
        Data::Bool(b) => Cell::text(if *b { "true" } else { "false" }),
        // A time without a day is a part of a day.
        Data::DateTime(t) if t.is_duration() || t.as_f64() < 1.0 => {
            let s = (t.as_f64() * 86_400.0).round() as i64;
            Cell::text(format!("{}:{:02}:{:02}", s / 3600, s.abs() / 60 % 60, s.abs() % 60))
        }
        Data::DateTime(t) => t.as_datetime().map_or_else(|| Cell::number(t.as_f64(), false), Cell::date),
        Data::DateTimeIso(s) => Cell::guess(s),
        Data::DurationIso(s) => Cell::text(s.as_str()),
        Data::Error(e) => Cell::text(e.to_string()),
        _ => Cell::default(),
    }
}

/// A CSV file, whatever divides its cells.
fn separated(name: &str, bytes: &[u8]) -> Sheet {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_start_matches('\u{feff}');
    let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or_default();
    let between = ['\t', ';', ',', '|'].into_iter().max_by_key(|s| first.matches(*s).count()).filter(|s| first.contains(*s)).unwrap_or(',');
    let (mut cells, mut cell, mut quoted, mut cut) = (Vec::new(), String::new(), false, false);
    let (mut r, mut c) = (0, 0);
    let mut letters = text.chars().chain(if text.ends_with('\n') { None } else { Some('\n') }).peekable();
    while let Some(l) = letters.next() {
        match l {
            '"' if quoted && letters.peek() == Some(&'"') => {
                cell.push('"');
                letters.next();
            }
            '"' if quoted => quoted = false,
            '"' if cell.trim().is_empty() => {
                cell.clear();
                quoted = true;
            }
            l if !quoted && (l == between || l == '\n') => {
                let value = Cell::guess(&std::mem::take(&mut cell));
                if !value.is_empty() && (c as usize) < MOST_COLUMNS {
                    cells.push((r, c, value));
                }
                c += 1;
                if l == '\n' {
                    (r, c) = (r + 1, 0);
                }
                if r as usize > MOST_ROWS || cells.len() > MOST_CELLS {
                    cut = true;
                    break;
                }
            }
            '\r' if !quoted => {}
            l => cell.push(l),
        }
    }
    Sheet { name: name.rsplit_once('.').map_or(name, |n| n.0).to_owned(), hidden: false, rows: arrange(cells, &[]).0, merged: Vec::new(), cut }
}

/// A table with the names of its columns.
struct Table {
    names: Vec<String>,
    /// What stands above the names, such as a title.
    above: Vec<Vec<Cell>>,
    rows: Vec<Vec<Cell>>,
    /// Those that only add up the others.
    totals: Vec<Vec<Cell>>,
    /// Whether the names were found, and not made up.
    named: bool,
    /// The columns whose numbers were a thousand times too small.
    repaired: Vec<usize>,
    /// See [`Sums::parts`].
    parts: Vec<(String, usize, bool)>,
}

/// Finds the row with the names: the first one that is almost full, and has only words, dates or years.
fn table(mut rows: Vec<Vec<Cell>>, merged: &[[usize; 4]]) -> Table {
    let wide = rows.first().map_or(0, Vec::len);
    let word = |c: &Cell| match c.kind {
        Kind::Number(n) => n.fract() == 0.0 && (1900.0..=2100.0).contains(&n),
        Kind::Percent(_) => false,
        _ => true,
    };
    let is_head = |row: &Vec<Cell>| {
        let full = row.iter().filter(|c| !c.is_empty()).count();
        full * 10 >= wide * 6 && row.iter().all(word) && row.iter().any(|c| c.kind == Kind::Text)
    };
    let head = rows.iter().take(15).position(is_head).filter(|at| at + 1 < rows.len());
    let mut names: Vec<String> = Vec::new();
    let mut above = Vec::new();
    if let Some(at) = head {
        let mut rest = rows.split_off(at);
        above = std::mem::take(&mut rows);
        let first = rest.remove(0);
        let groups = groups(&mut above, &first, merged);
        for (i, c) in first.iter().enumerate() {
            let mut parts = groups[i].clone();
            parts.push(c.text.split_whitespace().collect::<Vec<_>>().join(" "));
            parts.retain(|p| !p.is_empty());
            parts.dedup();
            let name = parts.join(" / ");
            let name = if name.is_empty() { format!("column {}", i + 1) } else { name };
            let same = names.iter().filter(|n| **n == name || n.strip_prefix(&name).is_some_and(|r| r.starts_with(" ("))).count();
            names.push(if same > 0 { format!("{name} ({})", same + 1) } else { name });
        }
        rows = rest;
    } else {
        names.extend((1..=wide).map(|i| format!("column {i}")));
    }
    for cell in rows.iter_mut().flatten() {
        if let Some(share) = cell.share() {
            *cell = share;
        }
    }
    let Sums { total, repaired, parts } = add_up(&mut rows);
    let mut at = 0..;
    let (totals, rows) = rows.into_iter().partition(|r| at.next() == total || is_total(r));
    Table { names, above, rows, totals, named: head.is_some(), repaired, parts }
}

/// The names of the groups above each column, from rows such as “Online | | Store |”. Rows that are only that go out of `above`.
fn groups(above: &mut Vec<Vec<Cell>>, head: &[Cell], merged: &[[usize; 4]]) -> Vec<Vec<String>> {
    let (wide, at) = (head.len(), above.len());
    let mut merged = merged.to_vec();
    let again = (1..wide).any(|i| !head[i].is_empty() && head[..i].iter().any(|c| c.text == head[i].text));
    if merged.is_empty() && again {
        // A CSV file does not say what was one cell, so a name goes on until the next one.
        for (r, row) in above.iter().enumerate() {
            let filled: Vec<usize> = (0..wide).filter(|c| !row[*c].is_empty()).collect();
            if filled.len() > 1 {
                merged.extend(filled.iter().enumerate().map(|(i, c)| [r, r, *c, filled.get(i + 1).map_or(wide, |n| *n) - 1]));
            }
        }
    }
    let mut names = vec![Vec::new(); wide];
    let mut used = vec![0; at];
    for (r, row) in above.iter().enumerate() {
        let is_group = merged.iter().any(|m| m[0] == r && m[3] > m[2] && (m[3] - m[2] + 1) * 2 <= wide);
        for (c, cell) in row.iter().enumerate().filter(|(_, cell)| !cell.is_empty()) {
            let [_, bottom, _, end] = merged.iter().find(|m| m[0] == r && m[2] == c).copied().unwrap_or([r, r, c, c]);
            // A title over almost everything says nothing about one column.
            if (end - c + 1) * 2 > wide && end > c || !is_group && bottom < at {
                continue;
            }
            used[r] += 1;
            let name = cell.text.split_whitespace().collect::<Vec<_>>().join(" ");
            names[c..=end].iter_mut().for_each(|n: &mut Vec<String>| n.push(name.clone()));
        }
    }
    let mut used = used.into_iter();
    above.retain(|row| used.next() != Some(row.iter().filter(|c| !c.is_empty()).count()));
    names
}

/// What the numbers of a table say about each other.
#[derive(Default)]
struct Sums {
    /// The row that is the sum of the others.
    total: Option<usize>,
    /// The columns whose numbers were a thousand times too small.
    repaired: Vec<usize>,
    /// If the rows count the same things more than once: the name of each part, its rows, and whether they add up to the total.
    parts: Vec<(String, usize, bool)>,
}

/// Finds the row that is the sum of all others, or of a part of them, whatever it is called. Where the numbers only
/// add up to it when a dot stands for thousands, that is the proof, and they are corrected.
fn add_up(rows: &mut [Vec<Cell>]) -> Sums {
    let count = |r: &Vec<Cell>| r.iter().filter(|c| c.value().or(c.thousands()).is_some()).count();
    let most = rows.iter().map(count).max().unwrap_or(0);
    // A row with only a title, or also the number of a chapter, has nothing to add.
    let filled: Vec<bool> = rows.iter().map(|r| count(r) > usize::from(most > 2)).collect();
    let all: Vec<usize> = (0..rows.len()).filter(|r| filled[*r]).collect();
    let mut ends: Vec<usize> = all.iter().take(2).chain(all.iter().rev().take(3)).copied().collect();
    ends.sort_unstable();
    ends.dedup();
    for t in ends {
        let others: Vec<usize> = all.iter().copied().filter(|r| *r != t && !is_total(&rows[*r])).collect();
        let whole = fits(rows, t, &others);
        let parts: Vec<&[usize]> = others.chunk_by(|a, b| filled[*a..*b].iter().all(|f| *f)).collect();
        let each: Vec<Option<Vec<usize>>> = parts.iter().map(|p| fits(rows, t, p)).collect();
        let mut found = Sums { total: Some(t), ..Default::default() };
        if let Some(dotted) = whole {
            found.repaired = dotted;
        } else if each.iter().any(Option::is_some) {
            found.repaired = each.iter().flatten().flatten().copied().collect();
            found.repaired.sort_unstable();
            found.repaired.dedup();
            let title = |p: &[usize]| {
                let above = &rows[p[0].saturating_sub(1)];
                above.iter().find(|c| c.kind == Kind::Text).map_or("without a name", |c| c.text.trim()).to_owned()
            };
            found.parts = parts.iter().zip(&each).map(|(p, fit)| (title(p), p.len(), fit.is_some())).collect();
        } else {
            continue;
        }
        found.repaired.retain(|c| rows.iter().all(|r| r[*c].is_empty() || r[*c].thousands().is_some()));
        for row in rows.iter_mut() {
            for c in &found.repaired {
                if let Some(n) = row[*c].thousands() {
                    row[*c] = Cell::number(n, false);
                }
            }
        }
        return found;
    }
    Sums::default()
}

/// Whether these rows add up to that one, and the columns in which they only do when a dot stands for thousands.
fn fits(rows: &[Vec<Cell>], t: usize, part: &[usize]) -> Option<Vec<usize>> {
    let close = |a: f64, b: f64| (a - b).abs() <= b.abs() * 1e-9 + 1e-6;
    let (mut tested, mut plain, mut dotted, mut either) = (0, 0, Vec::new(), Vec::new());
    for (c, total) in rows[t].iter().enumerate() {
        let sum = |of: fn(&Cell) -> Option<f64>| -> Option<bool> {
            let total = of(total).filter(|n| *n != 0.0)?;
            let all: Vec<f64> = part.iter().map(|r| &rows[*r][c]).filter(|c| !c.is_empty()).map(of).collect::<Option<_>>()?;
            (all.iter().filter(|n| **n != 0.0).count() > 1).then(|| close(all.iter().sum(), total))
        };
        let (as_is, thousands) = (sum(Cell::value), sum(Cell::thousands));
        tested += usize::from(as_is.or(thousands).is_some());
        match (as_is, thousands) {
            (Some(true), thousands) => {
                plain += 1;
                // If all of its numbers are too small, they add up as well. Then the other columns decide.
                if thousands == Some(true) && part.iter().any(|r| rows[*r][c].value().is_some_and(|n| n.fract() != 0.0)) {
                    either.push(c);
                }
            }
            (_, Some(true)) => dotted.push(c),
            _ => {}
        }
    }
    let first = rows[t].iter().find(|c| c.kind == Kind::Text).map(|c| c.text.trim().to_lowercase()).unwrap_or_default();
    let named = TOTALS.iter().any(|w| first.strip_prefix(w).is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', ':'])));
    let fits = plain + dotted.len();
    if !dotted.is_empty() {
        dotted.append(&mut either);
        dotted.sort_unstable();
    }
    // Without such a name it takes more than one column and a few rows, as 1, 2, 3 is no total.
    (fits * 2 > tested && (named || fits > 1 && part.len() > 3)).then_some(dotted)
}

const TOTALS: [&str; 12] = ["total", "totals", "grand total", "sum", "all", "subtotal", "tổng", "tổng cộng", "cộng", "tổng số", "summe", "gesamt"];

/// Whether a row only adds up the others. Counted with them, every sum would be twice as large, so it is no part of the rows.
fn is_total(row: &[Cell]) -> bool {
    let Some(first) = row.iter().find(|c| !c.is_empty()).filter(|c| c.kind == Kind::Text) else { return false };
    let first = first.text.trim().trim_end_matches(':').to_lowercase();
    TOTALS.contains(&first.as_str())
}

fn csv<'a>(out: &mut String, row: impl Iterator<Item = &'a str>, most: usize) {
    for (i, cell) in row.enumerate() {
        if i > 0 {
            out.push(',');
        }
        let short: String = cell.chars().take(most).collect();
        let cell = if short.len() < cell.len() { short + "…" } else { short };
        if cell.contains([',', '"', '\n', '\r']) {
            *out += &format!("\"{}\"", cell.replace('"', "\"\""));
        } else {
            *out += &cell;
        }
    }
    out.push('\n');
}

/// A row that is not in the file, as a line to read.
fn quote(row: &[Cell]) -> String {
    let line: Vec<&str> = row.iter().filter(|c| !c.is_empty()).map(|c| c.text.trim()).collect();
    format!("> {}\n", line.join(" | ").chars().take(300).collect::<String>())
}

/// What is known about a column, in one line.
fn column(name: &str, cells: &[&Cell], once: bool) -> String {
    let full: Vec<&Cell> = cells.iter().copied().filter(|c| !c.is_empty()).collect();
    let numbers: Vec<f64> = full.iter().filter_map(|c| if let Kind::Number(n) | Kind::Percent(n) = c.kind { Some(n) } else { None }).collect();
    let dates: Vec<NaiveDateTime> = full.iter().filter_map(|c| if let Kind::Date(d) = c.kind { Some(d) } else { None }).collect();
    let mut facts = Vec::new();
    let round = |n: f64| exact((n * 10_000.0).round() / 10_000.0);
    let most = full.len() * 9 / 10;
    if full.is_empty() {
        facts.push("empty".into());
    } else if numbers.len() > most {
        let sum: f64 = numbers.iter().sum();
        let (low, high) = numbers.iter().fold((f64::MAX, f64::MIN), |(a, b), n| (a.min(*n), b.max(*n)));
        let percent = full.iter().any(|c| matches!(c.kind, Kind::Percent(_)));
        facts.push(if percent { "numbers in %".into() } else { "numbers".to_owned() });
        // The sum of shares means nothing, and neither does one that counts things twice.
        facts.extend((!percent && once).then(|| format!("sum {}", round(sum))));
        facts.extend(once.then(|| format!("average {}", round(sum / numbers.len() as f64))));
        facts.push(format!("from {low} to {high}"));
        if maybe_thousands(&full) {
            facts.push("careful, the dot may stand for thousands here (41.25 for 41,250), so check it with a total or a share before you use it".into());
        }
    } else if dates.len() > most {
        let text = |d: Option<&NaiveDateTime>| d.map(|d| Cell::date(*d).text).unwrap_or_default();
        facts.push(format!("dates from {} to {}", text(dates.iter().min()), text(dates.iter().max())));
    } else {
        let mut times: HashMap<&str, usize> = HashMap::new();
        full.iter().for_each(|c| *times.entry(c.text.trim()).or_default() += 1);
        let mut often: Vec<(&str, usize)> = times.into_iter().collect();
        often.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        let different = often.len();
        let short = |t: &str| t.chars().take(40).collect::<String>().replace('\n', " ");
        facts.push(match different {
            1 => format!("always “{}”", short(often[0].0)),
            n if n == full.len() => "text, all different".into(),
            n => {
                let some: Vec<String> = often.iter().take(8).map(|(t, n)| format!("{} {n}×", short(t))).collect();
                format!("text, {n} different: {}{}", some.join(", "), if n > 8 { ", …" } else { "" })
            }
        });
        let looks = |c: &&Cell| c.text.contains(|l: char| l.is_ascii_digit()) && c.text.chars().all(|l| l.is_ascii_digit() || ".,%- \u{a0}".contains(l));
        if different > 1 && full.iter().filter(|c| looks(c)).count() > most {
            facts.push("these are numbers or dates that were typed as text, so convert them first".into());
        } else if !numbers.is_empty() {
            facts.push(format!("{} of them are numbers", numbers.len()));
        }
    }
    let gaps = cells.len() - full.len();
    if gaps > 0 && !full.is_empty() {
        facts.push(format!("{gaps} empty"));
    }
    let wrong = full.iter().filter(|c| c.text.starts_with('#') && (c.text.ends_with(['!', '?']) || c.text == "#N/A")).count();
    if wrong > 0 {
        facts.push(format!("{wrong} with an error of Excel"));
    }
    format!("- {name}: {}\n", facts.join(", "))
}

/// Whether the numbers look like thousands with a dot, without a total that proves it: everything from 1000 on has a dot then.
fn maybe_thousands(cells: &[&Cell]) -> bool {
    let long = |c: &&&Cell| c.text.split_once('.').is_some_and(|(_, part)| part.len() == 3);
    let large = |c: &&Cell| c.value().is_some_and(|n| n.fract() == 0.0 && n.abs() >= 100.0);
    cells.iter().all(|c| c.thousands().is_some()) && cells.iter().filter(long).count() > 1 && cells.iter().any(large)
}

/// A name that needs no quotes in a command.
fn plain(name: &str) -> String {
    let words: Vec<String> = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_owned).collect();
    words.join("-").chars().take(40).collect()
}

fn describe(name: &str, stem: &str, sheets: Vec<Sheet>, mark: &str) -> Result<Tables, String> {
    let sheets: Vec<Sheet> = sheets.into_iter().filter(|s| !s.rows.is_empty()).collect();
    if sheets.is_empty() {
        return Err("it has no table with something in it".into());
    }
    let count = sheets.len();
    let mut files: Vec<(String, String)> = Vec::new();
    let mut parts = Vec::new();
    for s in sheets {
        let t = table(s.rows, &s.merged);
        let mut all = String::new();
        csv(&mut all, t.names.iter().map(String::as_str), usize::MAX);
        for row in &t.rows {
            csv(&mut all, row.iter().map(|c| c.text.as_str()), usize::MAX);
        }
        let base = [plain(stem), if count > 1 { plain(&s.name) } else { String::new() }, mark.to_owned()];
        let base = base.iter().filter(|p| !p.is_empty()).cloned().collect::<Vec<_>>().join("-");
        let again = files.iter().filter(|(n, _)| n.starts_with(&base)).count();
        let file = if again > 0 { format!("{base}-{}.csv", again + 1) } else { format!("{base}.csv") };

        let mut text = format!("## {}{}\n{} rows and {} columns, all of them in {PLACE}{file}\n", s.name, if s.hidden { " (hidden in Excel)" } else { "" }, t.rows.len(), t.names.len());
        if s.cut {
            text += "The file has more than this. The rest was left out.\n";
        }
        if !t.named {
            text += "The columns have no names in the file.\n";
        }
        if !t.above.is_empty() {
            text += "Above the table, and not in that file:\n";
            t.above.iter().for_each(|row| text += &quote(row));
        }
        if !t.totals.is_empty() {
            text += "Totals, which are not in that file, so that nothing is counted twice:\n";
            t.totals.iter().take(5).for_each(|row| text += &quote(row));
        }
        if !t.repaired.is_empty() {
            let some: Vec<&str> = t.repaired.iter().take(6).map(|c| t.names[*c].as_str()).collect();
            let more = if t.repaired.len() > 6 { format!(" and {} more", t.repaired.len() - 6) } else { String::new() };
            text += &format!(
                "The dot stands for thousands in this file, but Excel holds it as a decimal point, such as 41.25 for 41,250. \
                 Huli has corrected that in these columns, and now they add up to their totals: {}{more}. Mention this to the user.\n",
                some.join("; ")
            );
        }
        if !t.parts.is_empty() {
            text += "The rows are several parts that count the same things in different ways. So never add up all rows, only those of one part:\n";
            for (name, rows, fit) in &t.parts {
                let what = if *fit { "add up to the total" } else { "do not add up to the total, perhaps because some of them contain others" };
                text += &format!("- below “{}”: {rows} rows, which {what}\n", name.chars().take(80).collect::<String>());
            }
        }
        text += "Columns:\n";
        for (i, name) in t.names.iter().enumerate().take(DESCRIBED) {
            let cells: Vec<&Cell> = t.rows.iter().map(|r| &r[i]).collect();
            text += &column(name, &cells, t.parts.is_empty());
        }
        if t.names.len() > DESCRIBED {
            text += &format!("- and {} more\n", t.names.len() - DESCRIBED);
        }
        let whole = all.len() <= SHORT;
        let mut shown = String::new();
        if whole {
            shown = all.clone();
        } else {
            csv(&mut shown, t.names.iter().map(String::as_str), 40);
            t.rows.iter().take(FIRST).for_each(|r| csv(&mut shown, r.iter().map(|c| c.text.as_str()), 40));
        }
        let rows = format!("{}:\n```csv\n{shown}```\n", if whole { "All rows".to_owned() } else { format!("The first {FIRST} rows") });
        parts.push((text, rows, format!("## {}\n{} rows and {} columns, in {PLACE}{file}\n", s.name, t.rows.len(), t.names.len())));
        files.push((file, all));
    }
    let mut out = format!(
        "{name} has {}. Huli has counted this from all rows. If something in it does not add up, say so, and don't invent a reason.\n\
         For everything else, calculate with all rows with the tool cmd, for example with Python's csv module, and never in your head or from the first rows. \
         If you don't have cmd, say that the button >_ at the message box turns it on.\n\n",
        if count == 1 { "one table".to_owned() } else { format!("{count} tables") }
    );
    for (text, rows, short) in parts {
        // The later ones of many get less room.
        match out.len() {
            n if n + text.len() + rows.len() <= ROOM => out += &format!("{text}{rows}\n"),
            n if n + text.len() <= ROOM => out += &format!("{text}\n"),
            _ => out += &format!("{short}\n"),
        }
    }
    Ok(Tables { text: out.trim_end().to_owned(), files })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(name: &str, text: &str) -> Tables {
        read(name, name.rsplit('.').next().unwrap(), text.as_bytes().to_vec(), "a1").unwrap()
    }

    #[test]
    fn a_table_is_counted_without_its_total() {
        let t = of("Sales Nov.csv", "\u{feff}Shop;Orders;Day;Phone\nNorth;12;2026-11-01;0901\n\"South; old\";30.5;2026-11-03;\n;;;\nTổng;42.5;;\n");
        assert_eq!(t.files, [("Sales-Nov-a1.csv".into(), "Shop,Orders,Day,Phone\nNorth,12,2026-11-01,0901\nSouth; old,30.5,2026-11-03,\n".into())]);
        for part in ["2 rows and 4 columns, all of them in /data/Sales-Nov-a1.csv", "counted twice:\n> Tổng | 42.5\n", "- Orders: numbers, sum 42.5, average 21.25, from 12 to 30.5\n",
            "- Day: dates from 2026-11-01 to 2026-11-03\n", "- Phone: always “0901”, 1 empty\n", "- Shop: text, all different\n", "All rows:\n```csv\nShop,Orders"] {
            assert!(t.text.contains(part), "{part}\n{}", t.text);
        }
    }

    #[test]
    fn an_excel_file_is_read_with_all_its_traps() {
        let bytes = include_bytes!("../tests/files/orders.xlsx").to_vec();
        let t = read("orders.xlsx", "xlsx", bytes, "a1").unwrap();
        let [(one, orders), (two, notes)] = &t.files[..] else { panic!("the empty one is left out") };
        assert_eq!((one.as_str(), two.as_str()), ("orders-Đơn-hàng-a1.csv", "orders-Ghi-chú-a1.csv"));
        // A cell in the last possible row costs nothing, and percent looks as it does in Excel.
        assert_eq!(orders, "Ngày,Kênh,Đơn,Tỷ lệ trễ,Trễ lại\n2026-11-01,Online,120,32.1,5\n2026-11-02,Cửa hàng,80.5,10,\n2026-11-03,Online,40,7,#DIV/0!\n");
        assert_eq!(notes, "Mã,Tên\n007,Hà Nội\n008,Đà Nẵng\n");
        for part in ["orders.xlsx has 2 tables", "> Báo cáo tháng 11\n", "> Tổng cộng | 240.5\n", "- Đơn: numbers, sum 240.5, average 80.1667, from 40 to 120\n", "- Tỷ lệ trễ: numbers in %, average 16.3667, from 7 to 32.1\n",
            "- Kênh: text, 2 different: Online 2×, Cửa hàng 1×\n", "1 with an error of Excel", "## Ghi chú (hidden in Excel)"] {
            assert!(t.text.contains(part), "{part}\n{}", t.text);
        }
        assert!(read("x.xlsx", "xlsx", b"no zip".to_vec(), "").unwrap_err().contains("can't be read"));
    }

    #[test]
    #[ignore = "reads the file of HULI_TABLE, and shows what the model gets"]
    fn show_a_table() {
        let path = std::path::PathBuf::from(std::env::var("HULI_TABLE").unwrap());
        let name = path.file_name().unwrap().to_str().unwrap();
        let began = std::time::Instant::now();
        let t = read(name, name.rsplit('.').next().unwrap(), std::fs::read(&path).unwrap(), "a1").unwrap();
        println!("{}\n\n{:?}, {} bytes for the model, {} bytes of rows", t.text, began.elapsed(), t.text.len(), t.files.iter().map(|f| f.1.len()).sum::<usize>());
    }

    #[test]
    fn titles_and_missing_names_are_understood() {
        let t = of("a.csv", "Report of November,,\n,,\nShop,,Shop\nNorth,1,2\nSouth,3,x\n");
        assert!(t.text.contains("Above the table, and not in that file:\n> Report of November\n"), "{}", t.text);
        assert!(t.files[0].1.starts_with("Shop,column 2,Shop (2)\nNorth,1,2\n"), "{}", t.files[0].1);
        let t = of("b.csv", "North,1,2\nSouth,3,4\n");
        assert!(t.text.contains("have no names") && t.files[0].1.starts_with("column 1,column 2,column 3\nNorth,1,2\n"));
        // Years are names too.
        assert!(of("c.csv", "Shop,2025,2026\nNorth,1,2\n").files[0].1.starts_with("Shop,2025,2026\n"));
        let t = of("d.csv", "Shop,Money\nNorth,\"1.200,5\"\nSouth,\"2.300,0\"\n");
        assert!(t.text.contains("typed as text"), "{}", t.text);
        assert!(read("e.csv", "csv", b",,\n\n".to_vec(), "").is_err());
    }

    #[test]
    fn dots_for_thousands_are_corrected_when_the_total_proves_it() {
        // 41.250 and 2.500 have lost their zeros, and 640 is less than a thousand.
        let rows = "Total answers,44.4,,200\nBy time,,,\n0-15 min,41.25,\"92,9%\",120\n15-30 min,2.5,\"5,6%\",50\nlater,640,\"1,4%\",20\nnever,10,\"0,0%\",10\n";
        let t = of("a.csv", &format!(",Store,,Online\nTime,SL,TL,SL\n{rows}"));
        assert_eq!(t.files[0].1, "Time,Store / SL,Store / TL,Online / SL\nBy time,,,\n0-15 min,41250,92.9,120\n15-30 min,2500,5.6,50\nlater,640,1.4,20\nnever,10,0,10\n");
        for part in ["> Total answers | 44400 | 200\n", "add up to their totals: Store / SL. Mention", "- Store / SL: numbers, sum 44400,", "- Store / TL: numbers in %, average", "- Online / SL: numbers, sum 200,"] {
            assert!(t.text.contains(part), "{part}\n{}", t.text);
        }
        assert!(!t.text.contains("Above the table") && !t.text.contains("careful"), "{}", t.text);
        // The same answers a second time, where 8-10 h contains 8-9 h: one part is proof enough.
        let t = of("e.csv", "No,Time,A,B\n1,Total answers,41.25,200\n2,By wait,,\n,0-1 h,40.61,120\n,later,640,80\n3,By hour,,\n,8-10 h,31.25,150\n,8-9 h,10.5,70\n,10-12 h,10,50\n");
        assert!(t.files[0].1.contains("8-10 h,31250,150\n") && t.files[0].1.contains("later,640,80"), "{}", t.files[0].1);
        for part in ["- below “By wait”: 2 rows, which add up to the total\n", "- below “By hour”: 3 rows, which do not add up", "- A: numbers, from 10 to 40610"] {
            assert!(t.text.contains(part), "{part}\n{}", t.text);
        }
        // Shop A has nothing below a thousand, so only B can prove it.
        let t = of("f.csv", "Time,A,B\n0-1 h,30.1,20.5\n1-2 h,2.75,640\nTotal,32.85,21.14\n");
        assert!(t.files[0].1.contains("0-1 h,30100,20500\n1-2 h,2750,640\n") && t.text.contains("> Total | 32850 | 21140\n"), "{}", t.text);
        // Without a proof it stays as it is, with a warning.
        let t = of("b.csv", "Time,Number\na,41.251\nb,1.255\nc,640\n");
        assert!(t.files[0].1.contains("a,41.251\n") && t.text.contains("careful, the dot may"), "{}", t.text);
        // Numbers with a real point are left alone.
        let t = of("c.csv", "Shop,Hours\na,1.255\nb,2.5\nc,120.25\nTotal,124.005\n");
        assert!(t.files[0].1.contains("a,1.255\n") && !t.text.contains("careful") && !t.text.contains("thousands"), "{}", t.text);
        // The first row of a count is no total, and neither is one that only looks like it once.
        let t = of("d.csv", "Number,Shop\n6,a\n1,b\n2,c\n3,d\n");
        assert!(t.files[0].1.contains("6,a\n") && !t.text.contains("Totals"), "{}", t.text);
        let dotted = |t: &str| Cell::text(t).thousands();
        assert_eq!((dotted("1.234.567"), dotted("1.234.56"), dotted("12.5.2026"), dotted("v1.234.567")), (Some(1_234_567.0), None, None, None));
        let share = |t: &str| Cell::text(t).share().map(|c| c.text);
        assert_eq!((share("12,5%"), share("100 %"), share("-0.5%"), share("1,234%"), share("a%"), share("5")), (Some("12.5".into()), Some("100".into()), Some("-0.5".into()), None, None, None));
    }

    #[test]
    fn names_over_several_columns_are_part_of_the_names() {
        let bytes = include_bytes!("../tests/files/channels.xlsx").to_vec();
        let t = read("channels.xlsx", "xlsx", bytes, "a1").unwrap();
        let first = t.files[0].1.lines().next().unwrap();
        assert_eq!(first, "No,Time until the answer,Store / North / Count,Store / North / Share,Store / South / Count,Store / South / Share,Online / Shop / Count,Online / Shop / Share", "{}", t.text);
        assert!(t.text.contains("> No | Time until the answer | November 2026\n") && !t.text.contains("> Store"), "{}", t.text);
        assert!(t.text.contains("- Store / North / Count: numbers, sum 52900,") && t.text.contains("add up to their totals: Store / North / Count; Store / South / Count."), "{}", t.text);
    }

    #[test]
    fn a_long_table_only_shows_its_first_rows() {
        let rows: String = (0..3000).map(|i| format!("row {i},{i},{}\n", if i % 3 == 0 { "red" } else { "grey" })).collect();
        let t = of("long.csv", &format!("name,n,color\n{rows}"));
        assert!(t.text.len() < 2500, "{}", t.text.len());
        for part in ["3000 rows", "sum 4498500, average 1499.5, from 0 to 2999", "2 different: grey 2000×, red 1000×", "The first 8 rows", "row 7,7"] {
            assert!(t.text.contains(part), "{part}\n{}", t.text);
        }
        assert!(!t.text.contains("row 8,") && t.files[0].1.contains("row 2999,2999,grey"));
    }

    #[test]
    fn cells_keep_what_they_mean() {
        assert_eq!(Cell::number(0.1 + 0.2, false).text, "0.3");
        assert_eq!(Cell::number(0.321, true), Cell { text: "32.1".into(), kind: Kind::Percent(32.1) });
        assert_eq!(Cell::number(1e15, false).text, "1000000000000000");
        for (text, number) in [("12", true), ("-1.5", true), ("0.5", true), ("007", false), ("1e5x", false), ("inf", false), ("1,5", false)] {
            assert_eq!(matches!(Cell::guess(text).kind, Kind::Number(_)), number, "{text}");
        }
        let mut out = String::new();
        csv(&mut out, ["a,b", "say \"hi\"", "two\nlines", "long text"].into_iter(), 9);
        assert_eq!(out, "\"a,b\",\"say \"\"hi\"\"\",\"two\nlines\",long text\n");
    }

    #[test]
    fn many_tables_stay_small() {
        let sheets = (0..30).map(|i| Sheet { name: format!("S {i}"), hidden: i == 1, cut: false, merged: Vec::new(), rows: separated("x", "a,b\n".repeat(900).replacen("a,b", "one,two", 1).as_bytes()).rows });
        let t = describe("x.xlsx", "x", sheets.collect(), "m").unwrap();
        assert!(t.text.len() < ROOM + 30 * 120 && t.files.len() == 30 && t.text.contains("## S 29") && t.text.contains("S 1 (hidden in Excel)"), "{}", t.text.len());
    }
}
