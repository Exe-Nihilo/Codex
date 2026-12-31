//! Tidies up the layout of code with the language servers.

use crate::{
    app::App,
    doc::Doc,
    json::Json,
    language::Reader,
    lsp::{self, Want},
    project,
    syntax::Lang,
};
use std::{
    fs, io,
    ops::Range,
    path::{Path, PathBuf},
    time::Instant,
};

/// How Epic writes C++, for projects that don't say how they want it.
const UNREAL: &str = include_str!("../plugins/unreal/clang-format.yaml");

/// Whether a file's own folder or one around it says how to format C++.
fn has_style(file: &Path) -> bool {
    file.ancestors().skip(1).any(|d| [".clang-format", "_clang-format"].iter().any(|n| d.join(n).is_file()))
}

/// Without such a file clangd would use LLVM's own style, with two spaces. So it
/// gets a copy of the text in a folder of ours that has one.
pub fn stand_in(dir: &Path, file: &Path, unit: &str) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let (tabs, width) = if unit == "\t" { ("ForContinuationAndIndentation", 4) } else { ("Never", unit.len()) };
    let style = UNREAL.replace("{tabs}", tabs).replace("{width}", &width.to_string());
    let at = dir.join(".clang-format");
    if fs::read_to_string(&at).ok().as_deref() != Some(&style) {
        fs::write(&at, style)?;
    }
    Ok(dir.join(file.file_name().unwrap_or_default()))
}

type Edit = (Range<usize>, String);

/// Leaves out what would join lines or split them, except to give a brace its
/// own line: someone put those breaks there, and the style is only a guess.
fn gentle(d: &Doc, edits: Vec<Edit>, unit: &str) -> Vec<Edit> {
    let keep = |(r, new): Edit| {
        let old = d.rope.slice(r.clone()).to_string();
        match (old.contains('\n'), new.contains('\n')) {
            (true, false) => {
                // The line stays, but not with spaces among tabs.
                let (breaks, indent) = old.rsplit_once('\n')?;
                let wide: usize = indent.chars().map(|c| if c == '\t' { 4 } else { 1 }).sum();
                let indent = if unit == "\t" { "\t".repeat(wide / 4) + &" ".repeat(wide % 4) } else { indent.to_owned() };
                Some((r, format!("{}\n{indent}", breaks.trim_end_matches([' ', '\t']))))
            }
            (false, true) => {
                let line = d.line_of(r.start);
                let rest = d.rope.slice(r.end..d.line_end(line)).to_string();
                let code = rest.split("//").next().unwrap_or("").trim();
                let before = d.rope.slice(d.rope.line_to_char(line)..r.start).to_string();
                let after_block = before.trim_end().ends_with('}') && ["else", "catch", "while"].iter().any(|w| code.starts_with(w));
                (code == "{" || after_block).then_some((r, new))
            }
            _ => Some((r, new)),
        }
    };
    edits.into_iter().filter_map(keep).collect()
}

/// clangd indents what it writes with four spaces if a project doesn't say how.
/// This makes them what the file has.
fn indented(at: usize, new: &str, unit: &str) -> String {
    let line = |(n, l): (usize, &str)| {
        let spaces = l.len() - l.trim_start_matches(' ').len();
        // Only from the start of a line.
        if n == 0 && at > 0 { l.to_owned() } else { unit.repeat(spaces / 4) + &" ".repeat(spaces % 4) + &l[spaces..] }
    };
    new.split('\n').enumerate().map(line).collect::<Vec<_>>().join("\n")
}

/// `int &a` as `int& a`. What multiplies has a space on both sides, so it stays.
fn left(text: &str) -> String {
    let c: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let word = |c: char| c.is_alphanumeric() || c == '_';
    for (i, x) in c.iter().enumerate() {
        let sign = |n: usize| c.get(n).is_some_and(|c| "&*".contains(*c));
        if *x == ' ' && sign(i + 1) {
            let end = (i + 1..c.len()).find(|n| !sign(*n)).unwrap_or(c.len());
            let last: String = out.chars().rev().take_while(|c| word(*c)).collect::<Vec<_>>().into_iter().rev().collect();
            let line = out.rsplit('\n').next().unwrap_or("");
            let kind = (!last.is_empty() || out.ends_with('>')) && !["return", "case", "delete", "throw", "else", "and", "or", "not", "co_return", "co_await", "co_yield"].contains(&last.as_str());
            if kind && c.get(end).is_some_and(|c| word(*c)) && !line.contains(['"', '\'']) && !line.contains("//") {
                continue;
            }
        }
        // The space that was before goes behind.
        let gone = i > 0 && "&*".contains(*x) && {
            let start = (0..i).rev().find(|n| !sign(*n)).unwrap_or(0);
            c[start] == ' ' && !out.trim_end_matches(['&', '*']).ends_with(' ') && !sign(i + 1)
        };
        out.push(*x);
        if gone {
            out.push(' ');
        }
    }
    out
}

/// Whether most of a file has its `&` and `*` at the types.
fn at_types(d: &Doc) -> bool {
    let c: Vec<char> = d.rope.chars().collect();
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '>';
    let count = |a: usize| c.windows(4).filter(|w| word(w[0]) && "&*".contains(w[1 + a]) && w[2 - a] == ' ' && word(w[3])).count();
    count(0) >= count(1)
}

/// Where something at `at` is after these edits, which don't overlap.
fn moved(at: usize, edits: &[Edit]) -> usize {
    let mut to = at as isize;
    for (r, t) in edits {
        let new = t.chars().count();
        if r.end <= at {
            to += new as isize - r.len() as isize;
        } else if r.start < at {
            to -= (at - r.start).saturating_sub(new) as isize;
        }
    }
    to.max(0) as usize
}

/// Returns how many places changed. The cursor stays where it was in the code.
/// `guess`: the indentation, if nobody said how this code should look.
pub fn apply(d: &mut Doc, j: &Json, guess: Option<&str>) -> usize {
    let plain = |t: String| t.replace("\r\n", "\n");
    let edits: Vec<_> = lsp::text_edits(j).into_iter().map(|(a, b, t)| (d.from_lsp(a)..d.from_lsp(b), plain(t))).collect();
    let edits = if let Some(unit) = guess { gentle(d, edits, unit) } else { edits };
    let edits: Vec<_> = edits.into_iter().filter(|(r, t)| d.rope.slice(r.clone()) != t.as_str()).collect();
    let (n, at) = (edits.len(), moved(d.cursor, &edits));
    d.replace_many(edits);
    if n > 0 {
        d.set_cursor(at, false);
    }
    n
}

impl App {
    /// Fits what clangd wrote to the files it is for.
    pub fn fit(&self, files: &mut [lsp::FileEdit]) {
        for f in files {
            let cpp = Lang::of(&f.path) == Lang::Cpp && !has_style(&f.path);
            let Some((unit, types, old)) = cpp.then(|| self.text_of(&f.path, |d| {
                let old: Vec<String> = f.edits.iter().map(|e| d.rope.slice(d.from_lsp(e.0)..d.from_lsp(e.1)).to_string()).collect();
                (d.indent_unit(), at_types(d), old)
            })).flatten() else { continue };
            // It also lays out the code around what it writes. That stays.
            let all: Vec<_> = f.edits.iter().map(|e| (e.0, e.1)).collect();
            let mut n = 0;
            f.edits.retain(|(from, to, new)| {
                n += 1;
                let touches = all.iter().enumerate().any(|(i, o)| i != n - 1 && (o.1 == *from || o.0 == *to));
                touches || !new.trim().is_empty() || !old[n - 1].trim().is_empty()
            });
            for (from, _, new) in &mut f.edits {
                *new = indented(from.1, new, &unit);
                if types {
                    *new = left(new);
                }
            }
        }
    }

    /// All of the open file, or only what is selected.
    pub fn format(&mut self, selected: bool) {
        self.focus_editor = true;
        let unreal = self.project.reader() == Some(Reader::Unreal);
        let Some(d) = self.docs.iter().find(|d| Some(d.id) == self.active).filter(|d| d.readonly.is_none()) else { return };
        let Some(path) = d.path.clone() else { return self.say("Save the file first, so that its language is known") };
        let Some(s) = lsp::helper(d).and_then(|k| self.intel.servers.get_mut(&k)).filter(|s| s.ready) else {
            return self.say("Formatting needs the language server of this file, which isn't running (yet)");
        };
        let range = selected.then(|| d.selection()).filter(|r| !r.is_empty());
        if !s.can(if range.is_some() { "documentRangeFormattingProvider" } else { "documentFormattingProvider" }) {
            return self.say(if range.is_some() { "This language server only formats whole files" } else { "This language server doesn't format code" });
        }
        let unit = if unreal { "\t".into() } else { d.indent_unit() };
        let mut stand = None;
        if d.lang == Lang::Cpp && !has_style(&path) {
            let dir = project::cache(self.root.as_deref().unwrap_or(Path::new("files"))).join("format");
            match stand_in(&dir, &path, &unit) {
                Ok(p) => stand = Some(p),
                Err(e) => return self.error(format!("Can't write how to format C++: {e}")),
            }
        }
        let guess = stand.is_some().then(|| unit.clone());
        s.format(d, stand.as_deref(), range, &unit, Want::Format { doc: d.id, version: d.version, guess });
    }

    pub fn formatted(&mut self, doc: u64, version: i32, guess: Option<String>, j: &Json) {
        let Some(d) = self.docs.iter_mut().find(|d| d.id == doc) else { return };
        if d.version != version {
            return self.say("The file changed meanwhile, so it wasn't formatted. Try again");
        }
        match apply(d, j, guess.as_deref()) {
            0 => self.say("Already formatted"),
            n => {
                self.last_edit = Instant::now();
                self.say(format!("Formatted {n} places"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatting_keeps_the_place_and_is_one_step_to_undo() {
        let text = "int  a;\nif(x){\ny( 1 );\n}\n";
        let mut d = Doc::scratch(1, "t", text, Lang::Cpp);
        d.set_cursor(text.find("1 )").unwrap(), false);
        let edit = |l: usize, a: usize, b: usize, t: &str| format!(r#"{{"range":{{"start":{{"line":{l},"character":{a}}},"end":{{"line":{l},"character":{b}}}}},"newText":"{t}"}}"#);
        // The last one changes nothing.
        let all = [edit(0, 3, 5, " "), edit(1, 2, 2, " "), edit(1, 5, 5, r"\r\n"), edit(2, 0, 0, r"\t"), edit(2, 2, 3, ""), edit(2, 4, 5, ""), edit(2, 1, 2, "(")].join(",");
        assert_eq!(apply(&mut d, &Json::parse(&format!("[{all}]")).unwrap(), None), 6);
        assert_eq!(d.rope.to_string(), "int a;\nif (x)\n{\n\ty(1);\n}\n");
        assert_eq!(d.rope.slice(d.cursor..).to_string(), "1);\n}\n");
        d.undo();
        assert_eq!(d.rope.to_string(), text);
        assert_eq!(apply(&mut d, &Json::Null, None), 0);
    }

    #[test]
    fn lines_stay_as_someone_broke_them() {
        let text = "if (a) { return; }\nif (b\n        && c) {\n} else {\n}\nint x;\n\n\n\nint y;\n";
        let d = Doc::scratch(1, "t", text, Lang::Cpp);
        let at = |s: &str| text.find(s).unwrap();
        let edits = vec![
            (at(" { return")..at("{ return"), "\n".to_owned()),
            (at("\n        &&")..at("&& c"), " ".into()),
            (at(" {\n}")..at("{\n}"), "\n".into()),
            (at(" else")..at("else"), "\n".into()),
            (at("\n\n\n\nint y")..at("int y"), "\n\n".into()),
        ];
        let kept = gentle(&d, edits.clone(), "\t");
        assert_eq!(kept[0], (edits[1].0.clone(), "\n\t\t".into()));
        assert_eq!(kept[1..], edits[2..]);
    }

    #[test]
    fn what_clangd_writes_gets_the_indentation_of_the_file() {
        assert_eq!(indented(9, "    a\n    b;\n      c\n", "\t"), "    a\n\tb;\n\t  c\n");
        assert_eq!(indented(0, "        a", "\t"), "\t\ta");
        assert_eq!(indented(0, "    a", "    "), "    a");
    }

    #[test]
    fn references_stand_at_their_types() {
        assert_eq!(left("void F(float &A, const V *B, T<int> &&C) { return *this; }"), "void F(float& A, const V* B, T<int>&& C) { return *this; }");
        for same in ["a * b && c & d;", "F(&a, *b);", "x = \"a &b\";", "// a *b", "int& a; int* b;", "case &x:", "a = *b;"] {
            assert_eq!(left(same), same);
        }
        assert!(at_types(&Doc::scratch(1, "t", "int& a; int* b; c * d;", Lang::Cpp)) && !at_types(&Doc::scratch(1, "t", "int &a; int *b; T& c;", Lang::Cpp)));
    }

    #[test]
    fn a_place_inside_of_what_goes_moves_to_its_start() {
        assert_eq!(moved(5, &[(2..8, String::new())]), 2);
        assert_eq!(moved(5, &[(2..8, "ab".into())]), 4);
        assert_eq!(moved(5, &[(0..1, "abc".into()), (6..7, String::new())]), 7);
    }
}
