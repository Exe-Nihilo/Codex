//! Code intelligence in the window: completion, hover, go to definition,
//! references, rename and the problems list.

use crate::{
    app::{App, Bottom, Msg, same},
    doc::Diag,
    files::Hit,
    language::{ENGINE, Reader},
    lsp::{self, Popup, Server, Want},
    plugins::Plugin,
    project,
    theme::Theme,
};
use eframe::egui::{self, Align2, Key, Modifiers, Pos2, RichText, vec2};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

/// Says how to get the server of a plugin that isn't there, if it is known.
fn missing(plugin: &Plugin) -> Option<String> {
    let s = plugin.server.as_ref().filter(|s| !s.get.is_empty())?;
    Some(format!("{} code help needs {}. Get it with \"{}\", then use \"Restart code intelligence\".", plugin.name, s.name, s.get))
}

#[derive(Default)]
pub struct Intel {
    /// By the id of the plugin they are from.
    pub servers: HashMap<String, Server>,
    /// Those that failed or stopped. Not restarted until asked.
    pub off: HashMap<String, String>,
    pub popup: Option<Popup>,
    /// Text, screen position, and the document position it belongs to.
    pub hover: Option<(String, Pos2, usize)>,
    hover_at: Option<(usize, Pos2, Instant, bool)>,
    pub asked: crate::about::Asked,
    pub diags: HashMap<PathBuf, Vec<Diag>>,
    pub rename: Option<String>,
    /// What of Unreal mentions the one that gets another name.
    pub renaming: Option<crate::blueprints::Mentions>,
    pub hint: Option<crate::hints::Hint>,
    /// What was just made: its stand-in for a name and the files that have it.
    pub made: Option<(String, Vec<PathBuf>)>,
    /// The action that was chosen makes something that needs a name.
    pub extracting: bool,
    pub actions: Option<crate::actions::Actions>,
}

pub fn key(p: &Path) -> PathBuf {
    if cfg!(windows) { p.to_string_lossy().replace('\\', "/").to_lowercase().into() } else { p.into() }
}

impl App {
    fn server(&mut self) -> Option<&mut Server> {
        let id = lsp::helper(self.doc()?)?;
        self.intel.servers.get_mut(&id)
    }

    fn plugin_of(&self, id: &str) -> Option<Arc<Plugin>> {
        self.plugins.iter().find(|p| p.id == id).cloned()
    }

    /// Stops every server. What is open starts its own again.
    pub fn restart_intel(&mut self) {
        self.intel.servers.clear();
        self.intel.off.clear();
        self.session += 1;
        self.intel.diags.clear();
        self.docs.iter_mut().for_each(|d| (d.diags, d.names, d.checked) = (vec![], vec![], None));
    }

    /// Starts the right server for the open file, and keeps it up to date.
    pub fn intel_sync(&mut self) {
        let Some(root) = self.root.clone() else { return };
        let Some(kind) = self.doc().and_then(|d| lsp::helper(d)) else { return };
        let Some(plugin) = self.plugin_of(&kind) else { return };
        let Some(server) = plugin.server.clone() else { return };
        let wanted = match server.reader {
            // Unreal's .sln is for C++, so C# support would only waste memory there.
            Some(Reader::DotNet) => self.project.reader() == Some(Reader::DotNet),
            // A server for a kind of project is lost without one.
            _ => plugin.project.is_none() || matches!(&self.project, project::Kind::Plugin { plugin, .. } if plugin.id == kind),
        };
        if !wanted || self.cfg.no_help.contains(&kind) || self.intel.off.contains_key(&kind) {
            return;
        }
        if !self.intel.servers.contains_key(&kind) {
            let mut args = server.args;
            // It only helps with projects of its own kind.
            match (server.reader.filter(|r| self.project.reader() == Some(*r)), &self.project) {
                (Some(Reader::Unreal), project) if let Some(engine) = project.fact(ENGINE) => {
                    let cache = project::cache(&root);
                    if self.index.is_empty() {
                        return;
                    }
                    match crate::unreal::compile_database(&root, std::path::Path::new(engine), &self.index, &cache) {
                        Ok(n) if n > 0 => args.push(format!("--compile-commands-dir={}", cache.display())),
                        other => {
                            let why = other.err().map_or("build the project once first".into(), |e| e.to_string());
                            self.error(format!("No C++ code intelligence yet: {why}"));
                            self.intel.off.insert(kind, "needs a build".into());
                            return;
                        }
                    }
                }
                (Some(Reader::DotNet), project::Kind::Plugin { file: solution, .. }) if solution.extension().is_some_and(|e| e != "csproj") => {
                    args.extend(["--solution".into(), solution.file_name().unwrap_or_default().to_string_lossy().into_owned()]);
                }
                _ => {}
            }
            let exe = self.cfg.programs.get(&server.name).cloned().unwrap_or(server.run);
            let (tx, ctx, session) = (self.tx.clone(), self.ctx.clone(), self.session);
            let whose = kind.clone();
            let deliver = move |m| {
                let _ = tx.send(Msg::Lsp(session, whose.clone(), m));
                ctx.request_repaint();
            };
            match Server::start(&exe, &args, &root, server.options, deliver) {
                Ok(s) => {
                    self.intel.servers.insert(kind.clone(), s);
                }
                Err(e) => {
                    self.error(missing(&plugin).unwrap_or_else(|| format!("Can't start {exe}: {e}. Say where it is in Settings > Plugins > {}", plugin.name)));
                    self.intel.off.insert(kind, "not found".into());
                    return;
                }
            }
        }
        // Wait for a short pause in typing before sending the whole text.
        if self.last_edit.elapsed() > Duration::from_millis(250) {
            let server = self.intel.servers.get_mut(&kind).unwrap();
            if let Some(d) = self.docs.iter().find(|d| Some(d.id) == self.active) {
                server.sync(d);
                server.ask_names(d);
            }
        }
    }

    pub fn ask(&mut self, want: Want, at: usize, name: &str) {
        let Some(d) = self.docs.iter().find(|d| Some(d.id) == self.active) else { return };
        let Some(s) = lsp::helper(d).and_then(|k| self.intel.servers.get_mut(&k)) else { return };
        s.ask(d, at, want, name);
    }

    pub fn complete(&mut self) {
        let served = self.served();
        let Some(d) = self.doc().filter(|d| d.readonly.is_none()) else { return };
        let (id, at) = (d.id, d.word_at(d.cursor).start);
        let cursor = d.cursor;
        if served {
            return self.ask(Want::Complete { doc: id, at }, cursor, "");
        }
        // Without a language server, or until it is ready. Not in huge files.
        let mut items = if d.rope.len_chars() < 1 << 20 { lsp::words(&d.rope.to_string(), at) } else { vec![] };
        items.extend(self.snippets(at));
        self.intel.popup = (!items.is_empty()).then(|| Popup { doc: id, start: at, items, selected: 0, born: Instant::now(), words: true });
    }

    /// Whether a language server answers about the open file.
    fn served(&mut self) -> bool {
        self.server().is_some_and(|s| s.ready)
    }

    /// What plugins have for a word that starts at `at`.
    fn snippets(&self, at: usize) -> Vec<lsp::Item> {
        let Some(d) = self.docs.iter().find(|d| Some(d.id) == self.active) else { return vec![] };
        // A member of something is never a snippet.
        if at > 0 && matches!(d.rope.char(at - 1), '.' | '>' | ':') {
            return vec![];
        }
        self.plugins.iter().flat_map(|p| p.snippets_for(d.path.as_deref(), &self.project)).map(|s| lsp::Item::snippet(&s.key, &s.text)).collect()
    }

    pub fn typed(&mut self, c: char) {
        if !self.cfg.auto_complete {
            return;
        }
        let (open, served) = (self.intel.popup.is_some(), self.served());
        let Some(d) = self.doc() else { return };
        if !served {
            // Prose has no names worth repeating, and one letter fits too much.
            let code = d.lang != crate::syntax::Lang::Plain;
            if code && !open && (c.is_alphanumeric() || c == '_') && d.cursor - d.word_at(d.cursor).start > 1 {
                self.complete();
            }
            return;
        }
        if c == '(' || c == ',' {
            return self.ask_hint();
        }
        let two = |a: char| d.cursor >= 2 && d.rope.char(d.cursor - 2) == a;
        let member = c == '.' || (c == '>' && two('-')) || (c == ':' && two(':'));
        if member || ((c.is_alphabetic() || c == '_') && !open) {
            self.complete();
        }
    }

    pub fn intel_message(&mut self, kind: String, m: Option<crate::json::Json>) {
        let Some(m) = m else {
            let ready = self.intel.servers.remove(&kind).is_some_and(|s| s.ready);
            let plugin = self.plugin_of(&kind);
            // rustup has a stand-in for rust-analyzer that only says it isn't there.
            if let Some(why) = plugin.as_deref().filter(|_| !ready).and_then(missing) {
                self.intel.off.insert(kind, "not installed".into());
                return self.error(why);
            }
            let name = plugin.map_or(kind.clone(), |p| p.name.clone());
            self.intel.off.insert(kind, "stopped".into());
            self.error(format!("The {name} language server stopped. Use \"Restart code intelligence\" to try again."));
            return;
        };
        let Some(answer) = self.intel.servers.get_mut(&kind).and_then(|s| s.receive(m)) else { return };
        match answer {
            Err((method, p)) if method == "textDocument/publishDiagnostics" => {
                let Some(path) = p.get("uri").str().and_then(lsp::from_uri) else { return };
                // Of the copy that is only formatted.
                if path.starts_with(project::cache(self.root.as_deref().unwrap_or(Path::new("files")))) {
                    return;
                }
                let diags = lsp::diags(&p);
                for d in &mut self.docs {
                    // About a text from before the last edit: the next ones will fit.
                    let about = p.get("version").num().map(|v| v as i32).or_else(|| self.intel.servers.get(&kind)?.sent(d.id));
                    if d.path.as_deref().is_some_and(|x| same(x, &path)) && about.is_none_or(|v| v == d.version) {
                        d.diags = diags.clone();
                        // Its names are read by now as well.
                        if let Some(s) = self.intel.servers.get_mut(&kind) {
                            s.forget_names(d.id);
                        }
                    }
                }
                if diags.is_empty() {
                    self.intel.diags.remove(&key(&path));
                } else {
                    self.intel.diags.insert(key(&path), diags);
                }
            }
            Err((method, p)) if method == "workspace/applyEdit" => self.apply_edit(p.get("edit")),
            Err(_) => {}
            Ok((Want::Names { doc, version }, r)) => {
                // Without any, or with a mistake, the old ones stay.
                let names = self.intel.servers.get(&kind).map(|s| s.names(&r)).unwrap_or_default();
                if let Some(d) = self.docs.iter_mut().find(|d| (d.id, d.version) == (doc, version) && !names.is_empty()) {
                    d.names = names;
                }
            }
            Ok((want, r)) => self.answer(want, &r),
        }
    }

    fn answer(&mut self, want: Want, r: &crate::json::Json) {
        if let Some(msg) = r.get("message").str() {
            if let Want::Actions { doc, version, show } = want {
                return self.got_actions(doc, version, show, &crate::json::Json::Null);
            }
            if matches!(want, Want::Sites { .. }) {
                return self.no_sites(msg);
            }
            if let Want::Place { doc, at } = want {
                return self.got_place(doc, at, None);
            }
            if !matches!(want, Want::Hover { .. } | Want::Complete { .. } | Want::Symbols { .. } | Want::Hint { .. }) {
                self.error(msg.to_owned());
            }
            return;
        }
        match want {
            Want::Init | Want::Execute | Want::Names { .. } => {}
            Want::Symbols { query } => self.got_symbols(query, crate::search::symbols(r)),
            Want::Actions { doc, version, show } => self.got_actions(doc, version, show, r),
            Want::Resolve { doc, version } => self.resolved(doc, version, r),
            Want::Complete { doc, at } => {
                let mut items = lsp::items(r);
                items.extend(self.snippets(at));
                let current = self.doc().is_some_and(|d| d.id == doc && d.word_at(d.cursor).start == at);
                self.intel.popup = (current && !items.is_empty()).then(|| Popup { doc, start: at, items, selected: 0, born: Instant::now(), words: false });
            }
            Want::Hint { doc, at } => self.got_hint(doc, at, r),
            Want::Sites { declared } => self.got_sites(declared, r),
            Want::Format { doc, version, guess } => self.formatted(doc, version, guess, r),
            Want::Hover { doc, at } => self.got_about(doc, at, r),
            Want::Place { doc, at } => self.got_place(doc, at, lsp::locations(r).into_iter().next()),
            Want::Definition => match lsp::locations(r).as_slice() {
                [] => self.say("No definition found"),
                [(p, at), ..] => self.goto_lsp(p, *at),
            },
            Want::References => {
                let mut cache: HashMap<PathBuf, Vec<String>> = HashMap::new();
                let mut places = lsp::locations(r);
                // Unsaved code may be elsewhere than on the disk.
                let word = places.iter().find_map(|(p, at)| {
                    let word = |d: &crate::doc::Doc| d.rope.slice(d.word_at(d.from_lsp(*at))).to_string();
                    self.text_of(p, word).filter(|w| !w.is_empty())
                });
                let files = places.iter().map(|p| p.0.clone()).collect();
                // Unreal's own code about it says nothing new.
                places.retain(|p| !p.0.to_string_lossy().ends_with(".generated.h") && !p.0.to_string_lossy().ends_with(".gen.cpp"));
                let hits: Vec<Hit> = places
                    .into_iter()
                    .map(|(path, (line, col))| {
                        let lines = cache.entry(path.clone()).or_insert_with(|| String::from_utf8_lossy(&std::fs::read(&path).unwrap_or_default()).lines().map(str::to_owned).collect());
                        Hit { text: lines.get(line).map_or(String::new(), |l| l.trim().chars().take(240).collect()), path, line, col }
                    })
                    .collect();
                self.blueprints.shown = word.and_then(|w| self.assets_for(&w, &files, &hits));
                self.say(match self.blueprints.shown.as_ref().filter(|m| !m.list.is_empty()) {
                    Some(m) => format!("{} usages in code, and {}", hits.len(), crate::blueprints::count(&m.list)),
                    None => format!("{} usages", hits.len()),
                });
                self.usages = hits;
                self.bottom = Some(Bottom::Usages);
            }
            Want::SwitchHeader => match r.str().and_then(lsp::from_uri) {
                Some(p) => {
                    self.open(&p);
                }
                None => self.say("No matching header or source file found"),
            },
            Want::Rename => {
                let edits = lsp::workspace_edit(r);
                let (count, failed) = self.edit_files(&edits);
                if failed > 0 {
                    self.error(format!("{failed} files could not be opened, so the rename is incomplete. Undo it or fix those by hand."));
                } else {
                    self.say(format!("Renamed in {count} places across {} files. Review, then Save all.", edits.len()));
                }
            }
        }
    }

    /// Changes files as a server says. They are left unsaved on purpose, so it can
    /// be reviewed and undone. Returns how many places changed and files failed.
    pub fn edit_files(&mut self, files: &[lsp::FileEdit]) -> (usize, usize) {
        let (back, mut count, mut failed) = (self.active, 0, 0);
        for f in files {
            if self.open(&f.path).is_none() {
                failed += 1;
                continue;
            }
            let d = self.doc().unwrap();
            count += f.edits.len();
            // Some servers write Windows' line breaks into every file.
            let plain = !d.rope.chars().any(|c| c == '\r');
            let e = f.edits.iter().map(|(a, b, t)| (d.from_lsp(*a)..d.from_lsp(*b), if plain { t.replace("\r\n", "\n") } else { t.clone() })).collect();
            d.replace_many(e);
        }
        self.active = back;
        (count, failed)
    }

    pub fn goto_lsp(&mut self, p: &Path, at: (usize, usize)) {
        if self.open(p).is_some()
            && let Some(d) = self.doc()
        {
            let at = d.from_lsp(at);
            d.set_cursor(at, false);
        }
    }

    /// Takes the keys that drive the completion list before the editor sees them.
    pub fn popup_keys(&mut self, ctx: &egui::Context) {
        self.about_keys(ctx);
        self.hint_keys(ctx);
        let Some(p) = &self.intel.popup else { return };
        let Some(d) = self.docs.iter().find(|d| Some(d.id) == self.active) else { return };
        let found = p.matches(d);
        if found.is_empty() {
            if p.born.elapsed() > Duration::from_millis(50) {
                self.intel.popup = None;
            }
            return;
        }
        let k = |key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        let p = self.intel.popup.as_mut().unwrap();
        if k(Key::Escape) {
            self.intel.popup = None;
            // egui takes the keyboard away from the code on Escape.
            self.focus_editor = true;
        } else if k(Key::ArrowDown) {
            p.selected = (p.selected + 1) % found.len();
        } else if k(Key::ArrowUp) {
            p.selected = (p.selected + found.len() - 1) % found.len();
        } else if (!p.words && k(Key::Enter)) || k(Key::Tab) {
            let item = p.items[found[p.selected.min(found.len() - 1)]].clone();
            let start = p.start;
            self.accept(start, &item);
        }
    }

    fn accept(&mut self, start: usize, item: &lsp::Item) {
        self.intel.popup = None;
        self.focus_editor = true;
        if let Some(d) = self.doc() {
            if item.snippet {
                return crate::plugins::expand(d, start..d.cursor, &item.insert);
            }
            let mut edits: Vec<_> = item.extra.iter().map(|(a, b, t)| (d.from_lsp(*a)..d.from_lsp(*b), t.clone())).collect();
            let shift: isize = edits.iter().filter(|(r, _)| r.end <= start).map(|(r, t)| t.chars().count() as isize - r.len() as isize).sum();
            edits.push((start..d.cursor, item.insert.clone()));
            d.replace_many(edits);
            d.set_cursor((start as isize + shift) as usize + item.insert.chars().count(), false);
        }
    }

    pub fn intel_ui(&mut self, ctx: &egui::Context, t: &Theme, out: &crate::editor::Out) {
        self.about_ui(ctx, t, out);
        // Under the mouse: what is wrong there, or a value while debugging.
        match (out.hover, self.intel.hover_at) {
            (Some((at, pos)), Some((old, _, since, asked))) if at == old => {
                if !asked && since.elapsed() > Duration::from_millis(400) {
                    self.intel.hover_at = Some((at, pos, since, true));
                    let Some(d) = self.doc() else { return };
                    let found: Vec<_> = d.diags.iter().filter(|x| (d.from_lsp(x.start)..=d.from_lsp(x.end)).contains(&at)).map(|x| x.message.clone()).collect();
                    if found.is_empty() {
                        self.hover_value(at, pos);
                    } else {
                        self.intel.hover = Some((found.join("\n\n"), pos, at));
                    }
                }
            }
            (Some((at, pos)), _) => {
                let old = self.intel.hover.as_ref().map(|h| h.2);
                let same_word = match (old, self.doc()) {
                    (Some(h), Some(d)) => d.word_at(h) == d.word_at(at),
                    _ => false,
                };
                self.intel.hover_at = Some((at, pos, Instant::now(), same_word));
                if !same_word {
                    self.intel.hover = None;
                }
                ctx.request_repaint_after(Duration::from_millis(420));
            }
            (None, _) => (self.intel.hover, self.intel.hover_at) = (None, None),
        }
        if out.typed.is_some() {
            self.intel.hover = None;
        }
        let frame = t.little_frame(8);
        if let (Some((text, pos, _)), None, false) = (&self.intel.hover, &self.intel.popup, self.intel.asked.open()) {
            let text: String = text.lines().take(24).collect::<Vec<_>>().join("\n");
            egui::Area::new(egui::Id::unique("hover")).order(egui::Order::Tooltip).fixed_pos(*pos + vec2(8.0, 18.0)).interactable(false).show(ctx, |ui| {
                frame.show(ui, |ui| {
                    ui.set_max_width(720.0);
                    ui.label(RichText::new(text).color(t.fg));
                });
            });
        }
        self.hint_ui(ctx, t, out.caret);
        let mut chosen = None;
        if let (Some(p), Some(caret)) = (&self.intel.popup, out.caret)
            && let Some(d) = self.docs.iter().find(|d| Some(d.id) == self.active)
        {
            let found = p.matches(d);
            let sel = p.selected.min(found.len().saturating_sub(1));
            if !found.is_empty() {
                egui::Area::new(egui::Id::unique("complete")).order(egui::Order::Foreground).fixed_pos(caret.left_bottom() + vec2(0.0, 3.0)).constrain(true).show(ctx, |ui| {
                    frame.show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let from = sel.saturating_sub(9);
                        for (row, i) in found.iter().enumerate().skip(from).take(10) {
                            let it = &p.items[*i];
                            let (rect, r) = ui.allocate_exact_size(vec2(560.0, 20.0), egui::Sense::click());
                            if row == sel || r.hovered() {
                                ui.painter().rect_filled(rect, t.row_radius(), if row == sel { t.picked() } else { t.hover() });
                            }
                            let font = egui::TextStyle::Body.resolve(ui.style());
                            let q = ui.painter_at(rect);
                            let label = q.text(rect.left_center() + vec2(4.0, 0.0), Align2::LEFT_CENTER, &it.label, font.clone(), t.fg);
                            let detail: String = it.detail.chars().take(28).collect();
                            if label.max.x < rect.max.x - 28.0 * 9.0 {
                                q.text(rect.right_center() - vec2(4.0, 0.0), Align2::RIGHT_CENTER, detail, font, t.muted());
                            }
                            if r.clicked() {
                                chosen = Some((p.start, it.clone()));
                            }
                        }
                    });
                });
            }
        }
        if let Some((start, item)) = chosen {
            self.accept(start, &item);
        }
        if out.clicked {
            self.intel.popup = None;
        }
    }

    /// What the language servers are busy with, for the status bar.
    pub fn intel_busy(&self) -> Vec<(String, Option<f32>)> {
        let mut v: Vec<_> = self.intel.servers.iter().collect();
        v.sort_by_key(|s| s.0);
        let name = |kind: &String| self.plugin_of(kind).map_or(kind.clone(), |p| p.name.clone());
        v.into_iter().flat_map(|(kind, s)| s.busy().into_iter().map(move |(what, part)| (format!("{}: {what}", name(kind)), part))).collect()
    }

    /// How it is with the open file. Empty while its server is busy, which
    /// `intel_busy` tells.
    pub fn intel_status(&mut self) -> String {
        let Some(kind) = self.doc().and_then(|d| lsp::helper(d)) else { return String::new() };
        let text = self.server().map(|s| if s.busy().is_empty() { "ready".into() } else { String::new() }).or_else(|| self.intel.off.get(&kind).cloned()).unwrap_or_default();
        let short: String = text.chars().take(40).collect();
        if short.is_empty() { short } else { format!("{}: {short}", self.plugin_of(&kind).map_or(kind, |p| p.name.to_lowercase())) }
    }

    pub fn rename_ui(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(mut name) = self.intel.rename.take() else { return };
        let (enter, esc) = ctx.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::Enter), i.consume_key(Modifiers::NONE, Key::Escape)));
        egui::Modal::new(egui::Id::unique("rename")).frame(t.little_frame(12)).show(ctx, |ui| {
            ui.set_width(if self.intel.renaming.is_some() { 560.0 } else { 420.0 });
            ui.label(RichText::new("Rename to").color(t.accent));
            ui.add(egui::TextEdit::singleline(&mut name).desired_width(f32::INFINITY)).request_focus();
            if let Some(m) = &self.intel.renaming {
                self.assets_warning(ui, t, m, "They keep the old name and break, unless you add a redirect under [CoreRedirects] in DefaultEngine.ini.");
            }
        });
        if enter && !name.trim().is_empty() {
            let at = self.doc().map_or(0, |d| d.cursor);
            if !self.name_made(name.trim()) {
                self.ask(Want::Rename, at, name.trim());
            }
            self.focus_editor = true;
        } else if esc {
            self.intel.made = None;
            self.focus_editor = true;
        } else {
            self.intel.rename = Some(name);
        }
    }
}
