//! Works out what kind of project a folder holds and how to build it.

use crate::{
    language::{self, Offer, Project, Reader},
    plugins::Plugin,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Kind {
    /// What a plugin knows how to handle.
    Plugin {
        plugin: Arc<Plugin>,
        /// The file it was found by.
        file: PathBuf,
        /// What stands for `{name}` and the like in the plugin's file.
        facts: Facts,
    },
    #[default]
    Folder,
}

pub type Facts = Vec<(&'static str, String)>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Task {
    pub name: String,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// Where to run it. The project's folder if not set.
    pub dir: Option<PathBuf>,
    /// Goes on when this window closes, and is asked to close, not stopped.
    pub keep: bool,
}

/// Keeps console windows from flashing up.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new(program);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
    c.stdin(std::process::Stdio::null());
    c
}

pub fn first(root: &Path, exts: &[&str]) -> Option<PathBuf> {
    let files: Vec<_> = fs::read_dir(root).ok()?.flatten().map(|e| e.path()).collect();
    exts.iter().find_map(|x| files.iter().find(|p| p.extension().is_some_and(|e| e == *x)).cloned())
}

pub fn detect(root: &Path) -> Kind {
    let Some((plugin, file)) = language::project(root) else { return Kind::Folder };
    // A file like Cargo.toml says nothing about the name.
    let named = plugin.project.as_ref().is_some_and(|p| p.by_ending(&file));
    let name = if named { file.file_stem() } else { root.file_name() };
    let mut facts = vec![("{name}", name.unwrap_or_default().to_string_lossy().into_owned())];
    if let Some(r) = plugin.project.as_ref().and_then(|p| p.reader) {
        facts.extend(r.facts(&file));
    }
    Kind::Plugin { plugin, file, facts }
}

/// A few words about a folder, cheap enough to ask for many of them.
pub fn describe(root: &Path) -> String {
    match language::project(root).and_then(|(p, file)| Some((p.project.clone()?, file))) {
        Some((p, file)) => p.reader.and_then(|r| r.version(&file)).map_or(p.name.clone(), |v| format!("{} {v}", p.name)),
        None if root.is_dir() => "Folder".into(),
        None => "missing".into(),
    }
}

/// Where the C++ compile database and clangd's index live, outside the project.
pub fn cache(root: &Path) -> PathBuf {
    crate::config::home().join(".cache/codex").join(root.file_name().unwrap_or_default())
}

impl Kind {
    fn parts(&self) -> Option<(&Project, &Path, &Facts)> {
        let Self::Plugin { plugin, file, facts } = self else { return None };
        Some((plugin.project.as_ref()?, file, facts))
    }

    pub fn reader(&self) -> Option<Reader> {
        self.parts()?.0.reader
    }

    pub fn fact(&self, name: &str) -> Option<&str> {
        self.parts()?.2.iter().find(|f| f.0 == name).map(|f| f.1.as_str())
    }

    /// Everything it can do, in the order of the plugin's file.
    pub fn offers(&self, root: &Path) -> Vec<Offer> {
        self.parts().map_or(vec![], |(p, file, facts)| p.offers(root, file, facts))
    }

    pub fn tasks(&self, root: &Path) -> Vec<Task> {
        self.offers(root).into_iter().filter(|o| o.tasks).map(|o| o.task).collect()
    }

    /// What can be done with one project of a solution.
    pub fn row_tasks(&self, root: &Path, file: &Path, name: &str) -> Vec<Task> {
        self.parts().map_or(vec![], |(p, _, _)| p.row_tasks(root, file, name))
    }
}
