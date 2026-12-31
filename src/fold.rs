//! Parts of a file that can be collapsed: regions, as plugins name them, and
//! the methods and types of languages with brackets.

use crate::syntax::{Lang, State, Tok, scan};
use ropey::Rope;
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Region,
    /// Types and namespaces, which hold others.
    Type,
    Method,
}

/// The first line stays, those after it up to the last one can be hidden.
#[derive(Clone, Debug, PartialEq)]
pub struct Fold {
    pub from: usize,
    pub to: usize,
    pub kind: Kind,
    pub closed: bool,
}

/// How a region begins and ends, such as `#region` and `#endregion`.
pub type Marks = (String, String);

/// Languages whose methods are found.
pub fn has_blocks(lang: Lang) -> bool {
    matches!(lang, Lang::Cpp | Lang::CSharp | Lang::Rust | Lang::Razor)
}

/// Whether a line begins with this mark. How many spaces are in it doesn't matter.
fn begins(line: &str, mark: &str) -> bool {
    let mut line = line.trim_start();
    for (n, w) in mark.split_whitespace().enumerate() {
        let t = line.trim_start();
        // `# pragma` is the same as `#pragma`.
        let rest = match (n, w.strip_prefix('#'), t.strip_prefix('#')) {
            (0, Some(w), Some(t)) => t.trim_start().strip_prefix(w),
            _ => t.strip_prefix(w),
        };
        let Some(rest) = rest else { return false };
        let word = |c: char| c.is_alphanumeric() || c == '_';
        if w.ends_with(word) && rest.starts_with(word) {
            return false;
        }
        line = rest;
    }
    true
}

/// What came before a bracket, since the last one or a semicolon.
#[derive(Clone, Default)]
struct Head {
    any: bool,
    line: usize,
    round: usize,
    angle: usize,
    holds: bool,
    /// Nothing after it says what this is any more.
    sure: bool,
    /// An `if` or a loop, which isn't collapsed.
    flow: bool,
}

impl Head {
    fn word(&mut self, w: &str, lang: Lang, line: usize) {
        if lang == Lang::Razor && w.starts_with('@') {
            *self = Self { holds: matches!(w, "@code" | "@functions"), sure: true, flow: true, ..Self::default() };
            self.flow = !self.holds;
        } else if !self.sure && self.round == 0 && self.angle == 0 {
            if !self.any && matches!(w, "if" | "else" | "for" | "foreach" | "while" | "do" | "switch" | "try" | "catch" | "finally" | "lock" | "loop" | "match") {
                self.flow = true;
            }
            match w {
                // `where T : class` and `-> impl Trait` say nothing about it.
                "where" | "requires" | "fn" => self.sure = true,
                "class" | "struct" | "enum" | "namespace" | "union" => self.holds = true,
                "interface" | "record" if matches!(lang, Lang::CSharp | Lang::Razor) => self.holds = true,
                "impl" | "trait" | "mod" if lang == Lang::Rust => self.holds = true,
                "extern" => self.holds = lang == Lang::Cpp,
                _ => {}
            }
        }
        (self.any, self.line) = (true, line);
    }

    fn sign(&mut self, c: char, line: usize) {
        match c {
            '(' | '[' => self.round += 1,
            ')' | ']' => self.round = self.round.saturating_sub(1),
            '<' => self.angle += 1,
            '>' => self.angle = self.angle.saturating_sub(1),
            _ => {}
        }
        (self.any, self.line) = (true, line);
    }
}

#[derive(Clone)]
struct Open {
    from: usize,
    /// None: only counted, as it is in a method or none itself.
    kind: Option<Kind>,
    head: Head,
}

/// Everything that can be collapsed, by where it begins.
pub fn find(rope: &Rope, lang: Lang, marks: Option<&Marks>) -> Vec<Fold> {
    let mut out: Vec<Fold> = vec![];
    let mut add = |from: usize, to: usize, kind| {
        if to > from {
            out.push(Fold { from, to, kind, closed: false });
        }
    };
    let blocks = has_blocks(lang);
    let (mut state, mut regions) = (State::Normal, vec![]);
    let (mut head, mut open, mut before): (Head, Vec<Open>, Option<Head>) = (Head::default(), vec![], None);
    // What was open where each #if began: its #else starts from there again.
    let mut ifs: Vec<(Vec<Open>, Head)> = vec![];
    let mut goes_on = false;
    for (n, line) in rope.lines().enumerate() {
        let text = line.to_string();
        let text = text.trim_end_matches(['\n', '\r']);
        let code = matches!(state, State::Normal | State::Code(_));
        let (spans, next) = scan(lang, state, text);
        state = next;
        if code && let Some((start, end)) = marks {
            if begins(text, end) {
                if let Some(from) = regions.pop() {
                    add(from, n, Kind::Region);
                }
                continue;
            }
            if begins(text, start) {
                regions.push(n);
                continue;
            }
        }
        if !blocks {
            continue;
        }
        let command = code && lang != Lang::Rust && text.trim_start().starts_with('#');
        if command || goes_on {
            if !goes_on {
                let word = text.trim_start()[1..].trim_start();
                if word.starts_with("if") {
                    ifs.push((open.clone(), head.clone()));
                } else if word.starts_with("el") {
                    if let Some(i) = ifs.last() {
                        (open, head) = i.clone();
                    }
                } else if word.starts_with("endif") {
                    ifs.pop();
                }
            }
            goes_on = text.ends_with('\\');
            continue;
        }
        let mut first = true;
        for (r, tok) in spans {
            let part = &text[r];
            if tok == Tok::Comment || part.trim().is_empty() {
                continue;
            }
            if tok != Tok::Punct {
                if tok == Tok::Str {
                    head.word("", lang, n);
                } else {
                    part.split_whitespace().for_each(|w| head.word(w, lang, n));
                }
                (first, before) = (false, None);
                continue;
            }
            for c in part.chars() {
                // In C++, `: a{1}, b{2} {` is one head although it has brackets.
                if matches!(c, ',' | '{') && lang == Lang::Cpp && let Some(b) = before.take() {
                    head = b;
                }
                before = None;
                match c {
                    '{' => {
                        let inside = open.last().is_none_or(|o| o.kind == Some(Kind::Type));
                        let kind = if head.holds { Kind::Type } else { Kind::Method };
                        // A bracket alone in its line belongs to the line of the head.
                        let from = if first && head.any { head.line } else { n };
                        let kind = (inside && !head.flow && head.round == 0).then_some(kind);
                        open.push(Open { from, kind, head: std::mem::take(&mut head) });
                    }
                    '}' => {
                        head = Head::default();
                        if let Some(o) = open.pop() {
                            if let Some(kind) = o.kind {
                                add(o.from, n, kind);
                            }
                            before = Some(Head { line: n, ..o.head });
                        }
                    }
                    ';' if head.round == 0 => head = Head::default(),
                    c => head.sign(c, n),
                }
                first = false;
            }
        }
    }
    out.sort_by_key(|f| (f.from, std::cmp::Reverse(f.to)));
    // One for each line, the one around the others.
    out.dedup_by_key(|f| f.from);
    out
}

/// Which lines can be seen, and in which row each is.
#[derive(Clone, Debug, Default)]
pub struct Rows {
    hidden: Vec<Range<usize>>,
    /// Lines with a row above them that isn't of the text, and those rows.
    above: Vec<(usize, usize)>,
}

impl Rows {
    /// `folds` in the order in which they begin.
    pub fn new(folds: &[Fold]) -> Self {
        let mut hidden: Vec<Range<usize>> = vec![];
        for f in folds.iter().filter(|f| f.closed) {
            let r = f.from + 1..f.to + 1;
            match hidden.last_mut() {
                Some(l) if r.start <= l.end => l.end = l.end.max(r.end),
                _ => hidden.push(r),
            }
        }
        Self { hidden, above: vec![] }
    }

    /// With a row above each of these lines that can be seen.
    pub fn with(mut self, lines: impl Iterator<Item = usize>) -> Self {
        let seen: Vec<_> = lines.filter(|l| self.around(*l).is_none()).map(|l| (l, self.row(l))).collect();
        self.above = seen.into_iter().enumerate().map(|(n, (l, row))| (l, row + n)).collect();
        self
    }

    /// Whether a row is above a line instead of one.
    pub fn is_above(&self, row: usize) -> bool {
        self.above.binary_search_by_key(&row, |a| a.1).is_ok()
    }

    pub fn count(&self, lines: usize) -> usize {
        lines - self.hidden.iter().map(|h| h.len()).sum::<usize>() + self.above.len()
    }

    fn around(&self, line: usize) -> Option<&Range<usize>> {
        self.hidden.get(self.hidden.partition_point(|h| h.end <= line)).filter(|h| h.contains(&line))
    }

    /// A hidden line is in the row of the one it is hidden behind.
    pub fn row(&self, line: usize) -> usize {
        let line = self.around(line).map_or(line, |h| h.start - 1);
        line - self.hidden.iter().take_while(|h| h.end <= line).map(|h| h.len()).sum::<usize>() + self.above.partition_point(|a| a.0 <= line)
    }

    pub fn line(&self, row: usize) -> usize {
        let mut line = row - self.above.partition_point(|a| a.1 < row);
        for h in &self.hidden {
            if h.start > line {
                break;
            }
            line += h.len();
        }
        line
    }

    /// The lines that can be seen on both sides of a hidden one.
    pub fn beside(&self, line: usize) -> Option<(usize, usize)> {
        self.around(line).map(|h| (h.start - 1, h.end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folds(lang: Lang, text: &str) -> Vec<(usize, usize, Kind)> {
        let marks = if lang == Lang::Cpp { ("#pragma region", "#pragma endregion") } else { ("#region", "#endregion") };
        find(&Rope::from_str(text), lang, Some(&(marks.0.into(), marks.1.into()))).into_iter().map(|f| (f.from, f.to, f.kind)).collect()
    }
    use Kind::*;

    #[test]
    fn regions_can_be_in_each_other() {
        let text = "#pragma region Outer\nint a;\n  #  pragma   region\nint b;\n#pragma endregion\n#pragma endregion Outer\n#pragma regional\n#pragma endregion\n#pragma region open\n";
        assert_eq!(folds(Lang::Cpp, text), [(0, 5, Region), (2, 4, Region)]);
        assert_eq!(folds(Lang::CSharp, "/*\n#region no\n*/\n#region Yes\nint a;\n#endregion\n"), [(3, 5, Region)]);
        // One may begin in a class and hold only some of its methods.
        assert_eq!(folds(Lang::CSharp, "class A\n{\n    #region X\n    void F()\n    {\n    }\n    #endregion\n}\n"), [(0, 7, Type), (2, 6, Region), (3, 5, Method)]);
    }

    #[test]
    fn methods_of_cpp() {
        let text = "namespace N {\nclass FOO_API A : public B\n{\npublic:\n\tUFUNCTION()\n\tvoid F(int a,\n\t\tint b) const\n\t{\n\t\tif (a) {\n\t\t\tb();\n\t\t}\n\t}\n\tint Short() { return 1; }\n};\n}\ntemplate <class T>\nT Max(T a) {\n\twhile (a)\n\t{\n\t}\n}\nA::A()\n\t: X{1}, Y{2}\n{\n}\n";
        assert_eq!(folds(Lang::Cpp, text), [(0, 14, Type), (1, 13, Type), (6, 11, Method), (16, 20, Method), (22, 24, Method)]);
        // Brackets in text and comments are none.
        assert_eq!(folds(Lang::Cpp, "void f() { // {\n  g(\"{\", '{'); /* {\n { */\n}\nvoid g()\n{\n}\n"), [(0, 3, Method), (4, 6, Method)]);
    }

    #[test]
    fn only_one_side_of_an_if_counts() {
        let text = "#if A\nvoid f(int a) {\n#else\nvoid f() {\n#endif\n\tg();\n}\n#define X(a) { \\\n\t{ a\nvoid h() {\n}\n";
        assert_eq!(folds(Lang::Cpp, text), [(3, 6, Method), (9, 10, Method)]);
    }

    #[test]
    fn methods_of_csharp_and_razor() {
        let text = "namespace A;\npublic record P(int X)\n{\n    public int Name\n    {\n        get;\n        set;\n    }\n    enum E { A, B }\n    void F<T>() where T : class\n    {\n        foreach (var a in b)\n        {\n        }\n    }\n    int G() =>\n        1;\n}\n";
        assert_eq!(folds(Lang::CSharp, text), [(1, 17, Type), (3, 7, Method), (9, 14, Method)]);
        let text = "<p class=\"a\">{x}</p>\n@if (a)\n{\n    <b>x</b>\n}\n@code {\n    void F()\n    {\n    }\n}\n";
        assert_eq!(folds(Lang::Razor, text), [(5, 9, Type), (6, 8, Method)]);
    }

    #[test]
    fn methods_of_rust() {
        let text = "#[derive(Clone)]\nstruct A {\n    a: u8,\n}\nimpl<T> A\nwhere\n    T: Copy,\n{\n    fn f(&self) -> impl Fn() {\n        match x {\n        }\n    }\n}\n";
        assert_eq!(folds(Lang::Rust, text), [(1, 3, Type), (6, 12, Type), (8, 11, Method)]);
        assert!(folds(Lang::Json, "{\n}\n").is_empty());
    }

    #[test]
    fn rows_skip_what_is_hidden() {
        let fold = |from, to, closed| Fold { from, to, kind: Method, closed };
        let r = Rows::new(&[fold(0, 9, false), fold(1, 3, true), fold(2, 3, true), fold(5, 7, true), fold(7, 8, true)]);
        assert_eq!(r.count(10), 5);
        assert_eq!((0..5).map(|n| r.line(n)).collect::<Vec<_>>(), [0, 1, 4, 5, 9]);
        assert_eq!((0..10).map(|n| r.row(n)).collect::<Vec<_>>(), [0, 1, 1, 1, 2, 3, 3, 3, 3, 4]);
        assert_eq!((r.beside(3), r.beside(4), r.beside(8)), (Some((1, 4)), None, Some((5, 9))));
    }

    #[test]
    fn a_line_can_have_a_row_above_it() {
        let fold = Fold { from: 3, to: 5, kind: Kind::Region, closed: true };
        let r = Rows::new(&[fold]).with([0, 2, 4, 7].into_iter());
        // Lines 0 to 3, 6 and on; 4 and 5 are hidden.
        assert_eq!((0..10).map(|n| (r.line(n), r.is_above(n))).collect::<Vec<_>>(), [(0, true), (0, false), (1, false), (2, true), (2, false), (3, false), (6, false), (7, true), (7, false), (8, false)]);
        assert_eq!([0, 1, 2, 3, 4, 6, 7, 8].map(|l| r.row(l)), [1, 2, 4, 5, 5, 6, 8, 9]);
        assert_eq!(r.count(9), 10);
    }

    #[test]
    fn a_large_file_does_not_take_long() {
        let text = "void f() {\n\tif (a) { b(\"c\"); } // d\n}\n".repeat(20_000);
        let start = std::time::Instant::now();
        assert_eq!(folds(Lang::Cpp, &text).len(), 20_000);
        assert!(start.elapsed().as_secs() < 10);
    }
}
