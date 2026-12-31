//! Fast line-by-line syntax coloring. It only has to look right while typing;
//! real understanding of the code comes from the language servers.

use crate::theme::Theme;
use eframe::egui::Color32;
use ropey::Rope;
use std::{ops::Range, path::Path};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Lang {
    #[default]
    Plain,
    Cpp,
    CSharp,
    Razor,
    Markup,
    Css,
    Json,
    Ini,
    Sql,
    Rust,
    Script,
    Diff,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tok {
    Text,
    Keyword,
    Type,
    /// Structs, enums and what is in enums, where they can be told apart.
    Value,
    Func,
    /// What belongs to an object, without being called.
    Field,
    Macro,
    Str,
    Num,
    Comment,
    Punct,
    /// The first character of a line in a diff. The editor tints such lines.
    Added,
    Removed,
    Hunk,
}


impl Lang {
    pub fn of(path: &Path) -> Self {
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        match name.rsplit('.').next().unwrap_or("") {
            "html" | "xml" | "props" | "targets" | "xaml" | "svg" => Self::Markup,
            "css" | "scss" => Self::Css,
            "json" | "js" | "ts" | "qml" => Self::Json,
            "ini" | "toml" | "yml" | "yaml" | "editorconfig" | "gitignore" | "dvignore" => Self::Ini,
            "sql" => Self::Sql,
            "ps1" | "sh" | "py" | "bat" => Self::Script,
            "diff" | "patch" => Self::Diff,
            // What plugins know, if any.
            e => crate::language::of(e).map_or(Self::Plain, |l| l.1.like),
        }
    }

    /// As plugins call them.
    pub fn by_name(name: &str) -> Option<Self> {
        Some(match name {
            "text" => Self::Plain,
            "cpp" => Self::Cpp,
            "csharp" => Self::CSharp,
            "razor" => Self::Razor,
            "html" => Self::Markup,
            "css" => Self::Css,
            "json" => Self::Json,
            "ini" => Self::Ini,
            "sql" => Self::Sql,
            "rust" => Self::Rust,
            "script" => Self::Script,
            _ => return None,
        })
    }

    pub fn line_comment(self) -> Option<&'static str> {
        match self {
            Self::Cpp | Self::CSharp | Self::Json | Self::Rust | Self::Razor => Some("//"),
            Self::Ini | Self::Script => Some("#"),
            Self::Sql => Some("--"),
            _ => None,
        }
    }

    /// Name used by the language server protocol. Plugins say theirs.
    pub fn lsp_id(self) -> &'static str {
        match self {
            Self::Cpp => "cpp",
            Self::CSharp => "csharp",
            Self::Razor => "aspnetcorerazor",
            _ => "plaintext",
        }
    }

    fn keywords(self) -> &'static str {
        match self {
            Self::Cpp => " alignas alignof auto bool break case catch char class const constexpr const_cast continue decltype default delete do double dynamic_cast else enum explicit extern false final float for friend goto if inline int long mutable namespace new noexcept nullptr operator override private protected public reinterpret_cast requires return short signed sizeof static static_assert static_cast struct switch template this throw true try typedef typeid typename union unsigned using virtual void volatile while concept co_await co_return co_yield int8 int16 int32 int64 uint8 uint16 uint32 uint64 TEXT ",
            Self::CSharp | Self::Razor => " abstract as async await base bool break byte case catch char checked class const continue decimal default delegate do double else enum event explicit extern false finally fixed float for foreach get global if implicit in init int interface internal is lock long nameof namespace new not null object operator or and out override params partial private protected public readonly record ref required return sbyte sealed set short sizeof static string struct switch this throw true try typeof uint ulong unchecked unsafe ushort using value var virtual void volatile when where while with yield page inject inherits implements layout code rendermode attribute typeparam bind key ",
            Self::Rust => " as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while bool char str u8 u16 u32 u64 u128 usize i8 i16 i32 i64 i128 isize f32 f64 ",
            Self::Sql => " add all alter and as asc begin between by case cast check column commit constraint create cross database declare default delete desc distinct drop else end exec exists foreign from full group having identity if in index inner insert into is join key left like not null offset on or order outer over partition primary procedure references right rollback select set table then top transaction union unique update use values view when where with int bigint bit varchar nvarchar datetime2 decimal uniqueidentifier limit ",
            Self::Json => " true false null const let var function return if else for while import export from new class property readonly signal undefined ",
            Self::Script => " if else elif fi for foreach in do done while case esac function return param def class import from as try except catch finally with not and or True False None echo set export local ",
            _ => " true false ",
        }
    }
}

impl Tok {
    /// What a language server calls the kinds of names. The rest is None, as
    /// it can be seen without one.
    pub fn named(kind: &str) -> Option<Self> {
        Some(match kind {
            "variable" | "parameter" => Self::Text,
            "property" | "field" | "static" | "const" | "constant" | "event" => Self::Field,
            "class" | "interface" | "type" | "typeParameter" | "typeAlias" | "namespace" | "concept" => Self::Type,
            "struct" | "enum" | "enumMember" | "union" | "delegate" => Self::Value,
            "function" | "method" => Self::Func,
            "macro" => Self::Macro,
            _ => return None,
        })
    }

    /// A guess that a server can correct.
    pub fn is_name(self) -> bool {
        matches!(self, Self::Text | Self::Type | Self::Value | Self::Func | Self::Field | Self::Macro)
    }
}

/// Whose colours code has.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Palette {
    #[default]
    Theme,
    Rider,
    VisualStudio,
}

pub const PALETTES: [(&str, &str); 3] = [("theme", "As the theme"), ("rider", "Rider"), ("visual studio", "Visual Studio")];

impl Palette {
    pub fn by_name(name: &str) -> Option<Self> {
        PALETTES.iter().position(|p| p.0 == name).map(|i| [Self::Theme, Self::Rider, Self::VisualStudio][i])
    }
    pub fn name(self) -> &'static str {
        PALETTES[self as usize].0
    }

    pub fn color(self, t: &Theme, tok: Tok) -> Color32 {
        // Text and signs, keywords, types, values, functions, fields, macros,
        // strings, numbers and comments.
        let all: [u32; 10] = match (self, t.is_light()) {
            (Self::Theme, _) => return color(t, tok),
            (Self::Rider, false) => [0xbdbdbd, 0x6c95eb, 0xc191ff, 0xe1bfff, 0x39cc9b, 0x66c3cc, 0x6c95eb, 0xc9a26d, 0xed94c0, 0x85c46c],
            (Self::Rider, true) => [0x383838, 0x0f54d6, 0x6b2fba, 0x300073, 0x00855f, 0x0093a1, 0x0f54d6, 0x8c6c41, 0xab2f6b, 0x248700],
            (Self::VisualStudio, false) => [0xdcdcdc, 0x569cd6, 0x4ec9b0, 0x4ec9b0, 0xdcdca9, 0xdcdcdc, 0xbeb7ff, 0xd69d85, 0xb5cea8, 0x57a64a],
            (Self::VisualStudio, true) => [0x000000, 0x0000ff, 0x2b91af, 0x2b91af, 0x74531f, 0x000000, 0x8a1bff, 0xa31515, 0x098658, 0x008000],
        };
        let c = all[match tok {
            Tok::Text | Tok::Punct => 0,
            Tok::Keyword => 1,
            Tok::Type => 2,
            Tok::Value => 3,
            Tok::Func => 4,
            Tok::Field => 5,
            Tok::Macro => 6,
            Tok::Str => 7,
            Tok::Num => 8,
            Tok::Comment => 9,
            Tok::Added | Tok::Removed | Tok::Hunk => return color(t, tok),
        }];
        let [_, r, g, b] = c.to_be_bytes();
        Color32::from_rgb(r, g, b)
    }
}

fn color(t: &Theme, tok: Tok) -> Color32 {
    match tok {
        Tok::Text | Tok::Field => t.fg,
        Tok::Keyword => t.ansi[5],
        Tok::Type | Tok::Value => t.ansi[3],
        Tok::Func => t.ansi[4],
        Tok::Macro | Tok::Hunk => t.ansi[6],
        Tok::Str | Tok::Added => t.ansi[2],
        Tok::Num => t.ansi[11],
        Tok::Comment => t.muted(),
        Tok::Punct => crate::theme::mix(t.fg, t.muted(), 0.5),
        Tok::Removed => t.ansi[1],
    }
}

/// What a line starts inside of. `Code` is C# inside Razor, with brace depth.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum State {
    #[default]
    Normal,
    Block,
    RawStr,
    Tag,
    Code(u16),
    CodeBlock(u16),
    /// A Rust string, and a raw one with this many # around it.
    RustStr,
    RustRaw(u8),
}

#[derive(Default)]
pub struct Highlighter {
    /// State at the start of each line that has been worked out so far.
    starts: Vec<State>,
    /// The same for diffs, which hold two versions of a file.
    diffs: Vec<DiffState>,
}

#[derive(Clone, Copy, Default)]
struct DiffState {
    /// Language of the file the lines are from.
    lang: Lang,
    old: State,
    new: State,
    /// Lines of each version still to come in this hunk.
    left: (usize, usize),
}

pub type Spans = Vec<(Range<usize>, Tok)>;

impl Highlighter {
    pub fn invalidate(&mut self, line: usize) {
        self.starts.truncate(line + 1);
        self.diffs.truncate(line + 1);
    }

    /// Colors for one line, as byte ranges covering all of `text`.
    pub fn line(&mut self, rope: &Rope, lang: Lang, line: usize, text: &str) -> Spans {
        if lang == Lang::Diff {
            return self.diff_line(rope, line, text);
        }
        if self.starts.is_empty() {
            self.starts.push(State::Normal);
        }
        while self.starts.len() <= line {
            let i = self.starts.len() - 1;
            let s = rope.line(i).to_string();
            let next = scan(lang, self.starts[i], s.trim_end_matches(['\n', '\r'])).1;
            self.starts.push(next);
        }
        scan(lang, self.starts[line], text).0
    }

    fn diff_line(&mut self, rope: &Rope, line: usize, text: &str) -> Spans {
        if self.diffs.is_empty() {
            self.diffs.push(DiffState::default());
        }
        while self.diffs.len() <= line {
            let i = self.diffs.len() - 1;
            let s = rope.line(i).to_string();
            let mut next = scan_diff(self.diffs[i], s.trim_end_matches(['\n', '\r'])).1;
            if next.lang == Lang::Razor && s.starts_with("@@") && starts_in_code(rope, i + 1, next.left.0 + next.left.1) {
                // Deep enough that closing braces don't lead out of it.
                (next.old, next.new) = (State::Code(1000), State::Code(1000));
            }
            self.diffs.push(next);
        }
        scan_diff(self.diffs[line], text).0
    }
}

/// How many lines of both versions follow `@@ -1,2 +3,4 @@`.
fn hunk(s: &str) -> Option<(usize, usize)> {
    let mut parts = s.strip_prefix("@@ ")?.split(' ');
    let mut count = |sign: char| parts.next()?.strip_prefix(sign)?.split(',').nth(1).map_or(Some(1), |n| n.parse().ok());
    Some((count('-')?, count('+')?))
}

/// Guesses whether a hunk of a Razor file begins inside of a code block,
/// as what came before it isn't in the diff.
fn starts_in_code(rope: &Rope, from: usize, lines: usize) -> bool {
    let first = rope.lines_at(from).take(lines).find_map(|l| {
        let l = l.to_string();
        let t = l.get(1..).unwrap_or("").trim();
        (!t.is_empty()).then(|| t.to_owned())
    });
    first.is_some_and(|t| !t.starts_with(['<', '@']) && (t.ends_with([';', '{', '}']) || t.starts_with("//") || t.starts_with('[')))
}

fn scan_diff(mut d: DiffState, s: &str) -> (Spans, DiffState) {
    let whole = |t| vec![(0..s.len(), t)];
    if s.starts_with("@@") {
        (d.old, d.new, d.left) = (State::Normal, State::Normal, hunk(s).unwrap_or_default());
        return (whole(Tok::Hunk), d);
    }
    // Inside a hunk these are a removed "-- " or an added "++ ".
    if d.left == (0, 0) && let Some(name) = s.strip_prefix("--- ").or(s.strip_prefix("+++ ")) {
        let name = name.split('\t').next().unwrap_or("").trim().trim_matches('"');
        if name != "/dev/null" {
            d.lang = Lang::of(Path::new(name));
        }
        return (whole(Tok::Text), d);
    }
    let (sign, old, new) = match s.as_bytes().first() {
        Some(b'+') => (Tok::Added, false, true),
        Some(b'-') => (Tok::Removed, true, false),
        Some(b' ') | None => (Tok::Text, true, true),
        _ => return (whole(Tok::Text), d),
    };
    let code = s.get(1..).unwrap_or("");
    let mut spans = vec![];
    if old {
        (spans, d.old) = scan(d.lang, d.old, code);
        d.left.0 = d.left.0.saturating_sub(1);
    }
    if new {
        (spans, d.new) = scan(d.lang, d.new, code);
        d.left.1 = d.left.1.saturating_sub(1);
    }
    let mut out = vec![(0..s.len().min(1), sign)];
    out.extend(spans.into_iter().map(|(r, t)| (r.start + 1..r.end + 1, t)).filter(|(r, _)| !r.is_empty()));
    (out, d)
}

fn find(s: &str, from: usize, pat: &str) -> Option<usize> {
    s[from..].find(pat).map(|i| from + i + pat.len())
}

/// Where a Rust string ends whose inside starts at `from`.
fn rust_end(s: &str, from: usize, st: State) -> Option<usize> {
    if let State::RustRaw(n) = st {
        return find(s, from, &format!("\"{}", "#".repeat(n as usize)));
    }
    let (b, mut i) = (s.as_bytes(), from);
    while i < b.len() && b[i] != b'"' {
        i += if b[i] == b'\\' { 2 } else { 1 };
    }
    (i < b.len()).then_some(i + 1)
}

/// Whether text in JSON is the name of something, by what is around it. In
/// `a ? "b" : "c"` it isn't.
fn is_key(before: &str, after: &str) -> bool {
    let before = before.trim_end();
    after.trim_start().starts_with(':') && (before.is_empty() || before.ends_with(['{', ',']) || before.ends_with("*/"))
}

pub fn scan(lang: Lang, state: State, s: &str) -> (Spans, State) {
    let mut out: Spans = vec![];
    let whole = |t| vec![(0..s.len(), t)];
    // Diffs have their own way, see `scan_diff`.
    if matches!(lang, Lang::Plain | Lang::Diff) {
        return (whole(Tok::Text), State::Normal);
    }
    let mut push = |r: Range<usize>, t: Tok| {
        if r.is_empty() {
            return;
        }
        match out.last_mut() {
            Some((last, lt)) if *lt == t && last.end == r.start => last.end = r.end,
            _ => out.push((r, t)),
        }
    };
    let b = s.as_bytes();
    let markup = matches!(lang, Lang::Razor | Lang::Markup);
    let (mut i, mut st) = (0, state);
    let first = s.len() - s.trim_start().len();

    while i < s.len() {
        if let State::RustStr | State::RustRaw(_) = st {
            let end = rust_end(s, i, st);
            push(i..end.unwrap_or(s.len()), Tok::Str);
            let Some(end) = end else { return (out, st) };
            (i, st) = (end, State::Normal);
            continue;
        }
        // Finish anything left open by earlier lines.
        let close = match st {
            State::Block if markup => Some(if s[i..].contains("*@") && !s[i..].contains("-->") { "*@" } else { "-->" }),
            State::Block | State::CodeBlock(_) => Some("*/"),
            State::RawStr => Some("\"\"\""),
            _ => None,
        };
        if let Some(close) = close {
            let t = if st == State::RawStr { Tok::Str } else { Tok::Comment };
            let end = find(s, i, close);
            push(i..end.unwrap_or(s.len()), t);
            let Some(end) = end else { return (out, st) };
            i = end;
            st = if let State::CodeBlock(d) = st { State::Code(d) } else { State::Normal };
            continue;
        }
        let rest = &s[i..];
        let c = rest.chars().next().unwrap();
        let n = c.len_utf8();

        // Markup outside of C#. Lines of markup inside a code block count too.
        let in_code = matches!(st, State::Code(_));
        let html_line = in_code && b.get(first) == Some(&b'<') && lang == Lang::Razor;
        if markup && (!in_code || html_line) {
            if rest.starts_with("<!--") || rest.starts_with("@*") {
                let end = find(s, i, if c == '<' { "-->" } else { "*@" });
                push(i..end.unwrap_or(s.len()), Tok::Comment);
                if end.is_none() {
                    return (out, State::Block);
                }
                i = end.unwrap();
            } else if c == '<' {
                let len = rest[1..].find(|c: char| !(c.is_alphanumeric() || "/_.:-!?".contains(c))).map_or(rest.len(), |x| x + 1);
                let comp = rest[1..].trim_start_matches('/').starts_with(char::is_uppercase);
                push(i..i + len, if comp { Tok::Type } else { Tok::Keyword });
                i += len;
                if !in_code {
                    st = State::Tag;
                }
            } else if c == '>' || rest.starts_with("/>") {
                let len = if c == '>' { 1 } else { 2 };
                push(i..i + len, Tok::Keyword);
                i += len;
                if !in_code {
                    st = State::Normal;
                }
            } else if c == '"' && (st == State::Tag || in_code) {
                let end = find(s, i + 1, "\"").unwrap_or(s.len());
                push(i..end, Tok::Str);
                i = end;
            } else if c == '@' && lang == Lang::Razor {
                let len = rest[1..].find(|c: char| !(c.is_alphanumeric() || c == '_')).map_or(rest.len(), |x| x + 1);
                let word = &rest[1..len];
                let block = matches!(word, "" | "code" | "functions" | "if" | "for" | "foreach" | "while" | "switch" | "else" | "try" | "lock" | "using");
                push(i..i + len, if block || lang.keywords().contains(&format!(" {word} ")) { Tok::Macro } else { Tok::Func });
                i += len;
                if block && !in_code && (s[i..].contains('{') || (i == s.trim_end().len() && word != "")) {
                    st = State::Code(0);
                }
            } else {
                let attr = st == State::Tag || in_code;
                let len = if c.is_alphanumeric() { rest.find(|c: char| !(c.is_alphanumeric() || "-_:".contains(c))).unwrap_or(rest.len()) } else { n };
                push(i..i + len, if attr && s[i + len..].starts_with('=') { Tok::Func } else { Tok::Text });
                i += len;
            }
            continue;
        }

        let slash = !matches!(lang, Lang::Ini | Lang::Script | Lang::Sql | Lang::Css);
        let hash = matches!(lang, Lang::Ini | Lang::Script);
        if (slash && rest.starts_with("//")) || (hash && c == '#') || (lang == Lang::Ini && c == ';') || (lang == Lang::Sql && rest.starts_with("--")) {
            push(i..s.len(), Tok::Comment);
            break;
        }
        if rest.starts_with("/*") && !hash {
            let end = find(s, i + 2, "*/");
            push(i..end.unwrap_or(s.len()), Tok::Comment);
            match end {
                Some(e) => i = e,
                None => return (out, if let State::Code(d) = st { State::CodeBlock(d) } else { State::Block }),
            }
            continue;
        }
        if c == '#' && i == first && matches!(lang, Lang::Cpp | Lang::CSharp) {
            let word = rest[1..].len() - rest[1..].trim_start().len() + 1;
            let len = rest[word..].find(|c: char| !c.is_alphabetic()).map_or(rest.len(), |x| x + word);
            push(i..i + len, Tok::Macro);
            i += len;
            if s[i..].trim_start().starts_with('<') {
                push(i..s.len(), Tok::Str);
                break;
            }
            continue;
        }
        if lang == Lang::CSharp && rest.starts_with("\"\"\"") {
            let end = find(s, i + 3, "\"\"\"");
            push(i..end.unwrap_or(s.len()), Tok::Str);
            match end {
                Some(e) => i = e,
                None => return (out, State::RawStr),
            }
            continue;
        }
        if lang == Lang::Rust && matches!(c, '"' | 'r' | 'b') {
            // "text", r"C:\", r#"say "hi""# and the same with b.
            let raw = rest.strip_prefix('b').unwrap_or(rest).strip_prefix('r').map(|r| r.len() - r.trim_start_matches('#').len());
            let start = match raw {
                Some(n) if n < 256 => (i + rest.find('r').unwrap_or(0) + 1 + n, State::RustRaw(n as u8)),
                _ => (i, State::RustStr),
            };
            if b.get(start.0) == Some(&b'"') {
                push(i..start.0 + 1, Tok::Str);
                (i, st) = (start.0 + 1, start.1);
                continue;
            }
        }
        // A lone ' is a Rust lifetime or a C++ digit separator, not a string.
        let lifetime = c == '\'' && lang == Lang::Rust && rest.chars().nth(2) != Some('\'') && b.get(i + 1) != Some(&b'\\');
        if (c == '"' || c == '\'' || (c == '`' && lang == Lang::Json)) && !lifetime {
            let verbatim = i > 0 && b[i - 1] == b'@';
            let mut j = i + 1;
            while j < b.len() && b[j] != c as u8 {
                j += if b[j] == b'\\' && !verbatim { 2 } else { 1 };
            }
            let mut j = (j + 1).min(s.len());
            while !s.is_char_boundary(j) {
                j += 1;
            }
            push(i..j, if lang == Lang::Json && is_key(&s[..i], &s[j..]) { Tok::Func } else { Tok::Str });
            i = j;
            continue;
        }
        if c.is_ascii_digit() {
            let mut len = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '\'')).unwrap_or(rest.len());
            // In `pair.0.len()` and `0..n` the point isn't part of the number.
            if lang == Lang::Rust && let Some(p) = rest[..len].find('.').filter(|p| (i > 0 && b[i - 1] == b'.') || !b.get(i + p + 1).is_some_and(u8::is_ascii_digit)) {
                len = p;
            }
            push(i..i + len, Tok::Num);
            i += len;
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let len = rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len());
            let w = &rest[..len];
            let after = rest[len..].trim_start();
            let key = if lang == Lang::Sql { w.to_lowercase() } else { w.into() };
            let caps = len > 2 && !w.chars().any(|c| c.is_lowercase()) && w.chars().any(|c| c.is_alphabetic());
            let member = matches!(lang, Lang::Cpp | Lang::Rust) && ((s[..i].ends_with('.') && !s[..i].ends_with("..")) || (lang == Lang::Cpp && s[..i].ends_with("->")));
            // Unreal's FVector is a struct and its EHealth an enum.
            let mut two = w.chars();
            let value = lang == Lang::Cpp && matches!(two.next(), Some('F' | 'E')) && two.next().is_some_and(char::is_uppercase) && w.chars().any(char::is_lowercase);
            let tok = if lang.keywords().contains(&format!(" {key} ")) {
                Tok::Keyword
            } else if member && !after.starts_with('(') {
                Tok::Field
            } else if caps && matches!(lang, Lang::Cpp | Lang::Rust) {
                Tok::Macro
            } else if after.starts_with('(') || (lang == Lang::Rust && after.starts_with('!')) {
                Tok::Func
            } else if matches!(lang, Lang::Ini | Lang::Css) && (after.starts_with('=') || after.starts_with(':')) {
                Tok::Func
            } else if lang == Lang::Cpp && after.starts_with("->") {
                Tok::Text
            } else if value {
                Tok::Value
            } else if c.is_uppercase() && !matches!(lang, Lang::Ini | Lang::Sql | Lang::Script) {
                Tok::Type
            } else {
                Tok::Text
            };
            push(i..i + len, tok);
            i += len;
            continue;
        }
        if let State::Code(d) = st {
            if c == '{' {
                st = State::Code(d + 1);
            } else if c == '}' {
                st = if d <= 1 { State::Normal } else { State::Code(d - 1) };
            }
        }
        push(i..i + n, if c.is_whitespace() { Tok::Text } else { Tok::Punct });
        i += n;
    }
    (out, st)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tok(lang: Lang, s: &str, word: &str) -> Tok {
        let at = s.find(word).unwrap();
        scan(lang, State::Normal, s).0.into_iter().find(|(r, _)| r.contains(&at)).unwrap().1
    }

    #[test]
    fn unreal_cpp() {
        let s = "UPROPERTY(EditAnywhere) TObjectPtr<UStaticMesh> Mesh = nullptr; // hi";
        assert_eq!(tok(Lang::Cpp, s, "UPROPERTY"), Tok::Macro);
        assert_eq!(tok(Lang::Cpp, s, "TObjectPtr"), Tok::Type);
        assert_eq!(tok(Lang::Cpp, s, "nullptr"), Tok::Keyword);
        assert_eq!(tok(Lang::Cpp, s, "// hi"), Tok::Comment);
        assert_eq!(tok(Lang::Cpp, "#include \"A.h\"", "#inc"), Tok::Macro);
        let s = "Owner->Health = Run(FVector::Zero(), EMode::Fast, x.Size, Owner->Stop());";
        for (word, want) in [("Health", Tok::Field), ("Size", Tok::Field), ("Stop", Tok::Func), ("Owner", Tok::Text), ("FVector", Tok::Value), ("EMode", Tok::Value), ("Run", Tok::Func)] {
            assert_eq!(tok(Lang::Cpp, s, word), want, "{word}");
        }
    }

    #[test]
    fn json_keys() {
        let s = r#"{ "Name": "Tools", "a:b" : ["x", "y"], "last": true }"#;
        for (word, want) in [("Name", Tok::Func), ("Tools", Tok::Str), ("a:b", Tok::Func), ("x", Tok::Str), ("y", Tok::Str), ("last", Tok::Func), ("true", Tok::Keyword)] {
            assert_eq!(tok(Lang::Json, s, word), want, "{word}");
        }
        assert_eq!(tok(Lang::Json, "    \"FileVersion\": 3,", "File"), Tok::Func);
        assert_eq!(tok(Lang::Json, "x = a ? \"b\" : \"c\"", "b"), Tok::Str);
        assert_eq!(tok(Lang::Json, "case \"b\": f()", "b\""), Tok::Str);
    }

    #[test]
    fn every_palette_can_be_read() {
        let dir = std::env::temp_dir().join(format!("codex-palettes-{}", std::process::id()));
        let store = crate::theme::Store::at(&dir);
        store.seed().unwrap();
        for (name, _) in PALETTES {
            let p = Palette::by_name(name).unwrap();
            assert_eq!(p.name(), name);
            for theme in store.list().iter().filter(|_| p != Palette::Theme) {
                let t = Theme::from(store.load(theme).unwrap());
                for tok in [Tok::Text, Tok::Keyword, Tok::Type, Tok::Value, Tok::Func, Tok::Field, Tok::Macro, Tok::Str, Tok::Num, Tok::Comment] {
                    let c = p.color(&t, tok);
                    let n = master::Rgb(c.r(), c.g(), c.b()).contrast(t.shared.bg);
                    assert!(n > 2.4, "{name} on {theme}: {tok:?} {n}");
                }
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rust_strings_and_lifetimes() {
        for (s, word, want) in [("let p = r\"C:\\\"; done", "done", Tok::Text), ("r#\"say \"hi\" x\"# + 1", "hi", Tok::Str), ("r#\"say \"hi\"\"# + 1", "1", Tok::Num), ("fn f<'a>(x: &'a str)", "str", Tok::Keyword), ("let c = 'é'; done", "done", Tok::Text), ("br\"\\\" done", "done", Tok::Text), ("raw + bits", "bits", Tok::Text), ("a.0.len()", "len", Tok::Func), ("0..n", "n", Tok::Text), ("1.5e3", "5e3", Tok::Num)] {
            assert_eq!(tok(Lang::Rust, s, word), want, "{s}");
        }
        assert_eq!(scan(Lang::Rust, State::Normal, "a(\"one \\").1, State::RustStr);
        assert_eq!(scan(Lang::Rust, State::RustStr, "two\", 3)").1, State::Normal);
        assert_eq!(scan(Lang::Rust, State::Normal, "r##\"a\"#").1, State::RustRaw(2));
    }

    #[test]
    fn razor_switches_between_markup_and_code() {
        let src = "<Card Title=\"x\">@Name</Card>\n@code {\n    private int count = 1;\n    void F() { }\n}\n<p>text</p>";
        let rope = Rope::from_str(src);
        let mut h = Highlighter::default();
        let mut at = |line: usize, word: &str| {
            let t = rope.line(line).to_string().trim_end().to_owned();
            let i = t.find(word).unwrap();
            h.line(&rope, Lang::Razor, line, &t).into_iter().find(|(r, _)| r.contains(&i)).unwrap().1
        };
        assert_eq!(at(0, "Card"), Tok::Type);
        assert_eq!(at(2, "private"), Tok::Keyword);
        assert_eq!(at(2, "1"), Tok::Num);
        assert_eq!(at(5, "text"), Tok::Text);
        assert_eq!(at(5, "<p"), Tok::Keyword);
    }

    #[test]
    fn diffs_keep_the_colours_of_their_language() {
        let src = "diff --git a/q.sql b/q.sql\n--- a/q.sql\n+++ b/q.sql\n@@ -1,2 +1 @@\n--- note\n select 1\n\
                   --- a/A.cs\n+++ b/A.cs\n@@ -5,3 +5,4 @@ class A\n-/* old\n+return 1;\n still\n+\n+é\n-*/ int b;\n\\ No newline at end of file\n\
                   --- a/P.razor\n+++ /dev/null\n@@ -9,2 +9,0 @@\n-    }\n-    private int c;\n";
        let rope = Rope::from_str(src);
        let mut h = Highlighter::default();
        let mut at = |line: usize, word: &str| {
            let t = rope.line(line).to_string().trim_end_matches('\n').to_owned();
            let i = t.find(word).unwrap();
            let spans = h.line(&rope, Lang::Diff, line, &t);
            assert_eq!(spans.iter().fold(0, |at, (r, _)| if r.start == at { r.end } else { usize::MAX }), t.len(), "{t:?}");
            (spans[0].1, spans.into_iter().find(|(r, _)| r.contains(&i)).unwrap().1)
        };
        assert_eq!(at(2, "q"), (Tok::Text, Tok::Text));
        assert_eq!(at(3, "1"), (Tok::Hunk, Tok::Hunk));
        assert_eq!(at(4, "note"), (Tok::Removed, Tok::Comment));
        assert_eq!(at(5, "select"), (Tok::Text, Tok::Keyword));
        assert_eq!(at(6, "A"), (Tok::Text, Tok::Text));
        assert_eq!(at(9, "old"), (Tok::Removed, Tok::Comment));
        // The comment was only open in the old version.
        assert_eq!(at(10, "return"), (Tok::Added, Tok::Keyword));
        assert_eq!(at(12, "+"), (Tok::Added, Tok::Added));
        assert_eq!(at(13, "é"), (Tok::Added, Tok::Text));
        assert_eq!(at(14, "int"), (Tok::Removed, Tok::Keyword));
        assert_eq!(at(20, "private"), (Tok::Removed, Tok::Keyword));
    }

    #[test]
    fn spans_always_cover_the_line_exactly() {
        let bits = ["\"", "'", "\\", "/*", "*/", "//", "é", "🙂", "<", ">", "@", "@*", "*@", "{", "}", "#", " ", "a", "1", "\"\"\"", "<!--", "-->", "=", "A", "@code", "/>", "r#", "b"];
        let langs = [Lang::Cpp, Lang::CSharp, Lang::Razor, Lang::Markup, Lang::Css, Lang::Json, Lang::Ini, Lang::Sql, Lang::Rust, Lang::Script];
        let mut seed = 7u64;
        let mut r = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        for lang in langs {
            let mut st = State::Normal;
            for _ in 0..4000 {
                let s: String = (0..r(12)).map(|_| bits[r(bits.len())]).collect();
                let (spans, next) = scan(lang, st, &s);
                let mut at = 0;
                for (range, _) in spans {
                    assert!(range.start == at && s.is_char_boundary(range.end), "{lang:?} {s:?}");
                    at = range.end;
                }
                assert_eq!(at, s.len(), "{lang:?} {st:?} {s:?}");
                st = next;
            }
        }
    }
}
