//! Runs builds and other tools, and turns their errors into links.

use crate::project::{Task, command};
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    time::Instant,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub text: String,
    /// 1 = error, 2 = warning, 0 = neither.
    pub severity: u8,
    pub link: Option<(PathBuf, usize, usize)>,
    pub url: Option<String>,
    /// From Grimoire, not from the program.
    pub note: bool,
}

pub fn note(text: &str) -> Line {
    Line { text: text.into(), severity: 0, link: None, url: None, note: true }
}

pub struct Job {
    pub id: u64,
    pub name: String,
    pub lines: Vec<Line>,
    pub pid: Option<u32>,
    pub started: Instant,
    pub result: Option<(bool, f32)>,
    /// What to do once this is done.
    pub then: Option<crate::run::Config>,
    /// Opened when the program says it listens.
    pub page: String,
    pub config: Option<crate::run::Config>,
    pub keep: bool,
    /// By the user, so it didn't fail.
    pub stopped: bool,
    pub root: PathBuf,
}

pub enum Event {
    Lines(Vec<Line>),
    Done(bool),
}

/// Understands `path(12,5): error X` (MSVC, dotnet) and `path:12:5: error: x`.
pub fn parse(raw: &str) -> Line {
    let text: String = plain(raw.trim_end()).replace('\t', "    ");
    let low = text.to_lowercase();
    let has = |w: &str| low.contains(&format!("{w}:")) || low.contains(&format!("{w} "));
    let severity = if low.contains(": error") || low.contains(": fatal error") || (low.trim_start().starts_with("error") && has("error")) || low.starts_with("fail:") || low.starts_with("crit:") || low.starts_with("unhandled exception") { 1 } else if low.contains(": warning") || low.starts_with("warn:") { 2 } else { 0 };
    // rustc and cargo start with the kind; the place comes on a line below.
    let severity = match severity {
        0 if low.starts_with("error[") || low.starts_with("error:") || (low.starts_with("thread '") && low.contains("' panicked at") || low.contains(") panicked at ")) => 1,
        0 if low.starts_with("warning:") => 2,
        n => n,
    };
    let link = rust(&text).or_else(|| (severity > 0).then(|| link(&text)).flatten()).or_else(|| frame(&text));
    let url = text.find("http://").or(text.find("https://")).map(|i| text[i..].split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ')')).next().unwrap_or("").trim_end_matches(['.', ',']).to_owned());
    Line { text, severity, link, url, note: false }
}

/// `  --> src\main.rs:3:9` and `thread 'main' panicked at src\main.rs:3:9:`.
fn rust(text: &str) -> Option<(PathBuf, usize, usize)> {
    let t = text.trim_start();
    let place = t.strip_prefix("--> ").or_else(|| t.strip_prefix("::: ")).or_else(|| t.strip_prefix("thread '")?.split_once(" panicked at ").map(|p| p.1.trim_end_matches(':')))?;
    let mut parts = place.rsplitn(3, ':');
    let (col, line, path) = (parts.next()?.parse::<usize>().ok()?, parts.next()?.parse::<usize>().ok()?, parts.next()?);
    Some((path.into(), line.max(1) - 1, col.max(1) - 1))
}

/// `at Page.Load() in C:\Web\Page.cs:line 12`, as .NET writes it.
fn frame(text: &str) -> Option<(PathBuf, usize, usize)> {
    let (head, line) = text.rsplit_once(":line ")?;
    let (_, path) = head.split_once(" in ")?;
    Some((path.into(), line.trim().parse::<usize>().ok()?.max(1) - 1, 0))
}

/// Without the codes that colour text in a terminal.
fn plain(s: &str) -> String {
    let (mut out, mut it) = (String::new(), s.chars().peekable());
    while let Some(c) = it.next() {
        if c != '\u{1b}' {
            out.push(c);
        } else if it.next_if_eq(&'[').is_some() {
            while it.next().is_some_and(|c| !('@'..='~').contains(&c)) {}
        }
    }
    out
}

fn link(text: &str) -> Option<(PathBuf, usize, usize)> {
    let t = text.trim_start();
    // Build tools may put "0>" or "[3/9] " first.
    let t = t.find(":\\").or(t.find(":/")).filter(|i| *i > 0).map_or(t, |i| &t[t[..i].rfind(|c: char| !c.is_ascii_alphabetic()).map_or(0, |x| x + 1)..]);
    if let Some(end) = t.find("):") {
        let open = t[..end].rfind('(')?;
        let mut n = t[open + 1..end].split(',').map_while(|x| x.trim().parse::<usize>().ok());
        let line = n.next()?;
        return Some((t[..open].into(), line.max(1) - 1, n.next().unwrap_or(1).max(1) - 1));
    }
    let head = &t[..t.find(": ")?];
    let mut parts = head.rsplitn(3, ':');
    let (col, line, path) = (parts.next()?, parts.next()?, parts.next()?);
    Some((path.into(), line.parse::<usize>().ok()?.max(1) - 1, col.parse::<usize>().ok()?.max(1) - 1))
}

pub fn start(task: &Task, cwd: &Path, emit: impl Fn(Event) + Send + Clone + 'static) -> std::io::Result<u32> {
    let mut c = command(&task.program);
    c.args(&task.args).current_dir(task.dir.as_deref().unwrap_or(cwd)).env("DOTNET_CLI_UI_LANGUAGE", "en").envs(task.env.iter().cloned());
    if task.keep {
        // It outlives this window, so it can't write to it.
        let mut child = c.stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        let pid = child.id();
        std::thread::spawn(move || emit(Event::Done(child.wait().is_ok_and(|s| s.success()))));
        return Ok(pid);
    }
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let pid = child.id();
    let read = |mut from: Box<dyn Read + Send>, emit: Box<dyn Fn(Event) + Send>| {
        std::thread::spawn(move || {
            let (mut buf, mut rest) = ([0; 16384], vec![]);
            while let Ok(n) = from.read(&mut buf) {
                if n == 0 {
                    break;
                }
                rest.extend_from_slice(&buf[..n]);
                if let Some(end) = rest.iter().rposition(|b| *b == b'\n') {
                    let done: Vec<u8> = rest.drain(..=end).collect();
                    emit(Event::Lines(String::from_utf8_lossy(&done).lines().map(parse).collect()));
                }
            }
            if !rest.is_empty() {
                emit(Event::Lines(vec![parse(&String::from_utf8_lossy(&rest))]));
            }
        })
    };
    let a = read(Box::new(child.stdout.take().unwrap()), Box::new(emit.clone()));
    let b = read(Box::new(child.stderr.take().unwrap()), Box::new(emit.clone()));
    std::thread::spawn(move || {
        let ok = child.wait().is_ok_and(|s| s.success());
        let _ = (a.join(), b.join());
        emit(Event::Done(ok));
    });
    Ok(pid)
}

/// Asks a program with a window to close, so it can still save.
pub fn close(pid: u32) {
    let _ = if cfg!(windows) { command("taskkill").args(["/PID", &pid.to_string()]).output() } else { command("kill").arg(pid.to_string()).output() };
}

/// Stops a job we started, along with everything it launched.
pub fn stop(pid: u32) {
    let pid = pid.to_string();
    let _ = if cfg!(windows) { command("taskkill").args(["/T", "/F", "/PID", &pid]).output() } else { command("kill").arg(&pid).output() };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_errors_and_their_places() {
        let l = parse(r"0>E:\My Game\Source\A.cpp(12): error C2065: 'x': undeclared");
        assert_eq!((l.severity, l.link), (1, Some((r"E:\My Game\Source\A.cpp".into(), 11, 0))));
        let l = parse(r"E:\Web\Nav.razor(3,7): warning CS0168: unused [E:\Web\Web.csproj]");
        assert_eq!((l.severity, l.link), (2, Some((r"E:\Web\Nav.razor".into(), 2, 6))));
        assert_eq!(parse("/src/a.cpp:4:2: error: no").link, Some(("/src/a.cpp".into(), 3, 1)));
        assert_eq!(parse("[3/9] Compile Errors.cpp"), Line { text: "[3/9] Compile Errors.cpp".into(), severity: 0, link: None, url: None, note: false });
        let l = parse(r"   at Web.Home.Load() in E:\Web\Home.razor:line 12");
        assert_eq!(l.link, Some((r"E:\Web\Home.razor".into(), 11, 0)));
        let l = parse("\u{1b}[31mfail\u{1b}[0m: X see https://localhost:7189.");
        assert_eq!((l.severity, l.text.as_str(), l.url.as_deref()), (1, "fail: X see https://localhost:7189.", Some("https://localhost:7189")));
        assert_eq!(parse("LINK : fatal error LNK1104: cannot open").link, None);
        let l = parse(r"error[E0063]: missing field `right` in initializer of `app::App`");
        assert_eq!((l.severity, l.link), (1, None));
        assert_eq!((parse("error: could not compile `x`").severity, parse("warning: unused variable: `x`").severity), (1, 2));
        let l = parse(r"   --> src\app.rs:323:23");
        assert_eq!((l.severity, l.link), (0, Some((r"src\app.rs".into(), 322, 22))));
        assert_eq!(parse(r"  ::: E:\lib\a.rs:4:1").link, Some((r"E:\lib\a.rs".into(), 3, 0)));
        for s in ["thread 'main' panicked at src/main.rs:2:5:", "thread 'a::b' (1234) panicked at src/main.rs:2:5:"] {
            let l = parse(s);
            assert_eq!((l.severity, l.link), (1, Some(("src/main.rs".into(), 1, 4))), "{s}");
        }
        parse("--> :");
        parse("): error");
        parse("é(: error (é): error: ");
    }
}
