//! What a search looks for in a line: text or a regular expression. Our own,
//! as it needs no library, and never takes longer than the text is long.

use std::ops::Range;

/// More than anyone needs to see in one line. Minified files have endless ones.
const PER_LINE: usize = 200;
/// What `a{1000}{1000}` would become is too much.
const LONGEST: usize = 20_000;

pub struct Pattern {
    case: bool,
    words: bool,
    kind: Kind,
}

enum Kind {
    Text(String),
    Regex(Vec<Op>),
}

#[derive(Clone, Debug)]
enum Op {
    Char(char),
    Any,
    /// Ranges, and whether it is everything but them.
    Set(Vec<(char, char)>, bool),
    Start,
    End,
    /// The edge of a word, or anything that isn't one.
    Edge(bool),
    /// Tries the first one first.
    Split(usize, usize),
    Jump(usize),
    Match,
}

enum Node {
    One(Op),
    All(Vec<Node>),
    Either(Vec<Node>),
    Repeat { of: Box<Node>, least: usize, most: Option<usize>, lazy: bool },
}

/// One letter in, one letter out, so that places stay the same.
fn fold(c: char) -> char {
    let mut l = c.to_lowercase();
    match (l.next(), l.next()) {
        (Some(x), None) => x,
        _ => c,
    }
}

fn fold_text(s: &str) -> String {
    if s.is_ascii() { s.to_ascii_lowercase() } else { s.chars().map(fold).collect() }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Pattern {
    pub fn new(text: &str, case: bool, words: bool, regex: bool) -> Result<Self, String> {
        let kind = if regex {
            let mut r = Reader { text: text.chars().collect(), at: 0, deep: 0 };
            let mut node = r.either()?;
            if r.at < r.text.len() {
                return Err("There is a ) without a (".into());
            }
            if words {
                node = Node::All(vec![Node::One(Op::Edge(true)), node, Node::One(Op::Edge(true))]);
            }
            let mut ops = vec![];
            compile(&node, &mut ops)?;
            ops.push(Op::Match);
            Kind::Regex(ops)
        } else {
            Kind::Text(if case { text.to_owned() } else { fold_text(text) })
        };
        Ok(Self { case, words, kind })
    }

    /// Where it is in a line, in letters.
    pub fn in_line(&self, line: &str) -> Vec<Range<usize>> {
        match &self.kind {
            Kind::Text(_) if self.case => self.text_in(line),
            Kind::Text(_) => self.text_in(&fold_text(line)),
            Kind::Regex(ops) => {
                let text: Vec<char> = line.chars().collect();
                let mut run = Run::new(ops, self.case);
                let (mut out, mut from) = (vec![], 0);
                while from <= text.len() && out.len() < PER_LINE {
                    let Some(r) = run.find(&text, from) else { break };
                    from = if r.is_empty() { r.end + 1 } else { r.end };
                    if !r.is_empty() {
                        out.push(r);
                    }
                }
                out
            }
        }
    }

    /// In a line whose letters are small already, unless they matter.
    fn text_in(&self, line: &str) -> Vec<Range<usize>> {
        let Kind::Text(want) = &self.kind else { return vec![] };
        let Some(first) = want.chars().next() else { return vec![] };
        let last = want.chars().next_back().unwrap_or(first);
        let long = want.chars().count();
        // `at` is a byte, and `letters` how many letters are before it.
        let (mut out, mut at, mut letters) = (vec![], 0, 0);
        while let Some(i) = line[at..].find(want.as_str()).filter(|_| out.len() < PER_LINE) {
            letters += line[at..at + i].chars().count();
            at += i;
            let end = at + want.len();
            let inside = (is_word(first) && line[..at].chars().next_back().is_some_and(is_word)) || (is_word(last) && line[end..].chars().next().is_some_and(is_word));
            if self.words && inside {
                (at, letters) = (at + first.len_utf8(), letters + 1);
            } else {
                out.push(letters..letters + long);
                (at, letters) = (end, letters + long);
            }
        }
        out
    }

    /// Every line that has it: its number, the line and where. Stops when `f`
    /// returns false.
    pub fn lines(&self, text: &str, mut f: impl FnMut(usize, &str, Vec<Range<usize>>) -> bool) {
        let Kind::Text(want) = &self.kind else {
            for (n, l) in text.lines().enumerate() {
                let found = self.in_line(l);
                if !found.is_empty() && !f(n, l, found) {
                    break;
                }
            }
            return;
        };
        let small;
        let hay = if self.case {
            text
        } else {
            small = fold_text(text);
            &small
        };
        // Most files don't have it at all.
        if want.is_empty() || !hay.contains(want.as_str()) {
            return;
        }
        for (n, (l, h)) in text.lines().zip(hay.lines()).enumerate() {
            let found = self.text_in(h);
            if !found.is_empty() && !f(n, l, found) {
                break;
            }
        }
    }
}

struct Reader {
    text: Vec<char>,
    at: usize,
    deep: usize,
}

fn class(c: char) -> Option<(Vec<(char, char)>, bool)> {
    let v = match c.to_ascii_lowercase() {
        'd' => vec![('0', '9')],
        // Letters of other languages count as well.
        'w' => vec![('0', '9'), ('a', 'z'), ('A', 'Z'), ('_', '_'), ('\u{aa}', '\u{aa}'), ('\u{b5}', '\u{b5}'), ('\u{ba}', '\u{ba}'), ('\u{c0}', '\u{d6}'), ('\u{d8}', '\u{f6}'), ('\u{f8}', '\u{1fff}'), ('\u{2c00}', '\u{2dff}'), ('\u{3040}', '\u{d7ff}')],
        's' => vec![(' ', ' '), ('\t', '\r'), ('\u{a0}', '\u{a0}'), ('\u{2000}', '\u{200a}'), ('\u{3000}', '\u{3000}')],
        _ => return None,
    };
    Some((v, c.is_ascii_uppercase()))
}

/// Everything that isn't in these ranges.
fn others(mut v: Vec<(char, char)>) -> Vec<(char, char)> {
    v.sort_unstable();
    let (mut out, mut from) = (vec![], 0u32);
    let mut add = |a: u32, b: u32| {
        // No letter is between these two.
        for (a, b) in [(a, b.min(0xd7ff)), (a.max(0xe000), b)] {
            if let (true, Some(a), Some(b)) = (a <= b, char::from_u32(a), char::from_u32(b)) {
                out.push((a, b));
            }
        }
    };
    for (a, b) in v {
        if a as u32 > from {
            add(from, a as u32 - 1);
        }
        from = from.max(b as u32 + 1);
    }
    add(from, char::MAX as u32);
    out
}

impl Reader {
    fn peek(&self) -> Option<char> {
        self.text.get(self.at).copied()
    }
    fn next(&mut self) -> Option<char> {
        let c = self.peek();
        self.at += c.is_some() as usize;
        c
    }
    fn take(&mut self, c: char) -> bool {
        let hit = self.peek() == Some(c);
        self.at += hit as usize;
        hit
    }

    fn either(&mut self) -> Result<Node, String> {
        let mut v = vec![self.all()?];
        while self.take('|') {
            v.push(self.all()?);
        }
        Ok(if v.len() == 1 { v.remove(0) } else { Node::Either(v) })
    }

    fn all(&mut self) -> Result<Node, String> {
        let mut v = vec![];
        while let Some(c) = self.peek().filter(|c| !matches!(c, '|' | ')')) {
            self.at += 1;
            let node = self.one(c)?;
            v.push(self.repeated(node)?);
        }
        Ok(Node::All(v))
    }

    fn one(&mut self, c: char) -> Result<Node, String> {
        Ok(Node::One(match c {
            '.' => Op::Any,
            '^' => Op::Start,
            '$' => Op::End,
            '(' => {
                if self.take('?') && !self.take(':') {
                    return Err("Of the groups that start with (? only (?: is known".into());
                }
                self.deep += 1;
                if self.deep > 100 {
                    return Err("Too many groups in groups".into());
                }
                let inner = self.either()?;
                self.deep -= 1;
                if !self.take(')') {
                    return Err("A ) is missing".into());
                }
                return Ok(inner);
            }
            '[' => self.set()?,
            '\\' => match self.next() {
                Some('b') => Op::Edge(true),
                Some('B') => Op::Edge(false),
                Some(c) if class(c).is_some() => class(c).map(|(v, not)| Op::Set(v, not)).unwrap(),
                c => Op::Char(self.escaped(c)?),
            },
            '*' | '+' | '?' => return Err(format!("There is nothing before the {c} to repeat")),
            c => Op::Char(c),
        }))
    }

    fn escaped(&mut self, c: Option<char>) -> Result<char, String> {
        match c {
            None => Err("A \\ needs something after it".into()),
            Some('t') => Ok('\t'),
            Some(k @ ('x' | 'u')) => {
                let long = if k == 'x' { 2 } else { 4 };
                let hex: String = self.text.iter().skip(self.at).take(long).collect();
                self.at += long;
                Some(hex).filter(|h| h.len() == long).and_then(|h| u32::from_str_radix(&h, 16).ok()).and_then(char::from_u32).ok_or_else(|| format!("\\{k} needs {long} digits after it"))
            }
            Some(c) if c.is_alphanumeric() => Err(format!("\\{c} is not known")),
            Some(c) => Ok(c),
        }
    }

    fn set(&mut self) -> Result<Op, String> {
        let not = self.take('^');
        let mut v = vec![];
        let missing = || "A ] is missing".to_owned();
        let mut first = true;
        loop {
            let c = self.next().ok_or_else(missing)?;
            if c == ']' && !first {
                return Ok(Op::Set(v, not));
            }
            first = false;
            let from = if c == '\\' {
                let e = self.next();
                if let Some((ranges, others_)) = e.and_then(class) {
                    v.extend(if others_ { others(ranges) } else { ranges });
                    continue;
                }
                self.escaped(e)?
            } else {
                c
            };
            // A - at the end is only itself.
            if self.peek() == Some('-') && self.text.get(self.at + 1).is_some_and(|c| *c != ']') {
                self.at += 1;
                let c = self.next();
                let to = if c == Some('\\') {
                    let e = self.next();
                    self.escaped(e)?
                } else {
                    c.ok_or_else(missing)?
                };
                if to < from {
                    return Err(format!("{from}-{to} is the wrong way round"));
                }
                v.push((from, to));
            } else {
                v.push((from, from));
            }
        }
    }

    fn repeated(&mut self, mut node: Node) -> Result<Node, String> {
        loop {
            let (least, most) = match self.peek() {
                Some('*') => (0, None),
                Some('+') => (1, None),
                Some('?') => (0, Some(1)),
                Some('{') => match self.counts() {
                    Some(c) => c,
                    None => return Ok(node),
                },
                _ => return Ok(node),
            };
            self.at += 1;
            if most.is_some_and(|m| m < least) {
                return Err("The numbers in { } are the wrong way round".into());
            }
            node = Node::Repeat { of: Box::new(node), least, most, lazy: self.take('?') };
        }
    }

    /// `{2}`, `{2,}` or `{2,5}`, up to its last bracket. Any other { is only itself.
    fn counts(&mut self) -> Option<(usize, Option<usize>)> {
        let end = self.text[self.at..].iter().position(|c| *c == '}')? + self.at;
        let inner: String = self.text[self.at + 1..end].iter().collect();
        let (a, b) = inner.split_once(',').map_or((inner.as_str(), None), |(a, b)| (a, Some(b)));
        let least = a.parse().ok()?;
        let most = match b {
            None => Some(least),
            Some("") => None,
            Some(b) => Some(b.parse().ok()?),
        };
        self.at = end;
        Some((least, most))
    }
}

fn compile(n: &Node, out: &mut Vec<Op>) -> Result<(), String> {
    if out.len() > LONGEST {
        return Err("This repeats too much".into());
    }
    match n {
        Node::One(op) => out.push(op.clone()),
        Node::All(v) => {
            for n in v {
                compile(n, out)?;
            }
        }
        Node::Either(v) => {
            let mut ends = vec![];
            for (i, n) in v.iter().enumerate() {
                let split = out.len();
                if i + 1 < v.len() {
                    out.push(Op::Match);
                }
                compile(n, out)?;
                if i + 1 < v.len() {
                    ends.push(out.len());
                    out.push(Op::Match);
                    out[split] = Op::Split(split + 1, out.len());
                }
            }
            let end = out.len();
            for e in ends {
                out[e] = Op::Jump(end);
            }
        }
        Node::Repeat { of, least, most, lazy } => {
            let split = |a, b| if *lazy { Op::Split(b, a) } else { Op::Split(a, b) };
            for _ in 0..*least {
                let before = out.len();
                compile(of, out)?;
                // Nothing, however often.
                if out.len() == before {
                    break;
                }
            }
            if let Some(most) = most {
                let mut skips = vec![];
                for _ in *least..*most {
                    skips.push(out.len());
                    out.push(Op::Match);
                    compile(of, out)?;
                }
                let end = out.len();
                for s in skips {
                    out[s] = split(s + 1, end);
                }
            } else {
                let start = out.len();
                out.push(Op::Match);
                compile(of, out)?;
                out.push(Op::Jump(start));
                out[start] = split(start + 1, out.len());
            }
        }
    }
    Ok(())
}

/// Follows every way through the pattern at once, the preferred ones first.
struct Run<'a> {
    ops: &'a [Op],
    case: bool,
    /// The step in which each place in the pattern was last reached.
    seen: Vec<usize>,
    step: usize,
    now: Vec<(usize, usize)>,
    next: Vec<(usize, usize)>,
    todo: Vec<usize>,
}

impl<'a> Run<'a> {
    fn new(ops: &'a [Op], case: bool) -> Self {
        Self { ops, case, seen: vec![0; ops.len()], step: 0, now: vec![], next: vec![], todo: vec![] }
    }

    /// Adds a way, and all that can be reached from it without a letter.
    fn add(&mut self, op: usize, start: usize, text: &[char], at: usize) {
        self.todo.push(op);
        while let Some(op) = self.todo.pop() {
            if std::mem::replace(&mut self.seen[op], self.step) == self.step {
                continue;
            }
            let on = match &self.ops[op] {
                Op::Jump(to) => {
                    self.todo.push(*to);
                    continue;
                }
                Op::Split(a, b) => {
                    self.todo.extend([*b, *a]);
                    continue;
                }
                Op::Start => at == 0,
                Op::End => at == text.len(),
                Op::Edge(edge) => {
                    let word = |i: Option<usize>| i.and_then(|i| text.get(i)).is_some_and(|c| is_word(*c));
                    (word(at.checked_sub(1)) != word(Some(at))) == *edge
                }
                _ => {
                    self.next.push((op, start));
                    continue;
                }
            };
            if on {
                self.todo.push(op + 1);
            }
        }
    }

    fn fits(&self, op: usize, c: char) -> bool {
        match &self.ops[op] {
            Op::Char(x) => *x == c || (!self.case && fold(*x) == fold(c)),
            Op::Any => true,
            Op::Set(v, not) => {
                let has = |c: char| v.iter().any(|r| (r.0..=r.1).contains(&c));
                (has(c) || (!self.case && (has(fold(c)) || c.to_uppercase().next().is_some_and(has)))) != *not
            }
            _ => false,
        }
    }

    /// The first match from here on.
    fn find(&mut self, text: &[char], from: usize) -> Option<Range<usize>> {
        let mut best = None;
        self.next.clear();
        self.step += 1;
        for at in from..=text.len() {
            // What starts earlier goes first.
            if best.is_none() {
                self.add(0, at, text, at);
            }
            self.now.clear();
            std::mem::swap(&mut self.now, &mut self.next);
            self.step += 1;
            for i in 0..self.now.len() {
                let (op, start) = self.now[i];
                if matches!(self.ops[op], Op::Match) {
                    best = Some(start..at);
                    break;
                }
                if text.get(at).is_some_and(|c| self.fits(op, *c)) {
                    self.add(op + 1, start, text, at + 1);
                }
            }
            if best.is_some() && self.next.is_empty() {
                break;
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hits(p: &str, line: &str) -> Vec<String> {
        let c: Vec<char> = line.chars().collect();
        Pattern::new(p, true, false, true).unwrap_or_else(|e| panic!("{p}: {e}")).in_line(line).into_iter().map(|r| c[r].iter().collect()).collect()
    }

    #[test]
    fn text_with_and_without_case_and_words() {
        let at = |text: &str, case, words, line: &str| Pattern::new(text, case, words, false).unwrap().in_line(line);
        assert_eq!(at("two", false, false, "é Two two"), [2..5, 6..9]);
        assert_eq!(at("two", true, false, "é Two two"), [6..9]);
        assert_eq!(at("aa", false, false, "aaaaa"), [0..2, 2..4]);
        assert_eq!(at("get", false, true, "getter get _get get_ (GET)"), [7..10, 22..25]);
        assert_eq!(at("(a", false, true, "f(a) f(ab)"), [1..3]);
        assert_eq!(at("aa", false, true, "aaa aa"), [4..6]);
        assert!(at("", false, false, "abc").is_empty());
        // Its small form is two letters, which would move what follows.
        assert_eq!(at("x", false, false, "İİx"), [2..3]);
    }

    #[test]
    fn regular_expressions() {
        assert_eq!(hits(r"fn \w+\(", "pub fn open(a) fn b("), ["fn open(", "fn b("]);
        assert_eq!(hits("a|ab", "ab"), ["a"]);
        assert_eq!(hits("(a|ab)(c|bcd)", "abcd"), ["abcd"]);
        assert_eq!(hits("a+?", "aaa"), ["a", "a", "a"]);
        assert_eq!(hits("<.+>", "<a><b>"), ["<a><b>"]);
        assert_eq!(hits("<.+?>", "<a><b>"), ["<a>", "<b>"]);
        assert_eq!(hits("a{2,3}", "a aa aaaa"), ["aa", "aaa"]);
        assert_eq!(hits("x{2}y{1,}", "xxyyy xy"), ["xxyyy"]);
        assert_eq!(hits("if {", "if {"), ["if {"]);
        assert_eq!(hits("^a|a$", "aba"), ["a", "a"]);
        assert_eq!(hits("^a", "aa"), ["a"]);
        assert_eq!(hits(r"[^a-c\]]+", "abxy]z"), ["xy", "z"]);
        assert_eq!(hits(r"[]a-]+", "]a-b"), ["]a-"]);
        assert_eq!(hits(r"[\D]+", "12ab3"), ["ab"]);
        assert_eq!(hits(r"\bget\b", "get getter"), ["get"]);
        assert_eq!(hits(r"\x41\u0042\.", "AB. ABC"), ["AB."]);
        assert_eq!(hits("(a*)*b", "aab"), ["aab"]);
        assert_eq!(hits(r"\w+", "größe x"), ["größe", "x"]);
        assert!(hits("x*", "abc").is_empty());
        let any = |p: &str, l: &str| Pattern::new(p, false, false, true).unwrap().in_line(l).len();
        assert_eq!((any("[A-Z]+", "abc"), any("ABC", "abc"), any("[^a]", "A")), (1, 1, 0));
        // Whole words try the other ways as well.
        assert_eq!(Pattern::new("a|ab", false, true, true).unwrap().in_line("ab"), [0..2]);
    }

    #[test]
    fn mistakes_are_explained() {
        for p in ["(", ")", "a)", "[a", "*", "a|*", r"\", r"\q", "[z-a]", "a{3,1}", "(?=a)", "a{1000}{1000}", r"\x4", "[a-"] {
            assert!(Pattern::new(p, true, false, true).is_err(), "{p}");
        }
        assert!(Pattern::new(&"(".repeat(5000), true, false, true).is_err());
    }

    #[test]
    fn no_pattern_takes_forever() {
        let start = std::time::Instant::now();
        assert!(hits("(a+)+$", &("a".repeat(5000) + "b")).is_empty());
        assert!(hits("(a|a)*c", &"a".repeat(5000)).is_empty());
        assert!(start.elapsed().as_secs() < 20);
    }

    #[test]
    fn lines_are_counted() {
        let mut v = vec![];
        Pattern::new("B", false, false, false).unwrap().lines("a\r\nxb\r\n\nBb", |n, l, r| {
            v.push((n, l.to_owned(), r));
            true
        });
        assert_eq!(v, [(1, "xb".into(), vec![1..2]), (3, "Bb".into(), vec![0..1, 1..2])]);
    }
}
