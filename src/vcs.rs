//! Git and Diversion, through their own command line tools.

use crate::project::command;
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::Stdio,
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Vcs {
    Git,
    Diversion,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    /// Relative to the repository folder, with forward slashes.
    pub path: String,
    /// Where a renamed file used to be.
    pub from: Option<String>,
    /// M, A, D or R.
    pub kind: char,
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub branch: String,
    pub changes: Vec<Change>,
}

fn plain(s: &str) -> String {
    let (mut out, mut esc) = (String::new(), false);
    for c in s.chars() {
        if esc {
            esc = !c.is_ascii_alphabetic();
        } else if c == '\u{1b}' {
            esc = true;
        } else {
            out.push(c);
        }
    }
    out
}

fn parse_git(out: &str) -> Status {
    let mut s = Status::default();
    let mut parts = out.split('\0');
    while let Some(p) = parts.next() {
        if let Some(b) = p.strip_prefix("## ") {
            let b = b.strip_prefix("No commits yet on ").unwrap_or(b);
            s.branch = b.replacen("...", " -> ", 1);
        } else if p.len() > 3 {
            let (code, path) = p.split_at(3);
            let from = code.contains(['R', 'C']).then(|| parts.next().unwrap_or("").to_owned());
            let kind = if code.contains(['R', 'C']) { 'R' } else if code.contains('?') || code.starts_with('A') { 'A' } else if code.contains('D') { 'D' } else { 'M' };
            s.changes.push(Change { path: path.into(), from, kind });
        }
    }
    s
}

fn parse_dv(out: &str, is_dir: impl Fn(&str) -> bool) -> Status {
    let (mut s, mut kind) = (Status::default(), ' ');
    for line in plain(out).lines() {
        if let Some(b) = line.strip_prefix("On branch ") {
            s.branch = b.split(" dv.branch").next().unwrap_or(b).trim().into();
        } else if !line.starts_with(char::is_whitespace) && line.trim_end().ends_with(':') {
            kind = match line.to_lowercase() {
                l if l.starts_with("new") || l.starts_with("added") => 'A',
                l if l.starts_with("deleted") || l.starts_with("removed") => 'D',
                l if l.starts_with("modified") => 'M',
                l if l.starts_with("moved") || l.starts_with("renamed") => 'R',
                _ => ' ',
            };
        } else if kind != ' ' && line.starts_with('\t') {
            let path = line.trim().replace('\\', "/");
            if !path.is_empty() && !is_dir(&path) {
                s.changes.push(Change { path, from: None, kind });
            }
        }
    }
    s
}

impl Vcs {
    /// Diversion wins when a folder has both, since an old .git is often left behind.
    pub fn detect(root: &Path) -> Option<Self> {
        if root.join(".diversion").exists() {
            Some(Self::Diversion)
        } else {
            root.ancestors().any(|p| p.join(".git").exists()).then_some(Self::Git)
        }
    }

    pub fn name(self) -> &'static str {
        if self == Self::Git { "git" } else { "diversion" }
    }

    fn run(self, root: &Path, args: &[&str], input: Option<&str>) -> Result<String, String> {
        let exe = match self {
            Self::Git => PathBuf::from("git"),
            Self::Diversion => crate::config::home().join(".diversion/bin").join(if cfg!(windows) { "dv.exe" } else { "dv" }),
        };
        let mut c = command(&exe);
        c.args(args).current_dir(root).env("GIT_TERMINAL_PROMPT", "0").stdout(Stdio::piped()).stderr(Stdio::piped());
        if input.is_some() {
            c.stdin(Stdio::piped());
        }
        let mut child = c.spawn().map_err(|e| format!("can't run {}: {e}", exe.display()))?;
        if let (Some(text), Some(mut pipe)) = (input, child.stdin.take()) {
            let _ = pipe.write_all(text.as_bytes());
        }
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        let (o, e) = (String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned());
        if out.status.success() { Ok(o) } else { Err(plain(if e.trim().is_empty() { &o } else { &e }).trim().to_owned()) }
    }

    fn top(self, root: &Path) -> PathBuf {
        if self == Self::Git
            && let Ok(t) = self.run(root, &["rev-parse", "--show-toplevel"], None)
        {
            return t.trim().into();
        }
        root.into()
    }

    pub fn status(self, root: &Path) -> Result<Status, String> {
        match self {
            Self::Git => self.run(root, &["status", "--porcelain=v1", "-z", "-b", "-uall"], None).map(|o| parse_git(&o)),
            Self::Diversion => self.run(root, &["status", "--no-limit", "--nowait"], None).map(|o| parse_dv(&o, |p| root.join(p).is_dir())),
        }
    }

    pub fn diff(self, root: &Path, c: &Change) -> Result<String, String> {
        let top = self.top(root);
        let text = match self {
            Self::Git => {
                let mut a = vec!["diff", "HEAD", "--", c.path.as_str()];
                a.extend(c.from.as_deref());
                self.run(&top, &a, None).unwrap_or_default()
            }
            Self::Diversion => plain(&self.run(root, &["diff", &c.path], None)?),
        };
        if !text.trim().is_empty() {
            return Ok(text);
        }
        // New files have nothing to compare with, so show them as all added.
        let bytes = std::fs::read(top.join(&c.path)).map_err(|e| e.to_string())?;
        if bytes[..bytes.len().min(8000)].contains(&0) {
            return Ok("Binary file".into());
        }
        let text = String::from_utf8_lossy(&bytes);
        // The name tells the language to colour it in.
        let head = format!("--- /dev/null\n+++ b/{}\n@@ -0,0 +1,{} @@\n", c.path, text.lines().count());
        Ok(text.lines().fold(head, |all, l| all + "+" + l + "\n"))
    }

    /// Commits exactly these changes. Anything else, staged or not, stays as it is.
    pub fn commit(self, root: &Path, changes: &[Change], message: &str) -> Result<String, String> {
        if changes.is_empty() || message.trim().is_empty() {
            return Err("Pick at least one file and write a message".into());
        }
        let paths: Vec<&str> = changes.iter().flat_map(|c| std::iter::once(c.path.as_str()).chain(c.from.as_deref())).collect();
        match self {
            Self::Git => {
                let top = self.top(root);
                let new: Vec<_> = changes.iter().filter(|c| c.kind == 'A').map(|c| c.path.as_str()).collect();
                let literal = "--literal-pathspecs";
                if !new.is_empty() {
                    self.run(&top, &[literal, "add", "--pathspec-from-file=-", "--pathspec-file-nul"], Some(&new.join("\0")))?;
                }
                self.run(&top, &[literal, "commit", "-m", message, "--pathspec-from-file=-", "--pathspec-file-nul"], Some(&paths.join("\0")))
            }
            Self::Diversion => {
                if paths.iter().map(|p| p.len() + 3).sum::<usize>() > 30_000 {
                    return Err("Too many files for one Diversion command. Commit in smaller batches or use the Diversion app.".into());
                }
                let mut a = vec!["commit"];
                a.extend(&paths);
                a.extend(["-m", message]);
                self.run(root, &a, None)
            }
        }
    }

    /// Puts a tracked file back to its last committed version.
    pub fn discard(self, root: &Path, c: &Change) -> Result<String, String> {
        if !matches!(c.kind, 'M' | 'D') {
            return Err("Only changed or deleted files can be put back".into());
        }
        match self {
            Self::Git => self.run(&self.top(root), &["--literal-pathspecs", "restore", "--staged", "--worktree", "--", &c.path], None),
            Self::Diversion => self.run(root, &["reset", &c.path], None),
        }
    }

    pub fn pull(self, root: &Path) -> Result<String, String> {
        match self {
            // Never creates a surprise merge.
            Self::Git => self.run(root, &["pull", "--ff-only"], None),
            Self::Diversion => self.run(root, &["update"], None),
        }
    }
    pub fn push(self, root: &Path) -> Result<String, String> {
        match self {
            Self::Git => self.run(root, &["push"], None),
            Self::Diversion => Ok("Diversion commits are already in the cloud".into()),
        }
    }
    pub fn log(self, root: &Path) -> Result<String, String> {
        match self {
            Self::Git => self.run(root, &["log", "-n", "200", "--graph", "--date=short", "--format=%h %ad %an%d %s"], None),
            Self::Diversion => self.run(root, &["log", "-n", "100", "--oneline"], None).map(|t| plain(&t)),
        }
    }
    pub fn branches(self, root: &Path) -> Result<Vec<String>, String> {
        match self {
            Self::Git => self.run(root, &["branch", "--format=%(refname:short)"], None).map(|o| o.lines().map(str::to_owned).collect()),
            Self::Diversion => Err("Switch Diversion branches in the Diversion app for now".into()),
        }
    }
    pub fn switch(self, root: &Path, branch: &str) -> Result<String, String> {
        // Git refuses by itself if this would lose local changes.
        self.run(root, &["switch", branch], None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn reads_diversion_status() {
        let out = "In repo X dv.repo.1\nOn branch main dv.branch.1\nListing first modified paths out of total: 3\nNew:\n\t Content/Poses\n\t Content/Poses/A b.uasset\nModified:\n\t Source\\X.cpp\nDeleted:\n\t old.h\n";
        let s = parse_dv(out, |p| p == "Content/Poses");
        assert_eq!(s.branch, "main");
        let got: Vec<_> = s.changes.iter().map(|c| (c.kind, c.path.as_str())).collect();
        assert_eq!(got, [('A', "Content/Poses/A b.uasset"), ('M', "Source/X.cpp"), ('D', "old.h")]);
    }

    #[test]
    fn git_commits_only_what_was_picked() {
        let dir = std::env::temp_dir().join(format!("grimoire-git-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).unwrap();
        let g = Vcs::Git;
        for a in [["init", "-q"].as_slice(), &["config", "user.name", "t"], &["config", "user.email", "t@example.com"], &["config", "commit.gpgsign", "false"]] {
            g.run(&dir, a, None).unwrap();
        }
        for f in ["a.txt", "b.txt", "sub/c d.txt", "gone.txt", "old.txt"] {
            fs::write(dir.join(f), format!("{f}\nline\nline\nline\n")).unwrap();
        }
        let all = g.status(&dir).unwrap().changes;
        assert_eq!(all.len(), 5);
        g.commit(&dir, &all, "first").unwrap();
        assert!(g.status(&dir).unwrap().changes.is_empty());

        fs::write(dir.join("a.txt"), "changed\n").unwrap();
        fs::write(dir.join("b.txt"), "staged elsewhere\n").unwrap();
        g.run(&dir, &["add", "b.txt"], None).unwrap();
        g.run(&dir, &["mv", "old.txt", "new.txt"], None).unwrap();
        fs::remove_file(dir.join("gone.txt")).unwrap();
        fs::write(dir.join("[x].txt"), "odd name\n").unwrap();
        // Also works from a folder inside the repository.
        let s = g.status(&dir.join("sub")).unwrap();
        assert_eq!(s.changes.iter().find(|c| c.kind == 'R').unwrap().from.as_deref(), Some("old.txt"));
        let picked: Vec<_> = s.changes.iter().filter(|c| c.path != "b.txt").cloned().collect();
        assert_eq!(picked.len(), 4);
        assert!(g.diff(&dir, picked.iter().find(|c| c.path == "a.txt").unwrap()).unwrap().contains("+changed"));
        g.commit(&dir.join("sub"), &picked, "second").unwrap();
        let left = g.status(&dir).unwrap().changes;
        assert_eq!(left.len(), 1, "{left:?}");
        assert_eq!(left[0].path, "b.txt");
        g.discard(&dir, &left[0]).unwrap();
        assert!(fs::read_to_string(dir.join("b.txt")).unwrap().starts_with("b.txt"));
        assert_eq!(g.log(&dir).unwrap().lines().count(), 2);
        fs::remove_dir_all(dir).unwrap();
    }
}
