//! Mistakes in JSON files, found without a language server. After one it goes
//! on as if that was put right, so that one mistake is not shown as many.

use crate::{
    app::App,
    doc::{Diag, Doc},
    intel::key,
    language, lsp,
    syntax::Lang,
};
use std::{
    ops::Range,
    path::Path,
    time::Duration,
};

/// How long to wait after the last key.
const PAUSE: Duration = Duration::from_millis(250);
/// Nobody reads more of them.
const MOST: usize = 100;

#[derive(Debug, PartialEq)]
struct Mistake {
    /// In characters.
    at: Range<usize>,
    warning: bool,
    message: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Next {
    /// After a colon, or at the start of the file.
    Value,
    /// After `[`, and after a comma in it.
    First,
    Item,
    /// After `{`, and after a comma in it.
    FirstName,
    Name,
    Colon,
    /// After a value.
    Comma,
    End,
}

/// Whether a file is JSON, and if so, whether its readers take comments and
/// commas before a closing bracket.
fn rules(path: &Path) -> Option<bool> {
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    if !name.ends_with(".json") {
        let l = language::of_file(path)?.1;
        return (l.like == Lang::Json && ["json", "jsonc"].contains(&l.id.as_str())).then(|| l.id == "jsonc");
    }
    let folder = path.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    Some(
        ["tsconfig", "jsconfig", "appsettings"].iter().any(|n| name.starts_with(n))
            || ["launchsettings.json", "global.json", "devcontainer.json", ".eslintrc.json"].contains(&name.as_str())
            || [".vscode", ".devcontainer"].contains(&folder.as_str()),
    )
}

struct Reader {
    s: Vec<char>,
    i: usize,
    loose: bool,
    found: Vec<Mistake>,
}

impl Reader {
    fn wrong(&mut self, at: Range<usize>, message: impl Into<String>) {
        self.found.push(Mistake { at, warning: false, message: message.into() });
    }

    fn line(&self, at: usize) -> usize {
        self.s[..at].iter().filter(|c| **c == '\n').count() + 1
    }

    /// Goes past spaces and comments. False: the rest is a comment.
    fn skip(&mut self) -> bool {
        loop {
            let start = self.i;
            match (self.s.get(start), self.s.get(start + 1)) {
                (Some(' ' | '\t' | '\n' | '\r'), _) => {
                    self.i += 1;
                    continue;
                }
                (Some('/'), Some('/')) => {
                    while self.s.get(self.i).is_some_and(|c| *c != '\n') {
                        self.i += 1;
                    }
                }
                (Some('/'), Some('*')) => match self.s[start + 2..].windows(2).position(|w| w == ['*', '/']) {
                    Some(n) => self.i = start + 2 + n + 2,
                    None => {
                        self.wrong(start..start + 2, "This comment is never closed");
                        return false;
                    }
                },
                _ => return true,
            }
            // Once is enough.
            if !self.loose && !self.found.iter().any(|m| m.warning) {
                self.found.push(Mistake { at: start..self.i, warning: true, message: "JSON has no comments, so some programs can't read this file".into() });
            }
        }
    }

    /// Goes past text in quotes. False: it isn't closed.
    fn text(&mut self) -> bool {
        let start = self.i;
        let quote = self.s[start];
        self.i += 1;
        while let Some(&c) = self.s.get(self.i).filter(|c| **c != '\n') {
            let at = self.i;
            self.i += 1;
            if c == quote {
                if quote == '\'' {
                    self.wrong(start..self.i, "Text needs double quotes");
                }
                return true;
            }
            if c == '\\' {
                match self.s.get(self.i) {
                    Some('"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't') => self.i += 1,
                    Some('u') => {
                        self.i += 1;
                        let hex = self.s[self.i..].iter().take(4).take_while(|c| c.is_ascii_hexdigit()).count();
                        self.i += hex;
                        if hex < 4 {
                            self.wrong(at..self.i, "\\u needs four digits after it, like \\u00e9");
                        }
                    }
                    None | Some('\n') => {}
                    Some(_) => {
                        self.i += 1;
                        self.wrong(at..self.i, "A backslash in text is written \\\\");
                    }
                }
            } else if c == '\t' {
                self.wrong(at..self.i, "A tab in text is written \\t");
            }
        }
        self.wrong(start..self.i, "This text has no closing quote");
        false
    }
}

/// `-1.5e3`, but not `01`, `.5`, `1.` or `+1`.
fn number(s: &str) -> bool {
    let s = s.strip_prefix('-').unwrap_or(s);
    let (s, power) = s.split_once(['e', 'E']).map_or((s, "0"), |(s, p)| (s, p.strip_prefix(['+', '-']).unwrap_or(p)));
    let (whole, part) = s.split_once('.').unwrap_or((s, "0"));
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    digits(whole) && digits(part) && digits(power) && (whole == "0" || !whole.starts_with('0'))
}

fn mistakes(text: &str, loose: bool) -> Vec<Mistake> {
    let mut r = Reader { s: text.chars().collect(), i: 0, loose, found: vec![] };
    let mut open: Vec<(char, usize)> = vec![];
    let mut next = Next::Value;
    // Where the part before ends, and the last comma.
    let (mut end, mut comma) = (0, 0);
    // The part before was wrong, so what follows from that isn't shown.
    let mut known = false;
    while r.found.len() < MOST {
        if !r.skip() {
            return r.found;
        }
        let at = r.i;
        let Some(&c) = r.s.get(at) else { break };
        let object = open.last().is_some_and(|o| o.0 == '{');
        if next == Next::End {
            r.wrong(at..at + 1, "The file should end before this");
            return r.found;
        }
        let before = std::mem::take(&mut known);
        match c {
            ',' => {
                r.i += 1;
                match next {
                    Next::Comma => {}
                    _ if before => {}
                    Next::Value | Next::Colon => r.wrong(at..at + 1, "A value is missing before this comma"),
                    _ => r.wrong(at..at + 1, "This comma is one too many"),
                }
                if !open.is_empty() {
                    next = if object { Next::Name } else { Next::Item };
                }
                comma = at;
            }
            ':' => {
                r.i += 1;
                if next != Next::Colon && !before {
                    r.wrong(at..at + 1, "This colon doesn't belong here");
                }
                if object {
                    next = Next::Value;
                }
            }
            '}' | ']' => {
                r.i += 1;
                let own = if c == '}' { '{' } else { '[' };
                let Some(n) = open.iter().rposition(|o| o.0 == own) else {
                    r.wrong(at..at + 1, format!("Nothing was opened that this {c} could close"));
                    known = true;
                    continue;
                };
                if n + 1 < open.len() {
                    let (left, from) = open[n + 1];
                    let line = r.line(from);
                    r.wrong(at..at + 1, format!("The {left} from line {line} has to be closed before this"));
                } else if !before {
                    match next {
                        Next::Name | Next::Item if !loose => r.wrong(comma..comma + 1, format!("There can't be a comma before {c}")),
                        Next::Value | Next::Colon => r.wrong(end..end, "A value is missing here"),
                        _ => {}
                    }
                }
                open.truncate(n);
                next = if open.is_empty() { Next::End } else { Next::Comma };
            }
            _ => {
                // The start of a name or a value. First what is missing before it.
                if next == Next::Comma {
                    if !before {
                        r.wrong(end..end, "A comma is missing here");
                    }
                    next = if object { Next::Name } else { Next::Item };
                } else if next == Next::Colon {
                    if !before {
                        r.wrong(end..end, "A colon is missing here");
                    }
                    (next, known) = (Next::Value, true);
                }
                let name = matches!(next, Next::FirstName | Next::Name);
                if c == '{' || c == '[' {
                    r.i += 1;
                    if name {
                        r.wrong(at..at + 1, "This needs a name in front, like \"name\":");
                    }
                    open.push((c, at));
                    next = if c == '{' { Next::FirstName } else { Next::First };
                    known = false;
                    end = r.i;
                    continue;
                }
                if c == '"' || c == '\'' {
                    known |= !r.text();
                } else {
                    while r.s.get(r.i).is_some_and(|c| c.is_alphanumeric() || "_$+-.".contains(*c)) {
                        r.i += 1;
                    }
                    if r.i == at {
                        r.i += 1;
                        r.wrong(at..at + 1, format!("{c} doesn't belong here"));
                        known = true;
                        continue;
                    }
                    let word: String = r.s[at..r.i].iter().collect();
                    if name {
                        r.wrong(at..r.i, "A name needs double quotes");
                    } else if c.is_ascii_digit() || "+-.".contains(c) {
                        if !number(&word) {
                            r.wrong(at..r.i, format!("{word} isn't a number in JSON"));
                        }
                    } else if !["true", "false", "null"].contains(&word.as_str()) {
                        let lower = word.to_lowercase();
                        let small = ["true", "false", "null"].contains(&lower.as_str());
                        r.wrong(at..r.i, if small { format!("This is written {lower}") } else { "Text needs double quotes".into() });
                    }
                }
                next = match name {
                    true => Next::Colon,
                    false if open.is_empty() => Next::End,
                    false => Next::Comma,
                };
            }
        }
        end = r.i;
    }
    if let Some((c, at)) = open.pop().filter(|_| r.found.len() < MOST) {
        r.wrong(at..at + 1, format!("This {c} is never closed"));
    }
    r.found
}

/// What is wrong with an open file, or None if it isn't looked at here.
fn check(d: &Doc) -> Option<Vec<Diag>> {
    let path = d.path.as_deref()?;
    let loose = rules(path)?;
    if lsp::helper(d).is_some() || d.rope.len_chars() > 1 << 20 {
        return None;
    }
    let found = mistakes(&d.rope.to_string(), loose);
    Some(
        found
            .into_iter()
            .map(|m| Diag { start: d.to_lsp(m.at.start), end: d.to_lsp(m.at.end), severity: if m.warning { 2 } else { 1 }, message: m.message, faded: false, unused: false, raw: crate::json::Json::Null })
            .collect(),
    )
}

impl App {
    /// Looks through the open file again after a short pause in typing.
    pub fn find_mistakes(&mut self) {
        let Some(d) = self.docs.iter_mut().find(|d| Some(d.id) == self.active) else { return };
        let now = d.path.clone().map(|p| (d.version, p));
        if d.checked == now {
            return;
        }
        // One that was just opened doesn't have to wait.
        if d.checked.is_some() && let Some(left) = PAUSE.checked_sub(self.last_edit.elapsed()).filter(|l| !l.is_zero()) {
            return self.ctx.request_repaint_after(left);
        }
        let old = std::mem::replace(&mut d.checked, now);
        let found = check(d);
        // Files of a language server only change here if they weren't before.
        if found.is_none() && !old.as_ref().is_some_and(|o| rules(&o.1).is_some()) {
            return;
        }
        if lsp::helper(d).is_some() {
            return;
        }
        if let Some((_, path)) = old {
            self.intel.diags.remove(&key(&path));
        }
        d.diags = found.unwrap_or_default();
        if let Some(path) = d.path.as_deref().filter(|_| !d.diags.is_empty()) {
            self.intel.diags.insert(key(path), d.diags.clone());
        }
    }

    /// Those of a file that closes go with it, as what was typed may not have
    /// been saved.
    pub fn forget_mistakes(&mut self, d: &Doc) {
        if let Some(path) = d.path.as_deref().filter(|p| rules(p).is_some() && lsp::helper(d).is_none()) {
            self.intel.diags.remove(&key(path));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each mistake as what is underlined, or what is before it if nothing is.
    fn found(s: &str, loose: bool) -> Vec<(String, String)> {
        let c: Vec<char> = s.chars().collect();
        let text = |r: Range<usize>| if r.is_empty() { format!("{}|", c[r.start - 1]) } else { c[r].iter().collect() };
        mistakes(s, loose).into_iter().map(|m| (text(m.at), m.message)).collect()
    }

    #[test]
    fn good_files_have_none() {
        for s in ["", " \n", "{}", "[]", "3", "\"a\"", "[1, -0.5, 1e9, 2E-3, 0, true, null, {}, []]", r#"{"a": {"b": ["é🙂 \" \\ \u00e9 //", ""]}, "c": false}"#] {
            assert_eq!(found(s, false), [], "{s}");
        }
        for (_, text, _) in crate::plugins::BUILT_IN {
            assert_eq!(found(text, false), []);
        }
        assert_eq!(found("// one\n{\"a\": [1, 2,], /* two */ \"b\": 1,}\n// three", true), []);
        assert_eq!(found("\u{0}", false).len(), 1);
    }

    #[test]
    fn one_mistake_is_shown_once() {
        let all = [
            ("{\n\"a\": 1\n\"b\": 2}", "1|", "A comma is missing here"),
            ("[1 2]", "1|", "A comma is missing here"),
            ("[{} {}]", "}|", "A comma is missing here"),
            ("{\"a\": 1,}", ",", "There can't be a comma before }"),
            ("[1,\n]", ",", "There can't be a comma before ]"),
            ("[1,, 2]", ",", "This comma is one too many"),
            ("{\"a\" 1}", "\"|", "A colon is missing here"),
            ("{\"a\": }", ":|", "A value is missing here"),
            ("{\"a\"}", "\"|", "A value is missing here"),
            ("{\"a\": , \"b\": 1}", ",", "A value is missing before this comma"),
            ("{a: 1}", "a", "A name needs double quotes"),
            ("{\"a\": b}", "b", "Text needs double quotes"),
            ("{\"a\": True}", "True", "This is written true"),
            ("{'a': 1}", "'a'", "Text needs double quotes"),
            ("{\"a\": \"b,\n\"c\": 1}", "\"b,", "This text has no closing quote"),
            ("{\"a: 1,\n\"c\": 1}", "\"a: 1,", "This text has no closing quote"),
            ("{\"a\": \"C:\\Games\"}", "\\G", "A backslash in text is written \\\\"),
            ("[01]", "01", "01 isn't a number in JSON"),
            ("{\"a\": {\"b\": 1}", "{", "This { is never closed"),
            ("{\"a\": [1, 2}", "}", "The [ from line 1 has to be closed before this"),
            ("{\"a\": 1]}", "]", "Nothing was opened that this ] could close"),
            ("{}}", "}", "The file should end before this"),
            ("{} // x", "// x", "JSON has no comments, so some programs can't read this file"),
            ("{} /* x", "/*", "This comment is never closed"),
        ];
        for (s, at, message) in all {
            assert_eq!(found(s, false), [(at.to_owned(), message.to_owned())], "{s}");
        }
    }

    #[test]
    fn anything_can_be_read() {
        let bits = ["{", "}", "[", "]", ",", ":", "\"", "'", "\\", "\\u", "//", "/*", "*/", "\n", " ", "a", "1", "é", "🙂", "-", "true", "\"a\""];
        let mut seed = 7u64;
        let mut r = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        for _ in 0..20000 {
            let s: String = (0..r(14)).map(|_| bits[r(bits.len())]).collect();
            let n = s.chars().count();
            assert!(mistakes(&s, r(2) == 0).iter().all(|m| m.at.start <= m.at.end && m.at.end <= n), "{s:?}");
        }
        assert!(mistakes(&"[".repeat(200_000), false).len() == 1);
        assert!(mistakes(&"[1 ".repeat(1000), false).len() <= MOST + 1);
    }

    #[test]
    fn which_files() {
        for (file, want) in [("a.json", Some(false)), ("Hero.uproject", Some(false)), ("Tools.uplugin", Some(false)), ("tsconfig.app.json", Some(true)), ("appsettings.Development.json", Some(true)), (".vscode/settings.json", Some(true)), ("a.js", None), ("a.ts", None), ("a.rs", None)] {
            assert_eq!(rules(Path::new(file)), want, "{file}");
        }
    }

    #[test]
    fn places_are_as_servers_say_them() {
        let mut d = Doc::scratch(1, "a", "{\"🙂\": 1\n\"b\": x}", Lang::Json);
        d.path = Some("a.uplugin".into());
        let v = check(&d).unwrap();
        assert_eq!(v.iter().map(|x| (x.start, x.end)).collect::<Vec<_>>(), [((0, 8), (0, 8)), ((1, 5), (1, 6))]);
    }
}
