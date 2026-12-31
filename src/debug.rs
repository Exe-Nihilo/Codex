//! Debugs native programs (Unreal, C++, Rust) with the engine that Windows
//! includes, `dbgeng.dll`. It wants all calls from one thread, so that thread
//! takes orders through a channel and tells what happens.

use std::{
    path::{Path, PathBuf},
    sync::mpsc::{Sender, channel},
    thread::JoinHandle,
};

/// A line in a file, both counted from 0.
pub type Place = (PathBuf, usize);

/// A breakpoint.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Point {
    pub at: Place,
    /// It only stops if this is true. Empty: always.
    pub when: String,
}

/// Why a text can't be a condition, or a new value if `value`.
pub fn unfit(text: &str, value: bool) -> Option<&'static str> {
    let c: Vec<char> = text.chars().collect();
    let mut quote = None;
    for (i, now) in c.iter().enumerate() {
        match (quote, now) {
            (Some(_), '\\') if c.get(i + 1) == quote.as_ref() => quote = None,
            (Some(q), now) if q == *now => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(*now),
            // What follows would be a command of its own.
            (None, ';' | '\n') => return Some("It has to be a single expression, without ;"),
            (None, '=') if !value && c.get(i + 1) != Some(&'=') && !(i > 0 && "=!<>".contains(c[i - 1])) => return Some("Use == to compare. A single = would change the value"),
            _ => {}
        }
    }
    None
}

pub enum Start {
    /// With what comes on top of the usual environment.
    /// `keep`: it may outlive this window.
    Run { program: PathBuf, args: Vec<String>, dir: PathBuf, env: Vec<(String, String)>, keep: bool },
    Attach(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    Breakpoints(Vec<Point>),
    Go,
    Over,
    Into,
    Out,
    Pause,
    Thread(u32),
    Frame(usize),
    /// Opens or closes a variable, by its place in the list.
    Expand(usize),
    /// Gives a variable another value, by its place in the list.
    Set(usize, String),
    /// Works out an expression, for the text under the mouse.
    Look(String),
    /// Ends the program.
    Stop,
    /// Lets it go on by itself.
    Detach,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub name: String,
    pub place: Option<Place>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Var {
    pub name: String,
    pub value: String,
    pub kind: String,
    pub depth: usize,
    /// None if there is nothing inside.
    pub open: Option<bool>,
    /// Whether it can get another value.
    pub fixed: bool,
}

#[derive(Debug)]
pub enum News {
    Started(u32),
    /// What the program wrote.
    Text(String),
    Running,
    Paused { why: String, threads: Vec<(u32, String)>, thread: u32 },
    Stack(Vec<Frame>),
    Vars(Vec<Var>),
    Look(String, Option<Var>),
    /// Something asked for didn't work.
    Note(String),
    /// The breakpoints that are in the program, and on which line really.
    Set(Vec<(Place, usize)>),
    /// With its exit code, if it wasn't let go.
    Ended(Option<u32>),
    Failed(String),
}

pub struct Debugger {
    tx: Sender<Order>,
    thread: Option<JoinHandle<()>>,
}

impl Debugger {
    /// `root` is the project, `natvis` files that say how to show types.
    pub fn start(start: Start, root: PathBuf, natvis: Vec<PathBuf>, breakpoints: Vec<Point>, tell: impl Fn(News) + Send + Clone + 'static) -> Self {
        let (tx, rx) = channel();
        let thread = std::thread::spawn(move || {
            if let Err(e) = imp::run(start, root, natvis, breakpoints, &rx, &tell) {
                tell(News::Failed(e));
            }
        });
        Self { tx, thread: Some(thread) }
    }
    pub fn order(&self, o: Order) {
        let _ = self.tx.send(o);
    }
}

impl Drop for Debugger {
    /// A program that still has breakpoints in it would crash on them, so this
    /// waits until they are out.
    fn drop(&mut self) {
        let _ = self.tx.send(Order::Detach);
        let Some(t) = self.thread.take() else { return };
        for _ in 0..100 {
            if t.is_finished() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}

/// The folder that `Binaries` or `Source` is in: a project, a plugin or the engine.
fn owner(p: &Path, within: &str) -> Option<PathBuf> {
    p.ancestors().find(|a| a.file_name().is_some_and(|n| n.eq_ignore_ascii_case(within))).and_then(Path::parent).map(Path::to_path_buf)
}

fn inside(p: &Path, dir: &Path) -> bool {
    let low = |p: &Path| p.to_string_lossy().replace('\\', "/").to_lowercase();
    low(p).starts_with(&format!("{}/", low(dir).trim_end_matches('/')))
}

/// Whether a program or library may hold the code of a file. Asking each of
/// Unreal's hundreds would read gigabytes of symbols.
fn may_hold(image: &Path, file: &Path, root: &Path) -> bool {
    let Some(from) = owner(image, "Binaries") else { return inside(image, root) };
    if !inside(file, &from) {
        return false;
    }
    if !from.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Engine")) {
        return true;
    }
    // Engine/Source/Runtime/Core/Private/X.cpp is in UnrealEditor-Core.dll.
    let stem = image.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
    file.ancestors().skip(1).filter_map(Path::file_name).any(|d| stem.split('-').skip(1).any(|s| d.eq_ignore_ascii_case(s)))
}

/// Stands for the value of what was optimised away.
const UNKNOWN: &str = "not available here";

fn unescape(t: &str) -> String {
    t.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&")
}

/// A variable, the names around it and its own, and the command that lists
/// what is inside.
#[derive(Debug, PartialEq)]
struct Row {
    var: Var,
    path: String,
    command: Option<String>,
    /// How to write to it.
    place: Option<String>,
    /// Its place in memory came with it, so it is a field.
    field: bool,
}

/// Reads one line of the engine's `dx`, such as
/// `[+0x008] <link cmd="dx -r1 (...)">next</link> : 0x7df6b6f878 [Type: Pt *]`.
fn row(line: &str) -> Option<Row> {
    let command = line.split_once("<link cmd=\"").and_then(|l| l.1.split_once('"')).map(|c| unescape(c.0)).filter(|c| c.starts_with("dx "));
    let (mut plain, mut tag) = (String::new(), false);
    for c in line.chars() {
        match c {
            '<' => tag = true,
            '>' if tag => tag = false,
            c if !tag => plain.push(c),
            _ => {}
        }
    }
    let plain = unescape(&plain);
    let mut rest = plain.trim();
    // Where it is in memory, for fields.
    let field = rest.starts_with("[+0x");
    if field {
        rest = rest.split_once("] ")?.1.trim_start();
    }
    let kind = rest.rfind("[Type: ").map_or("", |i| &rest[i..]);
    let left = rest[..rest.len() - kind.len()].trim_end();
    let (name, value) = left.split_once(" : ").unwrap_or((left.trim_end_matches(" :"), ""));
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    // At the first line of a function, or optimised away.
    let value = if value.contains("Value unavailable error") { UNKNOWN } else { value };
    let kind = kind.strip_prefix("[Type: ").map_or("", |k| k.trim_end().strip_suffix(']').unwrap_or(k));
    Some(Row { var: Var { name: name.into(), value: value.trim().into(), kind: kind.into(), depth: 0, open: command.is_some().then_some(false), fixed: true }, path: String::new(), command, place: None, field })
}

/// What the engine worked out for `dx -r0 expression`, or why it couldn't.
fn result(text: &str) -> Result<String, String> {
    // It explains at length what symbols are when it doesn't know a name.
    let text = text.lines().filter(|l| !l.starts_with("***") && !l.trim().is_empty()).collect::<Vec<_>>().join(" ");
    if let Some((_, why)) = text.split_once("Error: ") {
        return Err(unescape(why.trim()));
    }
    let text = unescape(&text);
    let text = text.rfind("[Type: ").map_or(text.as_str(), |i| &text[..i]);
    text.rsplit_once(" : ").map(|v| v.1.trim().to_owned()).ok_or_else(|| "It has no value".into())
}

/// Whether a value counts as true: `true`, `7`, `0x7ff0` or `Angry (1)`.
fn holds(value: &str) -> bool {
    let v = value.rsplit_once('(').map_or(value, |v| v.1.trim_end_matches(')'));
    !(v == "false" || v == "0x0" || v.parse::<f64>() == Ok(0.0))
}

/// The names in an expression that may stand for constants: not members of
/// something, functions or words of the language.
fn free_names(e: &str) -> Vec<std::ops::Range<usize>> {
    let (mut v, mut at, mut quote) = (vec![], 0, None);
    let word = |c: char| c.is_alphanumeric() || c == '_';
    while let Some(c) = e[at..].chars().next() {
        if quote.is_some() || c == '"' || c == '\'' {
            quote = if quote == Some(c) { None } else { quote.or(Some(c)) };
        } else if word(c) {
            let mut end = at + e[at..].find(|c| !word(c)).unwrap_or(e.len() - at);
            while let Some(rest) = e[end..].strip_prefix("::").filter(|r| r.starts_with(word)) {
                end += 2 + rest.find(|c| !word(c)).unwrap_or(rest.len());
            }
            let before = e[..at].trim_end();
            if !c.is_ascii_digit() && !before.ends_with('.') && !before.ends_with("->") && !e[end..].trim_start().starts_with('(') && !["this", "true", "false"].contains(&&e[at..end]) {
                v.push(at..end);
            }
            at = end;
            continue;
        }
        at += c.len_utf8();
    }
    v
}

/// What a command lists, and what goes between it and one of its parts.
fn whole(command: &str, kind: &str) -> Option<(String, &'static str)> {
    let w = &command[command.find('(')?..];
    Some(match w {
        _ if w.starts_with("(*") => (w.to_owned(), "."),
        // One that is referred to is listed as a pointer.
        _ if kind.ends_with('&') => (format!("(*{w})"), "."),
        _ => (w.to_owned(), "->"),
    })
}

/// Lists what an array of Unreal holds, for when the engine can't: it doesn't
/// understand all that Unreal's own description of them says.
fn elements(command: &str, var: &Var) -> Option<String> {
    let inner = var.kind.strip_prefix("TArray<").filter(|k| k.contains("DefaultAllocator"))?;
    let mut depth = 0;
    let end = inner.find(|c| {
        depth += (c == '<') as i32 - (c == '>') as i32;
        c == ',' && depth == 0
    })?;
    let n: usize = var.value.split_once("Num=")?.1.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
    let (whole, link) = whole(command, &var.kind)?;
    (n > 0).then(|| format!("dx -r1 (({} *){whole}{link}AllocatorInstance.Data),{}", &inner[..end], n.min(100)))
}

/// How to write to a variable inside of another one, which is of type `kind`
/// and listed by `command`.
fn place_in(command: &str, kind: &str, r: &Row) -> Option<String> {
    let (whole, link) = whole(command, kind)?;
    let name = &r.var.name;
    if r.field {
        return Some(format!("{whole}{link}{name}"));
    }
    let n = name.strip_prefix('[')?.strip_suffix(']')?.parse::<usize>().ok()?;
    // The engine only shows what these hold, so it has to be told where that is.
    if kind.starts_with("TArray<") {
        return Some(format!("(({} *){whole}{link}AllocatorInstance.Data)[{n}]", r.var.kind));
    }
    if kind.starts_with("std::vector<") {
        return Some(format!("{whole}{link}_Mypair._Myval2._Myfirst[{n}]"));
    }
    Some(format!("{whole}[{n}]"))
}

/// The indented lines. The first is about the whole itself.
fn rows(text: &str, depth: usize, within: &str, place: impl Fn(&Row) -> Option<String>) -> Vec<Row> {
    text.lines()
        .filter(|l| l.starts_with("    "))
        .filter_map(row)
        .map(|mut r| {
            r.var.depth = depth;
            r.path = format!("{within}\n{}", r.var.name);
            // Something with parts has no value of its own.
            let plain = (r.var.open.is_none() || r.var.kind.ends_with('*')) && !r.var.value.is_empty() && r.var.value != UNKNOWN;
            r.place = place(&r).filter(|_| plain);
            r.var.fixed = r.place.is_none();
            r
        })
        .collect()
}

#[cfg(windows)]
#[allow(non_snake_case)]
mod imp {
    use super::*;
    use std::{
        cell::{Cell, RefCell},
        collections::{HashMap, HashSet},
        ffi::c_void,
        io::Read,
        os::windows::process::CommandExt,
        process::{Child, Stdio},
        ptr::null_mut,
        sync::mpsc::Receiver,
    };

    type P = *mut c_void;
    #[repr(C)]
    #[derive(PartialEq)]
    struct Guid(u32, u16, u16, [u8; 8]);
    const CLIENT: Guid = Guid(0xe3acb9d7, 0x7ec2, 0x4f0c, [0xa0, 0xda, 0xe8, 0x1e, 0x0c, 0xbb, 0xe6, 0x28]);
    const CONTROL: Guid = Guid(0x94e60ce9, 0x9b41, 0x4b19, [0x9f, 0xc0, 0x6d, 0x9e, 0xb3, 0x52, 0x72, 0xb3]);
    const SYMBOLS: Guid = Guid(0xf02fbecc, 0x50ac, 0x4f36, [0x9a, 0xd9, 0xc9, 0x75, 0xe8, 0xf3, 0x2f, 0xf8]);
    const OBJECTS: Guid = Guid(0x6b86fe2c, 0x2c4f, 0x4f0c, [0x9d, 0xa2, 0x17, 0x43, 0x11, 0xac, 0xc3, 0x27]);

    // `sys` has one of them for a particular function.
    #[allow(clashing_extern_declarations)]
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryA(name: *const u8) -> P;
        fn GetProcAddress(library: P, name: *const u8) -> P;
        fn OpenThread(access: u32, inherit: i32, id: u32) -> P;
        fn GetThreadDescription(h: P, name: *mut *mut u16) -> i32;
        fn LocalFree(p: P) -> P;
        fn DebugBreakProcess(h: P) -> i32;
        fn QueryFullProcessImageNameW(h: P, flags: u32, name: *mut u16, len: *mut u32) -> i32;
        fn CloseHandle(h: P) -> i32;
    }

    /// Calls entry `n` of a COM object.
    macro_rules! com {
        ($p:expr, $n:expr $(, $a:expr => $t:ty)*) => {{
            let p: P = $p;
            let f: extern "system" fn(P $(, $t)*) -> i32 = std::mem::transmute(*(*p.cast::<*const *const c_void>()).add($n));
            f(p $(, $a)*)
        }};
    }

    const GO: i32 = 1;
    const GO_HANDLED: i32 = 2;
    const GO_NOT_HANDLED: i32 = 3;
    const BREAK: i32 = 6;
    const NO_CHANGE: i32 = 0;
    const ANY: u32 = u32::MAX;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    /// Text that a call writes into a buffer.
    fn text(f: impl FnOnce(*mut u16, u32, *mut u32) -> i32) -> Option<String> {
        let (mut b, mut n) = (vec![0u16; 2048], 0);
        let ok = f(b.as_mut_ptr(), b.len() as u32, &mut n) >= 0;
        let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
        ok.then(|| String::from_utf16_lossy(&b[..end]))
    }

    unsafe fn read_wide(p: *const u16) -> String {
        if p.is_null() {
            return String::new();
        }
        // SAFETY: the engine passes null-terminated text.
        unsafe {
            let n = (0..).take_while(|i| *p.add(*i) != 0).count();
            String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
        }
    }

    #[derive(Clone, PartialEq)]
    enum Why {
        Step,
        /// The numbers of all that are at this place.
        Breakpoint(Vec<u32>),
        /// The program has a breakpoint in its own code, or we interrupted it.
        Int3(u64),
        Exception(String),
        Module,
    }

    /// What the engine told us in the last wait.
    struct Seen {
        why: RefCell<Why>,
        modules: RefCell<Vec<(u64, PathBuf)>>,
        fresh: RefCell<Vec<(u64, PathBuf)>>,
        exit: Cell<Option<u32>>,
        /// Whether a new module could matter.
        wanted: RefCell<Vec<Place>>,
        root: PathBuf,
        /// The Engine folder of Unreal.
        engine: Option<PathBuf>,
        tell: Box<dyn Fn(News)>,
        /// Text of our own commands, while one is caught.
        caught: RefCell<Option<String>>,
    }

    impl Seen {
        fn holds(&self, image: &Path, file: &Path) -> bool {
            self.modules.borrow().first().is_some_and(|m| m.1 == image) || may_hold(image, file, &self.root)
        }
        fn module(&self, base: u64, image: String) -> i32 {
            let image = PathBuf::from(image);
            self.modules.borrow_mut().push((base, image.clone()));
            let wanted = self.wanted.borrow().iter().any(|b| self.holds(&image, &b.0));
            self.fresh.borrow_mut().push((base, image));
            if wanted {
                *self.why.borrow_mut() = Why::Module;
                return BREAK;
            }
            NO_CHANGE
        }
    }

    /// An object the engine calls. It lives as long as the session.
    #[repr(C)]
    struct Hook {
        table: *const P,
        seen: *const Seen,
        /// For events, not for output.
        events: bool,
    }
    unsafe fn seen<'a>(p: P) -> &'a Seen {
        // SAFETY: only given to the engine as a `Hook`, see `run`.
        unsafe { &*(*p.cast::<Hook>()).seen }
    }
    /// The engine asks for other versions with longer tables too, which these
    /// are not.
    extern "system" fn query(p: P, id: *const Guid, out: *mut P) -> i32 {
        const UNKNOWN: Guid = Guid(0, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
        const EVENTS: Guid = Guid(0x0690e046, 0x9c23, 0x45ac, [0xa0, 0x4f, 0x98, 0x7a, 0xc2, 0x9a, 0xd0, 0xd3]);
        const OUTPUT: Guid = Guid(0x4c7fd663, 0xc394, 0x4e26, [0x8e, 0xf1, 0x34, 0xad, 0x5e, 0xd3, 0x76, 0x4c]);
        const OUTPUT2: Guid = Guid(0x67721fe9, 0x56d2, 0x4a44, [0xa3, 0x25, 0x2b, 0x65, 0x51, 0x3c, 0xe6, 0xeb]);
        // SAFETY: `p` is a `Hook`; the engine passes an id and a place for
        // the answer.
        unsafe {
            let known = *id == UNKNOWN || if (*p.cast::<Hook>()).events { *id == EVENTS } else { *id == OUTPUT || *id == OUTPUT2 };
            *out = if known { p } else { null_mut() };
            if known { 0 } else { 0x8000_4002u32 as i32 }
        }
    }
    extern "system" fn count(_: P) -> u32 {
        1
    }
    extern "system" fn interest(_: P, mask: *mut u32) -> i32 {
        // Breakpoints, exceptions, processes coming and going, modules.
        // SAFETY: a place for one number.
        unsafe { *mask = 0x1 | 0x2 | 0x10 | 0x20 | 0x40 };
        0
    }
    extern "system" fn on_breakpoint(p: P, b: P) -> i32 {
        // SAFETY: see `seen`; the engine passes one of its breakpoints.
        unsafe {
            let mut id = 0u32;
            com!(b, 3, &mut id => *mut u32);
            let mut why = seen(p).why.borrow_mut();
            match &mut *why {
                Why::Breakpoint(v) => v.push(id),
                _ => *why = Why::Breakpoint(vec![id]),
            }
        }
        BREAK
    }
    extern "system" fn on_exception(p: P, record: *const u64, first: u32) -> i32 {
        // SAFETY: an EXCEPTION_RECORD64: code, record, address, count, details.
        let (code, address, kind, at) = unsafe { (*record as u32, *record.add(2), *record.add(4), *record.add(5)) };
        let name = match code {
            0x8000_0003 => {
                // SAFETY: see `seen`.
                unsafe { *seen(p).why.borrow_mut() = Why::Int3(address) };
                return BREAK;
            }
            0xC000_0005 => format!("Access violation: {} address 0x{at:x}", ["reading", "writing"].get(kind as usize).unwrap_or(&"running")),
            0xC000_00FD => "Stack overflow".into(),
            0xC000_0094 => "Division by zero".into(),
            0xC000_001D => "Illegal instruction".into(),
            // C++ exceptions and the like are the program's own business
            // unless nobody handles them.
            _ if first != 0 => return GO_NOT_HANDLED,
            0xE06D_7363 => "C++ exception that nothing handles".into(),
            0xC000_0409 => "The program gave up (abort)".into(),
            _ => format!("Exception 0x{code:08x}"),
        };
        // SAFETY: see `seen`.
        unsafe { *seen(p).why.borrow_mut() = Why::Exception(name) };
        BREAK
    }
    extern "system" fn on_process(p: P, _: u64, _: u64, base: u64, _: u32, _: *const u16, image: *const u16, _: u32, _: u32, _: u64, _: u64, _: u64) -> i32 {
        // Always a stop, to get ready. Not one to show, breakpoints or not.
        // SAFETY: see `seen` and `read_wide`.
        unsafe {
            seen(p).module(base, read_wide(image));
            *seen(p).why.borrow_mut() = Why::Module;
        }
        BREAK
    }
    extern "system" fn on_exit(p: P, code: u32) -> i32 {
        // SAFETY: see `seen`.
        unsafe { seen(p).exit.set(Some(code)) };
        NO_CHANGE
    }
    extern "system" fn on_module(p: P, _: u64, base: u64, _: u32, _: *const u16, image: *const u16, _: u32, _: u32) -> i32 {
        // SAFETY: see `seen` and `read_wide`.
        unsafe { seen(p).module(base, read_wide(image)) }
    }
    /// For events we didn't ask for. More arguments than declared are fine
    /// here, because the caller cleans them up.
    extern "system" fn other(_: P) -> i32 {
        NO_CHANGE
    }
    /// Which kinds of text we take: plain and with links.
    extern "system" fn formats(_: P, mask: *mut u32) -> i32 {
        // SAFETY: a place for one number.
        unsafe { *mask = 6 };
        0
    }
    extern "system" fn on_output(p: P, mask: u32, t: *const u16) -> i32 {
        on_text(p, 0, 0, mask as u64, t)
    }
    extern "system" fn on_text(p: P, format: u32, _: u32, mask: u64, t: *const u16) -> i32 {
        // SAFETY: see `seen` and `read_wide`.
        let (s, t) = unsafe { (seen(p), read_wide(t)) };
        if mask & 0x80 != 0 {
            (s.tell)(News::Text(if format == 1 { unescape(&t) } else { t }));
        } else if let Some(c) = s.caught.borrow_mut().as_mut() {
            *c += &if format == 1 { t } else { t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;") };
        }
        0
    }

    fn when(points: &[Point]) -> HashMap<Place, String> {
        points.iter().filter(|p| !p.when.trim().is_empty()).map(|p| (p.at.clone(), p.when.trim().to_owned())).collect()
    }

    struct Engine<'a> {
        client: P,
        control: P,
        symbols: P,
        objects: P,
        seen: &'a Seen,
        /// Breakpoint -> number in the engine and real line.
        set: HashMap<Place, Vec<(u32, usize)>>,
        told: Vec<(Place, usize)>,
        /// The conditions of those that have one.
        when: HashMap<Place, String>,
        /// Conditions with the constants in them worked out.
        ready: HashMap<String, String>,
        /// The thread and the frame a step began in.
        step: Option<(u32, u64)>,
        /// The frame whose variables are listed.
        shown: usize,
        /// Folders where symbols are looked for.
        beside: Vec<PathBuf>,
        /// Names of open variables with those around them, so that they stay
        /// open after a step.
        open: HashSet<String>,
        rows: Vec<Row>,
    }

    // SAFETY (all of the below): entry numbers and types are those of
    // `dbgeng.h`; buffers outlive the calls and match their stated sizes.
    impl Engine<'_> {
        fn execute(&self, command: &str) -> String {
            *self.seen.caught.borrow_mut() = Some(String::new());
            unsafe {
                com!(self.client, 47);
                com!(self.control, 133, 0 => u32, wide(command).as_ptr() => *const u16, 2 => u32);
                com!(self.client, 47);
            }
            self.seen.caught.borrow_mut().take().unwrap_or_default()
        }

        fn line(&self, at: u64) -> Option<Place> {
            let mut n = 0u32;
            let file = text(|b, len, out| unsafe { com!(self.symbols, 63, at => u64, &mut n => *mut u32, b => *mut u16, len => u32, out => *mut u32, null_mut() => *mut u64) })?;
            (n > 0).then(|| (self.here(file), n as usize - 1))
        }

        /// Where a file of Unreal is on this computer. Its symbols name the one
        /// it was built on.
        fn here(&self, file: String) -> PathBuf {
            let inner = [r"\Engine\Source\", r"\Engine\Plugins\"].iter().find_map(|p| file.find(p)).map(|i| &file[i + r"\Engine\".len()..]);
            let local = inner.zip(self.seen.engine.as_ref()).map(|(f, e)| e.join(f)).filter(|f| f.is_file());
            local.unwrap_or_else(|| file.into())
        }

        fn name(&self, at: u64) -> String {
            text(|b, len, out| unsafe { com!(self.symbols, 60, at => u64, b => *mut u16, len => u32, out => *mut u32, null_mut() => *mut u64) }).unwrap_or_else(|| format!("0x{at:x}"))
        }

        fn place(&mut self, p: &Place, base: u64) {
            let Some(module) = text(|b, len, out| unsafe { com!(self.symbols, 89, 0 => u32, ANY => u32, base => u64, b => *mut u16, len => u32, out => *mut u32) }) else { return };
            // The engine only knows files by names with backslashes.
            let mut names = vec![p.0.display().to_string().replace('/', "\\")];
            // And those of Unreal by where Epic builds it.
            if let Some(f) = self.seen.engine.as_ref().filter(|e| inside(&p.0, e)).and_then(|e| names[0].get(e.as_os_str().len()..)) {
                names.push(format!(r"D:\build\++UE5\Sync\Engine{f}"));
            }
            let (mut found, mut n) = (vec![[0u64; 8]; 64], 0u32);
            // Asking for any name in it loads this one's symbols.
            self.name(base + 0x1000);
            // 1 = don't load those of all others to look there too. 4 | 8 = a
            // line without code belongs to the next one that has some.
            let ok = names.iter().any(|f| {
                let file = wide(&format!("{module}!{f}"));
                unsafe { com!(self.symbols, 121, p.1 as u32 + 1 => u32, file.as_ptr() => *const u16, 1 | 4 | 8 => u32, found.as_mut_ptr() => *mut [u64; 8], 64 => u32, &mut n => *mut u32) >= 0 && n > 0 }
            });
            if !ok {
                return;
            }
            // A DEBUG_SYMBOL_SOURCE_ENTRY has the address second and the line
            // at byte 44. A loop is in there twice, a template many times.
            let mut starts: HashMap<String, (u64, usize)> = HashMap::new();
            for (at, line) in found.iter().take(n as usize).filter(|f| f[0] == base).map(|f| (f[1], (f[5] >> 32) as usize - 1)).filter(|f| f.1 < p.1 + 12) {
                let name = self.name(at);
                let name = name.rsplit_once("+0x").map_or(name.as_str(), |n| n.0).to_string();
                let s = starts.entry(name).or_insert((at, line));
                *s = (*s).min((at, line));
            }
            for (at, line) in starts.into_values() {
                unsafe {
                    let (mut b, mut id) = (null_mut(), 0u32);
                    if com!(self.control, 137, 0 => u32, ANY => u32, &mut b => *mut P) < 0 {
                        return;
                    }
                    com!(b, 11, at => u64);
                    com!(b, 7, 4 => u32);
                    com!(b, 3, &mut id => *mut u32);
                    self.set.entry(p.clone()).or_default().push((id, line));
                }
            }
        }

        /// The engine only tells the program's name without its folder.
        fn name_program(&self, process: P) {
            let (mut b, mut n) = ([0u16; 1024], 1024);
            if unsafe { QueryFullProcessImageNameW(process, 0, b.as_mut_ptr(), &mut n) } == 0 {
                return;
            }
            let path = PathBuf::from(String::from_utf16_lossy(&b[..n as usize]));
            for list in [&self.seen.modules, &self.seen.fresh] {
                if let Some(m) = list.borrow_mut().first_mut() {
                    m.1 = path.clone();
                }
            }
        }

        /// Some programs only know the name of their symbols (Rust's do), so
        /// those next to them count.
        fn look_beside(&mut self, image: &Path) {
            let Some(dir) = image.parent().filter(|d| !self.beside.iter().any(|b| b == d)) else { return };
            unsafe { com!(self.symbols, 78, wide(&dir.display().to_string()).as_ptr() => *const u16) };
            self.beside.push(dir.into());
        }

        /// Breakpoints in modules that just came.
        fn place_new(&mut self) {
            let fresh = std::mem::take(&mut *self.seen.fresh.borrow_mut());
            let wanted = self.seen.wanted.borrow().clone();
            for (base, image) in fresh {
                if self.beside.is_empty() || wanted.iter().any(|p| self.seen.holds(&image, &p.0)) {
                    self.look_beside(&image);
                }
                for p in wanted.iter().filter(|p| self.seen.holds(&image, &p.0)) {
                    self.place(p, base);
                }
            }
            self.tell_set();
        }

        fn change(&mut self, want: Vec<Point>) {
            self.when = when(&want);
            let want: Vec<Place> = want.into_iter().map(|p| p.at).collect();
            for (_, ids) in self.set.extract_if(|p, _| !want.contains(p)) {
                for (id, _) in ids {
                    let mut b = null_mut();
                    unsafe {
                        if com!(self.control, 136, id => u32, &mut b => *mut P) >= 0 {
                            com!(self.control, 138, b => P);
                        }
                    }
                }
            }
            let old = std::mem::replace(&mut *self.seen.wanted.borrow_mut(), want.clone());
            let modules = self.seen.modules.borrow().clone();
            for p in want.iter().filter(|p| !old.contains(p)) {
                for (base, _) in modules.iter().filter(|m| self.seen.holds(&m.1, &p.0)) {
                    self.place(p, *base);
                }
            }
            self.tell_set();
        }

        fn tell_set(&mut self) {
            let mut now: Vec<(Place, usize)> = self.set.iter().filter_map(|(p, v)| Some((p.clone(), v.first()?.1))).collect();
            now.sort();
            if now != self.told {
                self.told = now.clone();
                (self.seen.tell)(News::Set(now));
            }
        }

        fn go(&self, how: i32) {
            unsafe { com!(self.control, 50, how as u32 => u32) };
            *self.seen.why.borrow_mut() = Why::Step;
        }

        fn thread(&self) -> u32 {
            let mut id = 0;
            unsafe { com!(self.objects, 5, &mut id => *mut u32) };
            id
        }

        fn threads(&self) -> Vec<(u32, String)> {
            let mut n = 0u32;
            unsafe { com!(self.objects, 9, &mut n => *mut u32) };
            let (mut ids, mut system) = (vec![0u32; n as usize], vec![0u32; n as usize]);
            unsafe { com!(self.objects, 11, 0 => u32, n => u32, ids.as_mut_ptr() => *mut u32, system.as_mut_ptr() => *mut u32) };
            ids.into_iter().zip(system).map(|(id, s)| (id, thread_name(s).unwrap_or_else(|| if id == 0 { "Main thread".into() } else { format!("Thread {s}") }))).collect()
        }

        fn stack(&mut self) {
            // A DEBUG_STACK_FRAME is 16 numbers of 8 bytes.
            let (mut f, mut n) = (vec![[0u64; 16]; 128], 0u32);
            unsafe { com!(self.control, 31, 0 => u64, 0 => u64, 0 => u64, f.as_mut_ptr() => *mut [u64; 16], 128 => u32, &mut n => *mut u32) };
            f.truncate(n as usize);
            // Callers continue after the call, which may be on the next line.
            let list = f.iter().enumerate().map(|(i, f)| Frame { name: self.name(f[0]), place: self.line(f[0] - (i > 0) as u64) }).collect();
            (self.seen.tell)(News::Stack(list));
        }

        fn frame(&mut self, n: usize) {
            self.shown = n;
            unsafe { com!(self.symbols, 100, n as u32 => u32) };
            self.rows = [r"dx -r1 @$curframe.Parameters", r"dx -r1 @$curframe.LocalVariables"].iter().flat_map(|c| rows(&self.execute(c), 0, "", |r| Some(r.var.name.clone()))).collect();
            self.rows.sort_by_key(|r| r.var.name != "this");
            // Opens what was open before.
            let mut i = 0;
            while i < self.rows.len() && !self.open.is_empty() {
                if self.open.contains(&self.rows[i].path) {
                    self.unfold(i);
                }
                i += 1;
            }
            self.vars();
        }

        fn vars(&self) {
            (self.seen.tell)(News::Vars(self.rows.iter().map(|r| r.var.clone()).collect()));
        }

        fn unfold(&mut self, i: usize) {
            let Row { var, path, command: Some(c), .. } = &self.rows[i] else { return };
            let list = |command: &str| rows(&self.execute(command), var.depth + 1, path, |r| place_in(c, &var.kind, r));
            let mut inner = list(c);
            if !inner.iter().any(|r| r.var.name == "[0]")
                && let Some(more) = elements(c, var)
            {
                inner.extend(list(&more));
            }
            self.rows[i].var.open = Some(true);
            self.rows.splice(i + 1..i + 1, inner);
        }

        fn expand(&mut self, i: usize) {
            let Some(r) = self.rows.get_mut(i) else { return };
            if r.var.open == Some(true) {
                r.var.open = Some(false);
                self.open.remove(&r.path);
                let depth = r.var.depth;
                let n = self.rows[i + 1..].iter().take_while(|r| r.var.depth > depth).count();
                self.rows.drain(i + 1..i + 1 + n);
            } else {
                self.open.insert(r.path.clone());
                self.unfold(i);
            }
            self.vars();
        }

        fn look(&self, e: String) {
            // Only names: anything else could be a command.
            let plain = e.chars().all(|c| c.is_alphanumeric() || "_.:->[]*& ".contains(c));
            let found = plain.then(|| self.execute(&format!("dx -r0 {e}"))).and_then(|t| row(t.lines().next()?)).map(|r| r.var).filter(|v| v.name == e);
            (self.seen.tell)(News::Look(e, found));
        }

        fn work_out(&self, e: &str) -> Result<String, String> {
            result(&self.execute(&format!("dx -r0 {e}")))
        }

        /// Whether one of these breakpoints has no condition or one that is true.
        fn stops(&mut self, ids: &[u32]) -> Result<bool, String> {
            for id in ids {
                let Some((place, _)) = self.set.iter().find(|s| s.1.iter().any(|x| x.0 == *id)) else { return Ok(true) };
                let Some(when) = self.when.get(place) else { return Ok(true) };
                if let Some(why) = unfit(when, false) {
                    return Err(why.into());
                }
                let e = match self.ready.get(when) {
                    Some(e) => e.clone(),
                    None => {
                        let e = self.constants(when);
                        self.ready.insert(when.clone(), e.clone());
                        e
                    }
                };
                if holds(&self.work_out(&format!("({e})"))?) {
                    return Ok(true);
                }
            }
            Ok(false)
        }

        /// Puts numbers in place of names such as `EMood::Angry`. Finding those
        /// takes so long that a program which often comes by would crawl.
        fn constants(&self, e: &str) -> String {
            let mut out = e.to_owned();
            for r in free_names(e).into_iter().rev() {
                let name = &e[r.clone()];
                if name == "nullptr" || name == "NULL" {
                    out.replace_range(r, "0");
                } else if let Ok(v) = self.work_out(name)
                    && let Some((own, n)) = v.strip_suffix(')').and_then(|v| v.rsplit_once(" ("))
                    // A variable of that type shows the name of its value instead.
                    && own.rsplit("::").next() == name.rsplit("::").next()
                    && n.parse::<i64>().is_ok()
                {
                    out.replace_range(r, n);
                }
            }
            out
        }

        fn give(&mut self, i: usize, text: &str) {
            let Some((place, kind)) = self.rows.get(i).and_then(|r| Some((r.place.clone()?, r.var.kind.clone()))) else { return };
            let text = match text.trim() {
                "nullptr" | "NULL" => "0",
                t => t,
            };
            let mut done = match unfit(text, true) {
                Some(why) => Err(why.to_owned()),
                None => self.work_out(&format!("{place} = {text}")),
            };
            // The name of a value alone is enough for an enum.
            if done.is_err() && text.starts_with(|c: char| c.is_alphabetic()) && text.chars().all(|c| c.is_alphanumeric() || c == '_') {
                done = self.work_out(&format!("{place} = {kind}::{text}")).or(done);
            }
            if let Err(why) = done {
                (self.seen.tell)(News::Note(format!("Can't change it: {why}")));
            }
            self.frame(self.shown);
        }

        /// The thread and the frame it stands in.
        fn standing(&self) -> (u32, u64) {
            let (mut f, mut n) = ([[0u64; 16]; 1], 0u32);
            unsafe { com!(self.control, 31, 0 => u64, 0 => u64, 0 => u64, f.as_mut_ptr() => *mut [u64; 16], 1 => u32, &mut n => *mut u32) };
            (self.thread(), f[0][2])
        }

        /// Shows where it stands.
        fn paused(&mut self, why: String) {
            (self.seen.tell)(News::Paused { why, threads: self.threads(), thread: self.thread() });
            self.stack();
            self.frame(0);
        }
    }

    fn thread_name(id: u32) -> Option<String> {
        // SAFETY: the handle is closed and the name freed once.
        unsafe {
            // 0x800 = only ask for what everyone may know.
            let h = OpenThread(0x800, 0, id);
            if h.is_null() {
                return None;
            }
            let mut p = null_mut();
            let ok = GetThreadDescription(h, &mut p) >= 0;
            CloseHandle(h);
            let s = ok.then(|| read_wide(p));
            LocalFree(p.cast());
            s.filter(|s| !s.is_empty())
        }
    }

    /// Passes on what the program writes, whole lines at a time, so no letter
    /// is cut in two.
    fn pass_on(mut from: impl Read + Send + 'static, tell: impl Fn(News) + Send + 'static) -> JoinHandle<()> {
        std::thread::spawn(move || {
            let (mut b, mut rest) = ([0; 8192], vec![]);
            while let Ok(n @ 1..) = from.read(&mut b) {
                rest.extend_from_slice(&b[..n]);
                if let Some(end) = rest.iter().rposition(|b| *b == b'\n') {
                    let done: Vec<u8> = rest.drain(..=end).collect();
                    tell(News::Text(String::from_utf8_lossy(&done).into_owned()));
                }
            }
            if !rest.is_empty() {
                tell(News::Text(String::from_utf8_lossy(&rest).into_owned()));
            }
        })
    }

    /// Starts the program, but not yet its first instruction.
    fn hold(program: &Path, args: &[String], dir: &Path, env: &[(String, String)]) -> Result<Child, String> {
        let mut c = crate::project::command(program);
        // Under a debugger Windows checks every allocation, which makes a big
        // program crawl. The variable turns that off.
        c.args(args).current_dir(dir).envs(env.iter().cloned()).env("_NO_DEBUG_HEAP", "1").stdout(Stdio::piped()).stderr(Stdio::piped());
        // 4 = suspended, the other as in `command`: no console window.
        c.creation_flags(0x0800_0004);
        c.spawn().map_err(|e| format!("Can't run {}: {e}", program.display()))
    }

    pub fn run(start: Start, root: PathBuf, natvis: Vec<PathBuf>, breakpoints: Vec<Point>, orders: &Receiver<Order>, tell: &(impl Fn(News) + Send + Clone + 'static)) -> Result<(), String> {
        let bad = |what: &str, code: i32| format!("{what} (0x{code:08x})");
        let t = tell.clone();
        let seen = Seen {
            why: RefCell::new(Why::Step),
            modules: RefCell::default(),
            fresh: RefCell::default(),
            exit: Cell::new(None),
            wanted: RefCell::new(breakpoints.iter().map(|p| p.at.clone()).collect()),
            root,
            engine: natvis.iter().find_map(|n| owner(n, "Extras")),
            tell: Box::new(t),
            caught: RefCell::default(),
        };
        let o = other as *const () as P;
        let events: [P; 17] = [query as *const () as P, count as *const () as P, count as *const () as P, interest as *const () as P, on_breakpoint as *const () as P, on_exception as *const () as P, o, o, on_process as *const () as P, on_exit as *const () as P, on_module as *const () as P, o, o, o, o, o, o];
        let output: [P; 6] = [query as *const () as P, count as *const () as P, count as *const () as P, on_output as *const () as P, formats as *const () as P, on_text as *const () as P];
        let (events, output) = (Hook { table: events.as_ptr(), seen: &seen, events: true }, Hook { table: output.as_ptr(), seen: &seen, events: false });

        // SAFETY: see `Engine`. The hooks are taken away before they go.
        unsafe {
            let library = LoadLibraryA(c"dbgeng.dll".as_ptr().cast());
            let create = if library.is_null() { null_mut() } else { GetProcAddress(library, c"DebugCreate".as_ptr().cast()) };
            if create.is_null() {
                return Err("Windows' debug engine (dbgeng.dll) is missing".into());
            }
            let create: extern "system" fn(*const Guid, *mut P) -> i32 = std::mem::transmute(create);
            let (mut client, mut control, mut symbols, mut objects) = (null_mut(), null_mut(), null_mut(), null_mut());
            let r = create(&CLIENT, &mut client);
            if r < 0 {
                return Err(bad("The debug engine doesn't start", r));
            }
            for (id, to) in [(&CONTROL, &mut control), (&SYMBOLS, &mut symbols), (&OBJECTS, &mut objects)] {
                if com!(client, 0, id => *const Guid, to => *mut P) < 0 {
                    return Err("The debug engine of this Windows is too old".into());
                }
            }
            com!(client, 80, (&raw const events).cast_mut().cast() => P);
            com!(client, 74, (&raw const output).cast_mut().cast() => P);
            let mut e = Engine { client, control, symbols, objects, seen: &seen, set: HashMap::new(), told: vec![], when: when(&breakpoints), ready: HashMap::new(), step: None, shown: 0, beside: vec![], open: HashSet::new(), rows: vec![] };
            // Read lines, load symbols late, and not all of them to find a name
            // that doesn't exist. No windows that ask, any case.
            com!(symbols, 4, 0x10 | 0x4 | 0x200 | 0x100 | 0x2 | 0x1 => u32);
            // Symbols are where the build left them, see `beside`. Otherwise it
            // would ask Microsoft's server.
            com!(symbols, 77, wide(".").as_ptr() => *const u16);
            let (mut child, mut readers) = (None, vec![]);
            // 8 | 16 = without a stop of its own, and it was suspended.
            let (pid, how) = match &start {
                Start::Attach(pid) => (*pid, 0u32),
                Start::Run { program, args, dir, env, .. } => {
                    let mut c = hold(program, args, dir, env)?;
                    readers.extend(c.stdout.take().map(|o| pass_on(o, tell.clone())));
                    readers.extend(c.stderr.take().map(|o| pass_on(o, tell.clone())));
                    (child.insert(c).id(), 8 | 16)
                }
            };
            let r = com!(client, 12, 0 => u64, pid => u32, how => u32);
            if r < 0 {
                if let Some(c) = &mut child {
                    let _ = c.kill();
                }
                return Err(bad("Can't debug that program", r));
            }
            // Whether it goes on if Codex crashes.
            if !matches!(start, Start::Run { keep: false, .. }) {
                com!(client, 16, 1 => u32);
            }
            e.work(orders, natvis, matches!(start, Start::Attach(_)));
            com!(client, 80, null_mut() => P);
            com!(client, 74, null_mut() => P);
            for p in [objects, symbols, control, client] {
                com!(p, 2);
            }
            // The last it wrote comes first. Something it started may still
            // hold the other end, so not forever.
            for _ in 0..50 {
                if seen.exit.get().is_none() || readers.iter().all(|r| r.is_finished()) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        tell(News::Ended(seen.exit.get()));
        Ok(())
    }

    impl Engine<'_> {
        fn work(&mut self, orders: &Receiver<Order>, natvis: Vec<PathBuf>, attached: bool) {
            // Orders that came while it ran and need it to stand still.
            let mut waiting: Vec<Order> = vec![];
            let (mut process, mut loading) = (0u64, !attached);
            let (mut first, mut asked, mut pause, mut into, mut out) = (true, false, false, false, false);
            loop {
                let r = unsafe { com!(self.control, 93, 0 => u32, 30 => u32) };
                if r < 0 {
                    break;
                }
                if r == 1 {
                    unsafe { com!(self.client, 47) };
                    waiting.extend(orders.try_iter());
                    pause |= waiting.contains(&Order::Pause);
                    if (pause || !waiting.is_empty()) && !asked {
                        asked = true;
                        unsafe { DebugBreakProcess(process as P) };
                    }
                    continue;
                }
                if std::mem::take(&mut first) {
                    let mut pid = 0;
                    unsafe {
                        com!(self.objects, 27, &mut pid => *mut u32);
                        // Only told while it stands still.
                        com!(self.objects, 29, &mut process => *mut u64);
                    }
                    self.name_program(process as P);
                    (self.seen.tell)(News::Started(pid));
                    // Steps go by line, not by instruction.
                    self.execute("l+t");
                    unsafe { com!(self.control, 52, 0 => u32) };
                    // Lists with links, which say how to get at what is inside.
                    unsafe { com!(self.control, 54, 0x40000 => u32) };
                    for n in &natvis {
                        self.execute(&format!(".nvload \"{}\"", n.display().to_string().replace('/', "\\")));
                    }
                    if attached {
                        self.place_new();
                        self.tell_running(GO_HANDLED);
                        continue;
                    }
                }
                let mut why = self.seen.why.replace(Why::Step);
                // It may stop so often that there is never time to wait.
                waiting.extend(orders.try_iter());
                pause |= waiting.contains(&Order::Pause);
                if !self.seen.fresh.borrow().is_empty() {
                    self.place_new();
                }
                let mut ended = false;
                for o in std::mem::take(&mut waiting) {
                    match o {
                        Order::Breakpoints(v) => self.change(v),
                        Order::Stop | Order::Detach => {
                            self.end(o == Order::Stop);
                            ended = true;
                        }
                        _ => {}
                    }
                }
                if ended {
                    break;
                }
                let how = match &why {
                    Why::Exception(_) => GO_NOT_HANDLED,
                    Why::Int3(_) => GO_HANDLED,
                    _ => GO,
                };
                let within = if let Why::Int3(at) = why { self.name(at) } else { String::new() };
                // Windows stops each program once while it loads.
                if within.starts_with("ntdll!") && std::mem::take(&mut loading) && !within.contains("DbgBreakPoint") {
                    self.go(how);
                    continue;
                }
                let ours = within.contains("DbgBreakPoint");
                if ours {
                    asked = false;
                    if !std::mem::take(&mut pause) {
                        self.go(how);
                        continue;
                    }
                    // The thread that did it is of no interest.
                    unsafe { com!(self.objects, 6, 0 => u32) };
                }
                if why == Why::Module {
                    self.go(GO);
                    continue;
                }
                let mut unclear = None;
                if let Why::Breakpoint(ids) = &why {
                    match self.stops(ids) {
                        Ok(true) => {}
                        Ok(false) if pause => why = Why::Int3(0),
                        // A step that ends on one is still a step.
                        Ok(false) if self.step.is_some_and(|(thread, frame)| (self.standing().0 == thread) && (into || self.standing().1 >= frame)) => why = Why::Step,
                        Ok(false) => {
                            // Like `g`, but goes on with a step.
                            self.execute("gc");
                            continue;
                        }
                        Err(e) => unclear = Some(e),
                    }
                }
                if into && why == Why::Step {
                    // Went into something without source: out again, and on to
                    // the next call or line.
                    if out || self.top().is_none() {
                        out = !out;
                        if out {
                            self.execute("gu");
                        } else {
                            self.go(5);
                        }
                        continue;
                    }
                }
                let ours = ours || why == Why::Int3(0);
                (into, out, pause) = (false, false, false);
                self.step = None;
                self.paused(match why {
                    Why::Exception(e) => e,
                    Why::Breakpoint(_) => unclear.map_or("Breakpoint".into(), |e| format!("The condition of this breakpoint can't be checked: {e}")),
                    Why::Int3(_) if !ours => "The program stopped itself (a failed check or ensure)".into(),
                    Why::Int3(_) => "Paused".into(),
                    _ => "Step".into(),
                });
                loop {
                    let Ok(o) = orders.recv() else { return self.end(false) };
                    if matches!(o, Order::Over | Order::Into | Order::Out) {
                        self.step = Some(self.standing());
                    }
                    match o {
                        Order::Go => break self.tell_running(how),
                        Order::Over => break self.tell_running(4),
                        Order::Into => {
                            into = true;
                            break self.tell_running(5);
                        }
                        Order::Out => {
                            (self.seen.tell)(News::Running);
                            self.execute("gu");
                            break;
                        }
                        Order::Stop | Order::Detach => return self.end(o == Order::Stop),
                        Order::Breakpoints(v) => self.change(v),
                        Order::Thread(id) => {
                            unsafe { com!(self.objects, 6, id => u32) };
                            self.stack();
                            self.frame(0);
                        }
                        Order::Frame(n) => self.frame(n),
                        Order::Expand(i) => self.expand(i),
                        Order::Set(i, text) => self.give(i, &text),
                        Order::Look(e) => self.look(e),
                        Order::Pause => {}
                    }
                }
            }
        }

        fn top(&self) -> Option<Place> {
            let (mut f, mut n) = ([[0u64; 16]; 1], 0u32);
            unsafe { com!(self.control, 31, 0 => u64, 0 => u64, 0 => u64, f.as_mut_ptr() => *mut [u64; 16], 1 => u32, &mut n => *mut u32) };
            self.line(f[0][0])
        }

        fn tell_running(&self, how: i32) {
            (self.seen.tell)(News::Running);
            self.go(how);
        }

        fn end(&mut self, kill: bool) {
            unsafe {
                if kill {
                    com!(self.client, 24);
                } else {
                    self.change(vec![]);
                    com!(self.client, 25);
                }
                com!(self.client, 26, if kill { 1 } else { 2 } => u32);
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn run(_: Start, _: PathBuf, _: Vec<PathBuf>, _: Vec<Point>, _: &std::sync::mpsc::Receiver<Order>, _: &(impl Fn(News) + Send + Clone + 'static)) -> Result<(), String> {
        Err("the debugger only works on Windows so far".into())
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{
        sync::{Arc, Mutex, mpsc::Receiver},
        time::{Duration, Instant},
    };

    #[test]
    fn the_engines_lists_are_understood() {
        let r = row(r#"    [+0x008] <link cmd="dx -r1 ((a!Pt *)0x7d&gt;f8)"><altlink name="Grid" cmd="dx -g x"/>next</link>             : 0x7df6b6f878 [Type: Pt *]"#).unwrap();
        assert_eq!(r.command.as_deref(), Some("dx -r1 ((a!Pt *)0x7d>f8)"));
        assert_eq!(r.var, Var { name: "next".into(), value: "0x7df6b6f878".into(), kind: "Pt *".into(), depth: 0, open: Some(false), fixed: true });
        let r = row("    [2]              : 6 [Type: int]").unwrap();
        assert_eq!((r.var.name.as_str(), r.var.value.as_str(), r.var.open), ("[2]", "6", None));
        assert_eq!(row("    name             [Type: wchar_t [1035]]").unwrap().var.kind, "wchar_t [1035]");
        let r = row("p                [Type: std::vector&lt;int&gt;]").unwrap();
        assert_eq!((r.var.name.as_str(), r.var.value.as_str(), r.var.kind.as_str()), ("p", "", "std::vector<int>"));
        assert_eq!(rows("list : { size=0x1 }\n    [0] : 4 [Type: int]\n\n", 2, "a", |_| None)[0].path, "a\n[0]");
    }

    #[test]
    fn answers_of_the_engine_are_true_or_not() {
        let said = |t: &str| result(t).map(|v| holds(&v));
        assert_eq!(said("(n == 0 &amp;&amp; a.b &gt; 3) : true\n"), Ok(true));
        assert_eq!(said("***\n***  much text  ***\na.mood == EMood::Calm : false\n"), Ok(false));
        assert_eq!(said("(n)              : 0 [Type: int]\n"), Ok(false));
        assert_eq!(said("(p)  : 0x7ff6 [Type: Actor *]\n"), Ok(true));
        assert_eq!([said("(f) : 0.000000 [Type: float]"), said("(m) : Calm (0) [Type: EMood]"), said("(m) : Angry (1) [Type: EMood]")], [Ok(false), Ok(false), Ok(true)]);
        assert_eq!(result("Error: -&gt; is for pointers\n"), Err("-> is for pointers".into()));
    }

    #[test]
    fn conditions_only_ask() {
        assert_eq!(["a == 1", "a <= 1 && b != 2", "s == \"x;=\"", "a >= 1"].map(|c| unfit(c, false)), [None; 4]);
        assert!(unfit("a = 1", false).is_some() && unfit("a = 1", true).is_none());
        assert!(unfit("a == 1; q", false).is_some() && unfit("1; q", true).is_some());
    }

    #[test]
    fn names_that_may_be_constants_are_found() {
        let e = "Mood == EMood::Angry && A.Mode != MOVE_Walking && P->X && Get(3) && s == \"no me\" && this";
        assert_eq!(free_names(e).into_iter().map(|r| &e[r]).collect::<Vec<_>>(), ["Mood", "EMood::Angry", "A", "MOVE_Walking", "P", "s"]);
    }

    #[test]
    fn parts_are_written_to_through_what_they_are_in() {
        let part = |command: &str, kind: &str, line: &str| place_in(command, kind, &row(line).unwrap());
        let field = "    [+0x004] speed            : 1.500000 [Type: float]";
        assert_eq!(part("dx -r1 (*((g!Actor *)0x10))", "Actor", field).as_deref(), Some("(*((g!Actor *)0x10)).speed"));
        assert_eq!(part("dx -r1 ((g!Actor *)0x10)", "Actor *", field).as_deref(), Some("((g!Actor *)0x10)->speed"));
        let second = "    [1]              : 2 [Type: int]";
        assert_eq!(part("dx -r1 (*((g!int (*)[3])0x10))", "int [3]", second).as_deref(), Some("(*((g!int (*)[3])0x10))[1]"));
        assert_eq!(part("dx -r1 ((g!TArray<int,A> *)0x10)", "TArray<int,A> &", second).as_deref(), Some("((int *)(*((g!TArray<int,A> *)0x10)).AllocatorInstance.Data)[1]"));
        // What is worked out from others isn't anywhere.
        assert_eq!(part("dx -r1 (*((g!V *)0x10))", "V", "    [capacity]       : 0x3 [Type: size_t]"), None);
        let list = Var { kind: "TArray<TPair<int,float>,TSizedDefaultAllocator<32> >".into(), value: "Num=250, Max=300".into(), ..Default::default() };
        assert_eq!(elements("dx -r1 (*((g!T *)0x10))", &list).as_deref(), Some("dx -r1 ((TPair<int,float> *)(*((g!T *)0x10)).AllocatorInstance.Data),100"));
        assert_eq!(elements("dx -r1 (*((g!T *)0x10))", &Var { value: "Empty".into(), ..list }), None);
    }

    #[test]
    fn only_likely_modules_are_asked_for_a_file() {
        let root = Path::new(r"E:\Games\Hero");
        let holds = |image: &str, file: &str| may_hold(Path::new(image), Path::new(file), root);
        let own = r"E:\Games\Hero\Binaries\Win64\UnrealEditor-Hero.dll";
        assert!(holds(own, "E:/Games/Hero/Source/Hero/A.cpp") && !holds(own, r"E:\UE\Engine\Source\Runtime\Core\Private\A.cpp"));
        let core = r"E:\UE\Engine\Binaries\Win64\UnrealEditor-Core.dll";
        assert!(holds(core, r"E:\UE\Engine\Source\Runtime\Core\Private\A.cpp") && !holds(core, r"E:\UE\Engine\Source\Runtime\Engine\Private\A.cpp"));
        assert!(!holds(core, "E:/Games/Hero/Source/Hero/A.cpp") && !holds(r"C:\Windows\System32\user32.dll", "E:/Games/Hero/Source/Hero/A.cpp"));
        assert!(holds(r"E:\Games\Hero\target\debug\hero.exe", "E:/Games/Hero/src/main.rs"));
    }

    #[inline(never)]
    fn add(first: i32, list: &[i32]) -> i32 {
        let sum = first + list[1];
        println!("sum {sum}"); // the breakpoint
        sum
    }

    /// Goes on only if someone changes `wait` meanwhile.
    #[inline(never)]
    fn count(until: i32) -> i32 {
        let mut sum = 0;
        for n in 0..until {
            let mut wait = n * 2;
            sum += std::hint::black_box(&mut wait).abs() - n; // each time
        }
        sum
    }

    /// Not a test: what the one below debugs.
    #[test]
    #[ignore = "only runs under the debugger"]
    fn counted() {
        if std::env::var_os("CODEX_DEBUGGED").is_some() {
            std::process::exit(if count(300) == 299 * 150 + 1000 { 9 } else { 1 });
        }
    }

    /// Not a test: what the one below debugs.
    #[test]
    #[ignore = "only runs under the debugger"]
    fn debugged() {
        if std::env::var_os("CODEX_DEBUGGED").is_some() {
            assert_eq!(add(40, &[1, 2]), 42);
            std::process::exit(7);
        }
    }

    /// The engine takes one program at a time in each process.
    fn alone() -> std::sync::MutexGuard<'static, ()> {
        static ONE: Mutex<()> = Mutex::new(());
        ONE.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn until<T>(rx: &Receiver<News>, mut f: impl FnMut(News) -> Option<T>) -> T {
        let start = Instant::now();
        loop {
            assert!(start.elapsed() < Duration::from_secs(60), "no news");
            if let Ok(n) = rx.recv_timeout(Duration::from_millis(200))
                && let Some(v) = f(n)
            {
                return v;
            }
        }
    }

    #[test]
    fn a_program_stops_at_a_breakpoint_and_goes_on() {
        let _alone = alone();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let file = root.join("src/debug.rs");
        let line = include_str!("debug.rs").lines().position(|l| l.ends_with("// the breakpoint")).unwrap();
        let (tx, rx) = channel();
        let args = ["--exact", "debug::tests::debugged", "--ignored", "--nocapture"].map(String::from).to_vec();
        let start = Start::Run { program: std::env::current_exe().unwrap(), args, dir: root.clone(), env: vec![("CODEX_DEBUGGED".into(), "1".into())], keep: false };
        // It may arrive at any time.
        let said = Arc::new(Mutex::new(String::new()));
        let heard = said.clone();
        let tell = move |n| {
            if let News::Text(t) = &n {
                *heard.lock().unwrap() += t;
            }
            let _ = tx.send(n);
        };
        let d = Debugger::start(start, root, vec![], vec![Point { at: (file.clone(), line), when: String::new() }], tell);
        let why = until(&rx, |n| if let News::Paused { why, .. } = n { Some(why) } else { None });
        assert_eq!(why, "Breakpoint");
        let stack = until(&rx, |n| if let News::Stack(s) = n { Some(s) } else { None });
        assert!(stack[0].name.ends_with("::add") && stack[0].place.as_ref().is_some_and(|p| p.1 == line && p.0.ends_with("debug.rs")), "{stack:?}");
        let vars = until(&rx, |n| if let News::Vars(v) = n { Some(v) } else { None });
        let value = |n: &str| vars.iter().find(|v| v.name == n).map(|v| v.value.clone());
        assert_eq!((value("first").as_deref(), value("sum").as_deref()), (Some("40"), Some("42")));
        d.order(Order::Look("sum".into()));
        assert_eq!(until(&rx, |n| if let News::Look(_, v) = n { Some(v) } else { None }).map(|v| v.value).as_deref(), Some("42"));
        d.order(Order::Out);
        let stack = until(&rx, |n| if let News::Stack(s) = n { Some(s) } else { None });
        assert!(stack[0].name.ends_with("::debugged"), "{stack:?}");
        d.order(Order::Go);
        assert_eq!(until(&rx, |n| if let News::Ended(c) = n { Some(c) } else { None }), Some(7));
        let said = said.lock().unwrap();
        assert!(said.contains("sum 42"), "{said}");
    }

    #[test]
    fn a_condition_picks_the_moment_and_values_can_change() {
        let _alone = alone();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let line = include_str!("debug.rs").lines().position(|l| l.ends_with("// each time")).unwrap();
        let (tx, rx) = channel();
        let args = ["--exact", "debug::tests::counted", "--ignored", "--nocapture"].map(String::from).to_vec();
        let start = Start::Run { program: std::env::current_exe().unwrap(), args, dir: root.clone(), env: vec![("CODEX_DEBUGGED".into(), "1".into())], keep: false };
        let point = |when: &str| Point { at: (root.join("src/debug.rs"), line), when: when.into() };
        let d = Debugger::start(start, root.clone(), vec![], vec![point("n == 200 && wait > 5")], move |n| {
            let _ = tx.send(n);
        });
        let vars = || until(&rx, |n| if let News::Vars(v) = n { Some(v) } else { None });
        let value = |v: &[Var], n: &str| v.iter().find(|v| v.name == n).map(|v| v.value.clone());
        let v = vars();
        assert_eq!((value(&v, "n").as_deref(), value(&v, "wait").as_deref()), (Some("200"), Some("400")));
        // Something that isn't a value changes nothing.
        let at = v.iter().position(|v| v.name == "wait").unwrap();
        d.order(Order::Set(at, "nonsense".into()));
        assert!(until(&rx, |n| if let News::Note(t) = n { Some(t) } else { None }).contains("nonsense"));
        assert_eq!(value(&vars(), "wait").as_deref(), Some("400"));
        d.order(Order::Set(at, "1400".into()));
        assert_eq!(value(&vars(), "wait").as_deref(), Some("1400"));
        // One that can't be checked stops, and says why.
        d.order(Order::Breakpoints(vec![point("missing == 1")]));
        d.order(Order::Go);
        assert!(until(&rx, |n| if let News::Paused { why, .. } = n { Some(why) } else { None }).contains("missing"));
        assert_eq!(value(&vars(), "n").as_deref(), Some("201"));
        d.order(Order::Breakpoints(vec![point("n < 0")]));
        d.order(Order::Go);
        assert_eq!(until(&rx, |n| if let News::Ended(c) = n { Some(c) } else { None }), Some(9));
    }

    /// The stops while it starts are not ones to show.
    #[test]
    fn a_program_without_breakpoints_runs_through() {
        let _alone = alone();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let (tx, rx) = channel();
        let args = ["--exact", "debug::tests::debugged", "--ignored", "--nocapture"].map(String::from).to_vec();
        let start = Start::Run { program: std::env::current_exe().unwrap(), args, dir: root.clone(), env: vec![("CODEX_DEBUGGED".into(), "1".into())], keep: false };
        let _d = Debugger::start(start, root, vec![], vec![], move |n| {
            let _ = tx.send(n);
        });
        let code = until(&rx, |n| match n {
            News::Paused { why, .. } => panic!("stopped: {why}"),
            News::Ended(c) => Some(c),
            _ => None,
        });
        assert_eq!(code, Some(7));
    }
}
