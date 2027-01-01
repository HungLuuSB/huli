//! Syntax highlighting for code blocks. One small scanner covers the common
//! languages, and is fast enough to run again on every frame of a streaming reply.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Plain,
    Keyword,
    String,
    Number,
    Comment,
    Function,
    Added,
    Removed,
}

struct Lang {
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    quotes: &'static str,
    /// Quotes that may span lines.
    long_quotes: &'static str,
    triple_quotes: bool,
    any_case: bool,
    keywords: &'static str,
}

const C_LIKE: Lang = Lang {
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    quotes: "\"'",
    long_quotes: "",
    triple_quotes: false,
    any_case: false,
    keywords: "",
};

fn lang(name: &str) -> Option<Lang> {
    Some(match name.to_ascii_lowercase().as_str() {
        "rust" | "rs" => Lang {
            long_quotes: "\"",
            keywords: "as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while bool char f32 f64 i8 i16 i32 i64 i128 isize str u8 u16 u32 u64 u128 usize",
            ..C_LIKE
        },
        "python" | "py" | "python3" => Lang {
            line_comments: &["#"],
            block_comment: None,
            triple_quotes: true,
            keywords: "False None True and as assert async await break case class continue def del elif else except finally for from global if import in is lambda match nonlocal not or pass raise return try while with yield self",
            ..C_LIKE
        },
        "javascript" | "js" | "jsx" | "mjs" | "typescript" | "ts" | "tsx" => Lang {
            quotes: "\"'`",
            long_quotes: "`",
            keywords: "abstract any as async await boolean break case catch class const continue debugger declare default delete do else enum export extends false finally for from function get if implements import in instanceof interface let namespace never new null number of private protected public readonly return set static string super switch this throw true try type typeof undefined unknown var void while yield",
            ..C_LIKE
        },
        "c" | "h" | "cpp" | "c++" | "cc" | "hpp" | "cxx" => Lang {
            keywords: "alignas alignof auto bool break case catch char class concept const constexpr continue decltype default delete do double else enum explicit extern false float for friend goto if inline int long mutable namespace new noexcept nullptr operator override private protected public register requires return short signed sizeof static struct switch template this throw true try typedef typename union unsigned using virtual void volatile while NULL #include #define #if #ifdef #ifndef #else #elif #endif #pragma",
            ..C_LIKE
        },
        "java" | "kotlin" | "kt" | "csharp" | "cs" | "c#" | "swift" | "scala" | "dart" => Lang {
            triple_quotes: true,
            keywords: "abstract as async await base bool boolean break byte case catch char class companion const continue data decimal default defer do double else enum extends extension false final finally float for foreach fun func guard if implements import in init int interface internal is let long namespace new nil null object open operator out override package private protected protocol public readonly record return sealed self short static string String struct super suspend switch this throw throws trait true try typeof using val var virtual void when where while yield",
            ..C_LIKE
        },
        "go" | "golang" => Lang {
            quotes: "\"'`",
            long_quotes: "`",
            keywords: "any bool break byte case chan const continue default defer else error fallthrough false float32 float64 for func go goto if import int int8 int16 int32 int64 interface iota map nil package range return rune select string struct switch true type uint uint8 uint16 uint32 uint64 var",
            ..C_LIKE
        },
        "php" => Lang {
            line_comments: &["//", "#"],
            keywords: "abstract and array as break case catch class const continue declare default do echo else elseif extends false final finally fn for foreach function global if implements include interface match namespace new null or private protected public readonly require require_once return self static string switch this throw trait true try use var while yield",
            ..C_LIKE
        },
        "bash" | "sh" | "shell" | "zsh" | "fish" | "console" => Lang {
            line_comments: &["#"],
            block_comment: None,
            long_quotes: "\"'",
            keywords: "if then else elif fi for in do done while until case esac function return local export readonly declare set unset shift exit break continue source alias eval exec trap sudo",
            ..C_LIKE
        },
        "ruby" | "rb" | "perl" | "pl" | "r" | "elixir" | "ex" | "julia" | "jl" | "nix" => Lang {
            line_comments: &["#"],
            block_comment: None,
            long_quotes: "\"",
            keywords: "alias and begin break case class def defmodule defp do else elsif end ensure extend false fn for foreach function if in include inherit let library local module mutable my next nil not NULL or our package private rec require rescue return self struct sub super then true TRUE FALSE undef unless until use using when while with yield",
            ..C_LIKE
        },
        "lua" => Lang {
            line_comments: &["--"],
            block_comment: Some(("--[[", "]]")),
            keywords: "and break do else elseif end false for function goto if in local nil not or repeat return then true until while",
            ..C_LIKE
        },
        "sql" | "sqlite" | "postgresql" | "postgres" | "mysql" => Lang {
            line_comments: &["--"],
            any_case: true,
            keywords: "add all alter and as asc begin between by case cascade check column commit constraint create cross default delete desc distinct drop else end exists foreign from full group having if in index inner insert into is join key left like limit not null offset on or order outer primary references returning right rollback select set table then transaction union unique update using values view when where with integer text real boolean varchar timestamp",
            ..C_LIKE
        },
        "json" | "jsonc" | "json5" | "jsonl" => Lang { keywords: "true false null", ..C_LIKE },
        "toml" | "yaml" | "yml" | "ini" | "conf" | "dockerfile" | "makefile" | "make" | "cmake" => Lang {
            line_comments: &["#"],
            block_comment: None,
            triple_quotes: true,
            keywords: "true false null yes no on off FROM RUN CMD COPY ADD ENV ARG WORKDIR EXPOSE ENTRYPOINT USER VOLUME LABEL AS",
            ..C_LIKE
        },
        "css" | "scss" | "less" => Lang {
            line_comments: &[],
            keywords: "@media @import @keyframes @font-face @supports @layer !important inherit initial none auto",
            ..C_LIKE
        },
        "html" | "xml" | "svg" | "vue" | "svelte" => Lang {
            line_comments: &[],
            block_comment: Some(("<!--", "-->")),
            ..C_LIKE
        },
        _ => return None,
    })
}

/// Markdown: its headings, quotes, and code.
fn prose(text: &str) -> Vec<(Range<usize>, Token)> {
    let (mut out, mut at, mut fence) = (Out(Vec::new()), 0, "");
    for line in text.split_inclusive('\n') {
        let inside = line.trim_start();
        let mark = ["```", "~~~"].into_iter().find(|m| inside.starts_with(m));
        let hashes = inside.len() - inside.trim_start_matches('#').len();
        let whole = match (mark, fence) {
            (Some(m), "") => {
                fence = m;
                Some(Token::String)
            }
            (m, f) if !f.is_empty() => {
                if m == Some(f) {
                    fence = "";
                }
                Some(Token::String)
            }
            _ if (1..=6).contains(&hashes) && inside[hashes..].starts_with([' ', '\n']) => Some(Token::Keyword),
            _ if inside.starts_with('>') => Some(Token::Comment),
            _ => None,
        };
        let end = at + line.len();
        if let Some(token) = whole {
            out.push(at..end, token);
        } else {
            // Every second part between two of these is code, if the last one is closed.
            let parts: Vec<&str> = line.split('`').collect();
            let mut from = at;
            for (i, part) in parts.iter().enumerate() {
                let code = i % 2 == 1 && i + 1 < parts.len();
                let to = from + part.len() + usize::from(i + 1 < parts.len());
                // The first mark belongs to the code.
                let start = if code { from - 1 } else { from };
                let stop = if !code && i + 2 < parts.len() { to - 1 } else { to };
                if start < stop {
                    out.push(start..stop, if code { Token::String } else { Token::Plain });
                }
                from = to;
            }
        }
        at = end;
    }
    out.0
}

/// Splits code into tokens that cover it completely, in order.
pub fn tokens(language: &str, code: &str) -> Vec<(Range<usize>, Token)> {
    if matches!(language, "diff" | "patch") {
        return diff(code);
    }
    if matches!(language, "md" | "markdown") {
        return prose(code);
    }
    let Some(l) = lang(language) else { return vec![(0..code.len(), Token::Plain)] };
    let markup = l.block_comment.is_some_and(|(open, _)| open == "<!--");
    let mut out = Out(Vec::new());
    let mut i = 0;
    let mut before = '\n'; // the character before `i`
    while let Some(c) = code[i..].chars().next() {
        let rest = &code[i..];
        let (len, token) = if let Some(n) = comment(&l, rest, before) {
            (n, Token::Comment)
        } else if let Some(n) = string(&l, rest, before, markup, language) {
            (n, Token::String)
        } else if markup && c == '<' && !matches!(before, '<') {
            let n = rest.find(|c: char| c.is_whitespace() || c == '>').unwrap_or(rest.len());
            (n.max(1), Token::Keyword)
        } else if c.is_ascii_digit() {
            let mut n = 0;
            for c in rest.chars() {
                let point = c == '.' && rest[n + 1..].starts_with(|c: char| c.is_ascii_digit());
                if !(c.is_ascii_alphanumeric() || c == '_' || point) {
                    break;
                }
                n += c.len_utf8();
            }
            (n, Token::Number)
        } else if starts_word(c) || rest.starts_with("!important") {
            let n = c.len_utf8() + rest[c.len_utf8()..].find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len() - c.len_utf8());
            let word = &rest[..n];
            let keyword = !markup
                && l.keywords.split(' ').any(|k| k == word || l.any_case && k.eq_ignore_ascii_case(word));
            let mark = usize::from(rest[n..].starts_with("!(")); // a Rust macro
            let call = !markup && rest[n + mark..].starts_with('(');
            match (keyword, call) {
                (true, _) => (n, Token::Keyword),
                (_, true) => (n + mark, Token::Function),
                _ => (n, Token::Plain),
            }
        } else {
            (c.len_utf8(), Token::Plain)
        };
        out.push(i..i + len, token);
        before = code[i..i + len].chars().next_back().unwrap_or(before);
        i += len;
    }
    out.0
}

struct Out(Vec<(Range<usize>, Token)>);

impl Out {
    fn push(&mut self, r: Range<usize>, token: Token) {
        match self.0.last_mut() {
            Some((last, t)) if *t == token => last.end = r.end,
            _ => self.0.push((r, token)),
        }
    }
}

fn starts_word(c: char) -> bool {
    c.is_alphabetic() || matches!(c, '_' | '#' | '@')
}

fn comment(l: &Lang, rest: &str, before: char) -> Option<usize> {
    if let Some((open, close)) = l.block_comment
        && rest.starts_with(open)
    {
        return Some(rest[open.len()..].find(close).map_or(rest.len(), |n| open.len() + n + close.len()));
    }
    let open = l.line_comments.iter().find(|c| rest.starts_with(**c))?;
    // "$#" and "a#b" are not comments in a shell, and "http://" is not one anywhere.
    let starts = match *open {
        "#" => before.is_whitespace(),
        _ => before != ':',
    };
    starts.then(|| rest.find('\n').unwrap_or(rest.len()))
}

fn string(l: &Lang, rest: &str, before: char, markup: bool, language: &str) -> Option<usize> {
    let quote = rest.chars().next().filter(|c| l.quotes.contains(*c))?;
    if markup && before != '=' {
        return None;
    }
    if l.triple_quotes {
        let triple: String = [quote; 3].iter().collect();
        if rest.starts_with(&triple) {
            return Some(rest[3..].find(&triple).map_or(rest.len(), |n| n + 6));
        }
    }
    if quote == '\'' && matches!(language, "rust" | "rs") {
        // 'a' is a character, 'a alone is a lifetime.
        let mut c = rest[1..].char_indices();
        let first = c.next()?.1;
        let end = if first == '\\' { rest[2..].find('\'').map(|n| n + 2) } else { c.next().filter(|c| c.1 == '\'').map(|c| c.0 + 1) };
        return end.map(|n| n + 1);
    }
    let long = l.long_quotes.contains(quote);
    let mut escaped = false;
    for (n, c) in rest.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '\n' if !long => return Some(n),
            c if c == quote => return Some(n + 1),
            _ => {}
        }
    }
    Some(rest.len())
}

fn diff(code: &str) -> Vec<(Range<usize>, Token)> {
    let mut out = Out(Vec::new());
    let mut at = 0;
    let mut lines = code.split_inclusive('\n').peekable();
    // A removed line can start with "--" itself, so only the pair of lines is a heading.
    let mut heading = false;
    while let Some(line) = lines.next() {
        let first = !heading && line.starts_with("---") && lines.peek().is_some_and(|l| l.starts_with("+++"));
        let second = std::mem::replace(&mut heading, first);
        let token = match line.as_bytes().first() {
            _ if first || second => Token::Comment,
            Some(b'+') => Token::Added,
            Some(b'-') => Token::Removed,
            Some(b'@') => Token::Comment,
            _ => Token::Plain,
        };
        out.push(at..at + line.len(), token);
        at += line.len();
    }
    out.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found<'a>(lang: &str, code: &'a str, token: Token) -> Vec<&'a str> {
        tokens(lang, code).into_iter().filter(|(_, t)| *t == token).map(|(r, _)| &code[r]).collect()
    }

    #[test]
    fn colors_the_parts_of_common_languages() {
        let rust = "// hi\nfn go<'a>(x: &'a str) -> char { println!(\"a \\\" b\"); 'x' } // 0x1F\nlet n = 1_000.5;";
        assert_eq!(found("rust", rust, Token::Comment), ["// hi", "// 0x1F"]);
        assert_eq!(found("rust", rust, Token::String), ["\"a \\\" b\"", "'x'"]);
        assert_eq!(found("rust", rust, Token::Function), ["println!"]);
        assert!(found("js", "a = !(b)", Token::Function).is_empty());
        assert_eq!(found("rust", rust, Token::Number), ["1_000.5"]);
        assert_eq!(found("py", "def f():\n  \"\"\"a\nb\"\"\"\n  return None # x", Token::Keyword), ["def", "return", "None"]);
        assert_eq!(found("py", "\"\"\"a\nb\"\"\"", Token::String), ["\"\"\"a\nb\"\"\""]);
        assert_eq!(found("bash", "echo $# \"a\nb\" # note", Token::Comment), ["# note"]);
        assert_eq!(found("sql", "SELECT a from b", Token::Keyword), ["SELECT", "from"]);
        assert_eq!(found("html", "<a href=\"x\">it's</a>", Token::String), ["\"x\""]);
        let note = "# One\n#two `a b` and `c\n> said\n```sh\n# x\n```\n`d``e` f\n";
        assert_eq!(found("md", note, Token::Keyword), ["# One\n"]);
        assert_eq!(found("md", note, Token::String), ["`a b`", "```sh\n# x\n```\n`d``e`"]);
        assert_eq!(found("md", note, Token::Comment), ["> said\n"]);
        assert_eq!(found("diff", "+a\n-b\n c", Token::Added), ["+a\n"]);
    }

    #[test]
    fn covers_every_byte_even_when_cut_anywhere() {
        let code = "`ä` /* ü */ let s = \"日本 \\\"\"; 'é' 'a <b c='d'> <!-- x --> `t` # 1.2.x 0x \"\"\"q\"\"\" --[[ ]] $#";
        for lang in ["rust", "py", "js", "bash", "html", "lua", "css", "json", "toml", "diff", "sql", "c", "nope", "", "md"] {
            for (cut, _) in code.char_indices() {
                let mut at = 0;
                for (r, _) in tokens(lang, &code[..cut]) {
                    assert_eq!(r.start, at);
                    assert!(code.get(r.clone()).is_some());
                    at = r.end;
                }
                assert_eq!(at, cut);
            }
        }
    }
}
