//! Quick actions, the menu of the code, and includes or usings nothing needs.

use crate::{
    app::{App, Cmd, MENUS},
    doc::Doc,
    json::Json,
    lsp::{self, Want},
    syntax::Lang,
};
use eframe::egui::{self, Event, Ui, ViewportCommand};
use std::ops::Range;

/// Whether a list opens once it is known what can be done, and of what.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Show {
    No,
    All,
    /// Only what makes the code different without changing what it does.
    Refactor,
}

/// What a language server offers for a place in a file.
pub struct Actions {
    doc: u64,
    version: i32,
    /// None: it is still looking.
    list: Option<Vec<Json>>,
}

fn title(a: &Json) -> String {
    let text = a.get("title").str().unwrap_or("");
    let mut c = text.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// How a language calls them.
fn imports(lang: Lang) -> &'static str {
    match lang {
        Lang::Cpp => "includes",
        Lang::CSharp | Lang::Razor => "usings",
        _ => "imports",
    }
}

/// The lines of includes or usings that nothing needs, each with its line break.
/// One that shares its line with something in use is left out.
pub fn unused(d: &Doc) -> Vec<Range<usize>> {
    let mut lines = std::collections::BTreeSet::new();
    for x in d.diags.iter().filter(|x| x.unused) {
        let last = if x.end.1 == 0 && x.end.0 > x.start.0 { x.end.0 - 1 } else { x.end.0 };
        for l in x.start.0..=last.min(d.rope.len_lines() - 1) {
            let (text, start) = (d.line_text(l), d.rope.line_to_char(l));
            let from = if l == x.start.0 { d.from_lsp(x.start) - start } else { 0 };
            let to = if l == x.end.0 { d.from_lsp(x.end) - start } else { text.chars().count() };
            let before: String = text.chars().take(from).collect();
            let after: String = text.chars().skip(to).collect();
            let (before, after) = (before.trim(), after.trim().trim_start_matches(';').trim_start());
            let is = ["#include", "#import", "using ", "global using ", "@using ", "use "].iter().any(|s| text.trim_start().starts_with(s));
            if is && to > from && (before.is_empty() || before == "use") && (after.is_empty() || after.starts_with("//")) {
                lines.insert(l);
            }
        }
    }
    let end = |l: usize| if l + 1 < d.rope.len_lines() { d.rope.line_to_char(l + 1) } else { d.rope.len_chars() };
    lines.into_iter().map(|l| d.rope.line_to_char(l)..end(l)).collect()
}

/// Takes them out as one step to undo. The cursor stays where it was in the text.
fn remove_unused(d: &mut Doc) -> usize {
    let all = unused(d);
    let gone: usize = all.iter().map(|r| r.end.min(d.cursor).saturating_sub(r.start)).sum();
    let at = d.cursor - gone;
    let n = all.len();
    d.replace_many(all.into_iter().map(|r| (r, String::new())).collect());
    d.set_cursor(at, false);
    d.reveal = false;
    n
}

impl App {
    /// Asks what can be done where the cursor is, and lists it once it's known.
    pub fn ask_actions(&mut self, show: Show) {
        let Some(d) = self.docs.iter().find(|d| Some(d.id) == self.active) else { return };
        let (doc, version, s) = (d.id, d.version, d.selection());
        let server = lsp::helper(d).and_then(|k| self.intel.servers.get_mut(&k)).filter(|s| s.ready && d.readonly.is_none());
        let list = match server {
            Some(server) => {
                let lines = d.line_of(s.start)..=d.line_of(s.end);
                let near = d.diags.iter().filter(|x| x.start.0 <= *lines.end() && x.end.0 >= *lines.start()).map(|x| x.raw.clone()).collect();
                server.actions(d, s, near, Want::Actions { doc, version, show });
                None
            }
            None => Some(vec![]),
        };
        let known = list.is_some();
        self.intel.actions = Some(Actions { doc, version, list });
        if show != Show::No && known {
            self.list_actions(show);
        }
    }

    pub fn got_actions(&mut self, doc: u64, version: i32, show: Show, r: &Json) {
        let Some(a) = self.intel.actions.as_mut().filter(|a| (a.doc, a.version) == (doc, version)) else { return };
        a.list = Some(r.arr().iter().filter(|a| a.get("disabled").is_null() && a.get("title").str().is_some()).cloned().collect());
        if show != Show::No && self.active == Some(doc) {
            self.list_actions(show);
        }
    }

    /// Everything to choose from, and whether more may come.
    fn actions(&self) -> (Vec<(String, Cmd)>, bool) {
        let Some(d) = self.docs.iter().find(|d| Some(d.id) == self.active) else { return (vec![], false) };
        let mut v = vec![];
        let n = if d.readonly.is_none() { unused(d).len() } else { 0 };
        if n > 0 {
            v.push((format!("Remove unused {} ({n})", imports(d.lang)), Cmd::RemoveUnused));
        }
        let Some(a) = self.intel.actions.as_ref().filter(|a| (a.doc, a.version) == (d.id, d.version)) else { return (v, false) };
        // Servers have the same for all of a file.
        let ours = |t: &str| n > 0 && ["remove all unused includes", "remove unnecessary usings"].contains(&t.to_lowercase().as_str());
        v.extend(a.list.iter().flatten().enumerate().map(|(i, a)| (title(a), Cmd::Act(i))).filter(|a| !ours(&a.0)));
        (v, a.list.is_none())
    }

    /// What the servers and Codex itself have to reshape code.
    fn list_refactorings(&mut self) {
        let Some(d) = self.docs.iter().find(|d| Some(d.id) == self.active).filter(|d| d.readonly.is_none()) else { return };
        let served = lsp::helper(d).and_then(|k| self.intel.servers.get(&k)).is_some_and(|s| s.ready);
        let mut v = vec![];
        if served && !d.word_at(d.cursor).is_empty() && d.selection().is_empty() {
            v.push(("Rename…".to_owned(), self.keys_of("Rename symbol", "F2"), Cmd::Rename));
        }
        if served && d.lang == Lang::Cpp {
            v.push(("Change signature…".to_owned(), self.keys_of("Change signature", ""), Cmd::Signature));
        }
        // Some servers don't say what kind theirs are.
        let fits = |a: &Json| a.get("kind").str().is_none_or(|k| k.starts_with("refactor"));
        let list = self.intel.actions.as_ref().and_then(|a| a.list.as_ref());
        v.extend(list.into_iter().flatten().enumerate().filter(|a| fits(a.1)).map(|(i, a)| (title(a), String::new(), Cmd::Act(i))));
        if v.is_empty() {
            return self.say("Nothing to refactor here. Select code to move it into a function or a variable");
        }
        self.open_palette("Refactor", v);
    }

    fn list_actions(&mut self, show: Show) {
        if show == Show::Refactor {
            return self.list_refactorings();
        }
        let (v, _) = self.actions();
        if v.is_empty() {
            return self.say("No quick actions here");
        }
        self.open_palette("Quick actions", v.into_iter().map(|(name, c)| (name, String::new(), c)).collect());
    }

    pub fn remove_unused(&mut self) {
        let Some(d) = self.doc().filter(|d| d.readonly.is_none()) else { return };
        let what = imports(d.lang);
        match remove_unused(d) {
            0 => self.say(format!("No unused {what} are known in this file")),
            n => {
                self.last_edit = std::time::Instant::now();
                self.say(format!("Removed {n} unused {what}. Undo brings them back"));
            }
        }
        self.focus_editor = true;
    }

    /// Does what was chosen.
    pub fn act(&mut self, n: usize) {
        self.focus_editor = true;
        let Some(d) = self.docs.iter().find(|d| Some(d.id) == self.active) else { return };
        let (doc, version) = (d.id, d.version);
        let Some(a) = self.intel.actions.as_ref().filter(|a| (a.doc, a.version) == (doc, version)).and_then(|a| a.list.as_ref()?.get(n).cloned()) else {
            return self.say("The file has changed since. Open the quick actions again");
        };
        self.intel.extracting = title(&a).starts_with("Extract");
        if a.get("edit").is_null() && a.get("command").is_null() {
            // Some servers only work out the edit for the one chosen.
            if let Some(s) = lsp::helper(d).and_then(|k| self.intel.servers.get_mut(&k)) {
                s.resolve(a, Want::Resolve { doc, version });
            }
            return;
        }
        self.finish_action(&a);
    }

    pub fn resolved(&mut self, doc: u64, version: i32, a: &Json) {
        if !self.docs.iter().any(|d| (d.id, d.version) == (doc, version)) {
            return self.say("The file has changed since. Open the quick actions again");
        }
        if a.get("edit").is_null() && a.get("command").is_null() {
            return self.say("There is nothing to change");
        }
        self.finish_action(a);
    }

    fn finish_action(&mut self, a: &Json) {
        self.apply_edit(a.get("edit"));
        // A command alone, or one that comes after the edit.
        let c = if a.get("command").str().is_some() { a } else { a.get("command") };
        if let Some(name) = c.get("command").str()
            && let Some(d) = self.docs.iter().find(|d| Some(d.id) == self.active)
            && let Some(s) = lsp::helper(d).and_then(|k| self.intel.servers.get_mut(&k))
        {
            s.sync(d);
            s.execute(name, c.get("arguments").clone());
        }
    }

    /// Edits from a server, left unsaved so they can be reviewed and undone.
    pub fn apply_edit(&mut self, edit: &Json) {
        let mut files = lsp::workspace_edit(edit);
        self.fit(&mut files);
        if files.is_empty() {
            return;
        }
        // What was made has a stand-in for a name so far. If nothing had that name
        // before, all that have it now are it.
        let made = std::mem::take(&mut self.intel.extracting).then(|| files.iter().find_map(|f| Some((f.path.clone(), f.edits.iter().find_map(|e| crate::refactor::placeholder(&e.2))?)))).flatten();
        self.intel.made = made.as_ref().and_then(|(_, name)| {
            let new = files.iter().all(|f| self.text_of(&f.path, |d| crate::refactor::find_word(d, name).is_none()) == Some(true));
            new.then(|| (name.to_string(), files.iter().map(|f| f.path.clone()).collect()))
        });
        let (count, failed) = self.edit_files(&files);
        if let Some((path, name)) = made
            && let Some(d) = self.doc().filter(|d| d.path.as_deref().is_some_and(|p| crate::app::same(p, &path)))
            && let Some(at) = crate::refactor::find_word(d, name)
        {
            d.set_cursor(at, false);
            (self.intel.rename, self.intel.renaming) = (Some(name.into()), None);
        }
        if failed > 0 {
            self.error(format!("{failed} files could not be opened, so the change is incomplete. Undo it or fix those by hand."));
        } else if files.len() > 1 {
            self.say(format!("Changed {count} places across {} files. Review, then Save all.", files.len()));
        }
        self.last_edit = std::time::Instant::now();
        self.focus_editor = true;
    }

    /// One of the commands of the main menu, under a name that fits here.
    fn command(&mut self, ui: &mut Ui, text: &str, name: &str, on: bool) {
        let Some((_, keys, cmd)) = MENUS.iter().flat_map(|m| m.1).find(|e| e.0 == name) else { return };
        if ui.add_enabled(on, egui::Button::new(text).shortcut_text(self.keys_of(name, keys))).clicked() {
            self.focus_editor = true;
            self.run(cmd.clone());
            ui.close();
        }
    }

    /// A right click on the code.
    pub fn code_menu(&mut self, ui: &mut Ui) {
        ui.set_min_width(290.0);
        let Some(d) = self.docs.iter().find(|d| Some(d.id) == self.active) else { return };
        let (lang, id, line, writable, points, foldable) = (d.lang, d.id, d.line_of(d.cursor), d.readonly.is_none(), d.gutter.on, d.foldable);
        let served = lsp::helper(d).and_then(|k| self.intel.servers.get(&k)).is_some_and(|s| s.ready);
        ui.menu_button("Quick actions", |ui| {
            ui.set_min_width(260.0);
            let (list, more) = self.actions();
            if more || list.is_empty() {
                ui.add_enabled(false, egui::Button::new(if more { "Looking for more…" } else { "Nothing to do here" }));
            }
            egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                for (name, cmd) in list {
                    if ui.button(name).clicked() {
                        self.run(cmd);
                        ui.close();
                    }
                }
            });
        });
        ui.separator();
        self.command(ui, "Go to definition", "Definition", served);
        self.command(ui, "Find usages", "Usages", served);
        self.command(ui, "Rename…", "Rename symbol", served && writable);
        self.command(ui, "Refactor this…", "Refactor this…", served && writable);
        self.command(ui, "Format file", "Format file", served && writable);
        if lang == Lang::Cpp {
            self.command(ui, "Go to header or source", "Header or source", served);
        }
        ui.separator();
        for (text, keys, on) in [("Cut", "Ctrl+X", writable), ("Copy", "Ctrl+C", true), ("Paste", "Ctrl+V", writable)] {
            if ui.add_enabled(on, egui::Button::new(text).shortcut_text(keys)).clicked() {
                self.focus_editor = true;
                match text {
                    "Cut" => self.later(Event::Cut),
                    "Copy" => self.later(Event::Copy),
                    _ => ui.ctx().send_viewport_cmd(ViewportCommand::RequestPaste),
                }
                ui.close();
            }
        }
        if ui.add_enabled(writable, egui::Button::new("Comment or uncomment").shortcut_text("Ctrl+/")).clicked() {
            if let Some(d) = self.docs.iter_mut().find(|d| d.id == id) {
                d.toggle_comment();
            }
            self.last_edit = std::time::Instant::now();
            self.focus_editor = true;
            ui.close();
        }
        ui.separator();
        if foldable {
            ui.menu_button("Collapse and expand", |ui| {
                ui.set_min_width(300.0);
                for name in ["Collapse", "Expand", "Collapse all methods", "Collapse all regions", "Expand all"] {
                    self.command(ui, name, name, true);
                }
            });
        }
        if points && ui.add(egui::Button::new("Breakpoint on this line").shortcut_text(self.keys_of("Breakpoint", "F9"))).clicked() {
            self.toggle_point(line);
            ui.close();
        }
        if points {
            self.command(ui, "Breakpoint condition…", "Breakpoint condition…", true);
        }
        self.command(ui, "Find in project", "Find in project", true);
        self.command(ui, "Show this file in the solution", "Show this file in the solution", true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(lang: Lang, text: &str, code: &str, at: &[((usize, usize), (usize, usize))]) -> Doc {
        let mut d = Doc::scratch(1, "t", text, lang);
        let point = |p: (usize, usize)| lsp::position(p);
        let all = at.iter().map(|(a, b)| crate::json::obj([("range", crate::json::obj([("start", point(*a)), ("end", point(*b))])), ("severity", 2.into()), ("code", code.into()), ("message", "x".into())])).collect();
        d.diags = lsp::diags(&crate::json::obj([("diagnostics", Json::Arr(all))]));
        d
    }

    #[test]
    fn unused_includes_go_and_undo_brings_them_back() {
        let text = "#pragma once\n#include \"A.h\"\n#include \"B.h\" // why\n#include \"C.h\"\nint a;\n";
        let mut d = with(Lang::Cpp, text, "unused-includes", &[((1, 0), (1, 14)), ((2, 0), (2, 14))]);
        assert!(d.diags.iter().all(|x| x.unused && x.faded && x.severity == 4));
        d.set_cursor(text.find("int").unwrap() + 2, false);
        assert_eq!(remove_unused(&mut d), 2);
        assert_eq!(d.rope.to_string(), "#pragma once\n#include \"C.h\"\nint a;\n");
        assert_eq!(d.rope.slice(..d.cursor).to_string(), "#pragma once\n#include \"C.h\"\nin");
        assert_eq!(remove_unused(&mut d), 0);
        d.undo();
        assert_eq!(d.rope.to_string(), text);
    }

    #[test]
    fn lines_typed_above_do_not_make_it_take_another_one() {
        let mut d = with(Lang::Cpp, "#include \"A.h\"\n#include \"B.h\"\n", "unused-includes", &[((1, 0), (1, 14))]);
        d.replace(0..0, "#include \"New.h\"\n");
        d.replace(3..3, "x\ny");
        assert_eq!(remove_unused(&mut d), 1);
        assert!(d.rope.to_string().ends_with("#include \"A.h\"\n"), "{}", d.rope);
        let mut d = with(Lang::Cpp, "#include \"A.h\"\n#include \"B.h\"\n#include \"C.h\"\n", "unused-includes", &[((1, 0), (1, 14)), ((2, 0), (2, 14))]);
        d.replace(0..15, "");
        assert_eq!(d.diags.iter().map(|x| x.start.0).collect::<Vec<_>>(), [0, 1]);
        // Cut in half, the first one is no longer what the server saw.
        d.replace(3..18, "");
        assert_eq!(d.diags.len(), 1);
    }

    #[test]
    fn only_whole_lines_are_taken() {
        let mut d = with(Lang::CSharp, "using A;\nusing B;\nusing C;\nclass X {}\n", "CS8019", &[((0, 0), (1, 8))]);
        assert_eq!(remove_unused(&mut d), 2);
        assert_eq!(d.rope.to_string(), "using C;\nclass X {}\n");
        let mut d = with(Lang::Rust, "use a::b;\nuse c::{d, e};\nfn f() {}\n", "unused_imports", &[((0, 4), (0, 8)), ((1, 8), (1, 9))]);
        assert_eq!(remove_unused(&mut d), 1);
        assert_eq!(d.rope.to_string(), "use c::{d, e};\nfn f() {}\n");
        // A last line without a line break, and a problem that is none of these.
        let mut d = with(Lang::Cpp, "#include <a>", "unused-includes", &[((0, 0), (0, 12))]);
        assert_eq!((remove_unused(&mut d), d.rope.to_string()), (1, String::new()));
        assert!(unused(&with(Lang::Cpp, "#include <a>\n", "other", &[((0, 0), (0, 12))])).is_empty());
    }
}
