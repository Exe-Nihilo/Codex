//! Database queries through what Windows already includes: ODBC for SQL Server
//! (and anything else with an ODBC driver) and its own copy of SQLite.

use crate::json::Json;
use std::path::{Path, PathBuf};

const MAX_ROWS: usize = 1000;
const MAX_CELL: usize = 4000;

#[derive(Clone, PartialEq)]
pub enum Target {
    Sqlite(PathBuf),
    /// ODBC connection string. Holds secrets, so it's never shown or logged.
    Odbc(String),
}

#[derive(Clone, PartialEq)]
pub struct Connection {
    pub name: String,
    pub target: Target,
    /// Not on this computer, so changes ask for confirmation first.
    pub remote: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    pub note: String,
}

fn pairs(s: &str) -> Vec<(String, String)> {
    let (mut out, mut rest) = (vec![], s);
    while let Some((key, tail)) = rest.split_once('=') {
        let tail = tail.trim_start();
        let (value, after) = match tail.chars().next() {
            Some(q @ ('"' | '\'' | '{')) => {
                let close = if q == '{' { '}' } else { q };
                let (mut v, mut it, mut end) = (String::new(), tail.char_indices().skip(1).peekable(), tail.len());
                while let Some((i, c)) = it.next() {
                    if c != close {
                        v.push(c);
                    } else if it.peek().is_some_and(|n| n.1 == close) {
                        v.push(c);
                        it.next();
                    } else {
                        end = i + 1;
                        break;
                    }
                }
                (v, tail[end..].split_once(';').map_or("", |x| x.1))
            }
            _ => {
                let (v, a) = tail.split_once(';').unwrap_or((tail, ""));
                (v.trim().to_owned(), a)
            }
        };
        out.push((key.trim_matches([' ', ';', '\r', '\n']).to_owned(), value));
        rest = after;
    }
    out
}

fn is_local(server: &str) -> bool {
    let s = server.to_lowercase();
    let host = s.trim_start_matches("tcp:").split(['\\', ',']).next().unwrap_or("").trim().to_owned();
    let me = std::env::var("COMPUTERNAME").unwrap_or_default().to_lowercase();
    ["", ".", "(local)", "localhost", "127.0.0.1", "::1", "(localdb)"].contains(&host.as_str()) || host == me
}

/// Turns a .NET connection string into an ODBC one. Returns whether it's remote.
fn to_odbc(ado: &str) -> (String, bool) {
    let p = pairs(ado);
    let get = |names: &[&str]| p.iter().find(|(k, _)| names.iter().any(|n| k.eq_ignore_ascii_case(n))).map(|x| x.1.as_str());
    let server = get(&["server", "data source", "address", "addr", "network address"]).unwrap_or("");
    let remote = !is_local(server);
    if get(&["driver", "dsn"]).is_some() {
        return (ado.to_owned(), remote);
    }
    let yes = |v: &str| if ["true", "yes", "sspi", "mandatory", "strict"].iter().any(|t| v.eq_ignore_ascii_case(t)) { "yes" } else { "no" };
    let mut out = String::new();
    let mut put = |k: &str, v: &str| out += &format!("{k}={{{}}};", v.replace('}', "}}"));
    put("Server", server);
    for (k, names) in [("Database", ["database", "initial catalog"]), ("UID", ["user id", "uid"]), ("PWD", ["password", "pwd"])] {
        if let Some(v) = get(&names) {
            put(k, v);
        }
    }
    if let Some(v) = get(&["integrated security", "trusted_connection"]) {
        out += &format!("Trusted_Connection={};", yes(v));
    }
    if let Some(v) = get(&["trustservercertificate", "trust server certificate"]) {
        out += &format!("TrustServerCertificate={};", yes(v));
    }
    // .NET encrypts unless told otherwise, so remote servers do here too.
    match get(&["encrypt"]) {
        Some(v) => out += &format!("Encrypt={};", yes(v)),
        None if remote => out += "Encrypt=yes;",
        None => {}
    }
    (out, remote)
}

pub fn connection(name: &str, value: &str, base: &Path) -> Connection {
    let looks_like_file = !value.contains('=') || pairs(value).iter().any(|(k, v)| k.eq_ignore_ascii_case("data source") && [".db", ".sqlite", ".sqlite3"].iter().any(|e| v.ends_with(e)));
    if looks_like_file {
        let file = pairs(value).into_iter().find(|(k, _)| k.eq_ignore_ascii_case("data source")).map_or(value.to_owned(), |x| x.1);
        return Connection { name: name.into(), target: Target::Sqlite(base.join(file)), remote: false };
    }
    let (s, remote) = to_odbc(value);
    Connection { name: name.into(), target: Target::Odbc(s), remote }
}

/// Connection strings found in the project's appsettings files.
pub fn discover(root: &Path) -> Vec<Connection> {
    let mut out = vec![];
    let mut dirs = vec![root.to_path_buf()];
    dirs.extend(crate::files::children(root).into_iter().filter(|c| c.1).map(|c| c.0));
    for dir in dirs {
        for (file, _) in crate::files::children(&dir) {
            let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let Some(env) = name.strip_prefix("appsettings").and_then(|n| n.strip_suffix(".json")) else { continue };
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            let clean: Vec<_> = text.trim_start_matches('\u{feff}').lines().filter(|l| !l.trim_start().starts_with("//")).collect();
            let Some(json) = Json::parse(&clean.join("\n")) else { continue };
            if let Json::Obj(v) = json.get("ConnectionStrings") {
                for (k, value) in v.iter().filter_map(|(k, v)| Some((k, v.str().filter(|s| !s.trim().is_empty())?))) {
                    let env = env.trim_start_matches('.');
                    let env = if env.is_empty() { "base" } else { env };
                    out.push(connection(&format!("{k} ({env})"), value, &dir));
                }
            }
        }
    }
    out
}

/// The words of a statement, without comments and quoted text.
fn words(sql: &str) -> Vec<Vec<String>> {
    let (mut out, mut word, mut it) = (vec![vec![]], String::new(), sql.chars().peekable());
    while let Some(c) = it.next() {
        if c.is_alphanumeric() || c == '_' {
            word.push(c.to_ascii_lowercase());
            continue;
        }
        if !word.is_empty() {
            out.last_mut().unwrap().push(std::mem::take(&mut word));
        }
        match c {
            '-' if it.peek() == Some(&'-') => while it.next().is_some_and(|c| c != '\n') {},
            '/' if it.peek() == Some(&'*') => {
                let mut last = ' ';
                for c in it.by_ref().skip(1) {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
            }
            '\'' | '"' | '[' => {
                let end = if c == '[' { ']' } else { c };
                while it.next().is_some_and(|c| c != end) {}
            }
            ';' => out.push(vec![]),
            _ => {}
        }
    }
    if !word.is_empty() {
        out.last_mut().unwrap().push(word);
    }
    out
}

/// Why a query deserves a second look, or `None` if it's fine to just run.
pub fn risk(sql: &str, remote: bool) -> Option<String> {
    let all = words(sql);
    for w in &all {
        let has = |x: &str| w.iter().any(|y| y == x);
        if (has("update") || has("delete")) && !has("where") {
            return Some("This changes or deletes every row of a table (there is no WHERE).".into());
        }
        if has("drop") || has("truncate") {
            return Some("This permanently removes data.".into());
        }
    }
    let writes = ["insert", "update", "delete", "merge", "alter", "create", "exec", "execute", "into", "grant", "revoke"];
    if remote && all.iter().flatten().any(|w| writes.contains(&w.as_str())) {
        return Some("This can change data on a server that isn't on this computer.".into());
    }
    None
}

impl Connection {
    /// Lists schema, table, column and type, in that order.
    pub fn schema_query(&self) -> &'static str {
        match self.target {
            Target::Sqlite(_) => "select '', m.name, p.name, p.type from sqlite_master m join pragma_table_info(m.name) p where m.type in ('table','view') order by m.name, p.cid",
            Target::Odbc(_) => "select TABLE_SCHEMA, TABLE_NAME, COLUMN_NAME, DATA_TYPE from INFORMATION_SCHEMA.COLUMNS order by TABLE_SCHEMA, TABLE_NAME, ORDINAL_POSITION",
        }
    }
    pub fn preview(&self, schema: &str, table: &str) -> String {
        match self.target {
            Target::Sqlite(_) => format!("select * from \"{}\" limit 100;", table.replace('"', "\"\"")),
            Target::Odbc(_) => format!("select top 100 * from [{}].[{}];", schema.replace(']', "]]"), table.replace(']', "]]")),
        }
    }
    pub fn run(&self, sql: &str, max_rows: usize) -> Result<Vec<Table>, String> {
        match &self.target {
            Target::Sqlite(p) => imp::sqlite(p, sql, max_rows, false),
            Target::Odbc(s) => imp::odbc(s, sql, max_rows),
        }
    }
    pub fn query(&self, sql: &str) -> Result<Vec<Table>, String> {
        self.run(sql, MAX_ROWS)
    }
}

fn note(t: &mut Table, more: bool) {
    t.note = if more { format!("first {} rows", t.rows.len()) } else { format!("{} rows", t.rows.len()) };
}

#[cfg(windows)]
mod imp {
    use super::{MAX_CELL, Table, note};
    use std::{
        ffi::{CStr, CString, c_char, c_int, c_void},
        path::Path,
        ptr::{null, null_mut},
    };

    // ---- SQLite ----
    #[link(name = "winsqlite3")]
    unsafe extern "system" {
        fn sqlite3_open_v2(name: *const c_char, db: *mut *mut c_void, flags: c_int, vfs: *const c_char) -> c_int;
        fn sqlite3_close(db: *mut c_void) -> c_int;
        fn sqlite3_errmsg(db: *mut c_void) -> *const c_char;
        fn sqlite3_busy_timeout(db: *mut c_void, ms: c_int) -> c_int;
        fn sqlite3_prepare_v2(db: *mut c_void, sql: *const c_char, len: c_int, statement: *mut *mut c_void, tail: *mut *const c_char) -> c_int;
        fn sqlite3_step(s: *mut c_void) -> c_int;
        fn sqlite3_finalize(s: *mut c_void) -> c_int;
        fn sqlite3_column_count(s: *mut c_void) -> c_int;
        fn sqlite3_column_name(s: *mut c_void, i: c_int) -> *const c_char;
        fn sqlite3_column_type(s: *mut c_void, i: c_int) -> c_int;
        fn sqlite3_column_text(s: *mut c_void, i: c_int) -> *const u8;
        fn sqlite3_column_bytes(s: *mut c_void, i: c_int) -> c_int;
        fn sqlite3_changes(db: *mut c_void) -> c_int;
    }

    struct Db(*mut c_void);
    impl Drop for Db {
        fn drop(&mut self) {
            // SAFETY: opened by us; statements are finalized before this.
            unsafe { sqlite3_close(self.0) };
        }
    }

    pub fn sqlite(path: &Path, sql: &str, max: usize, create: bool) -> Result<Vec<Table>, String> {
        let name = CString::new(path.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
        let sql = CString::new(sql).map_err(|e| e.to_string())?;
        // SAFETY: strings outlive the calls, statements are finalized once, and
        // column text is copied before the next step.
        unsafe {
            let text = |p: *const c_char| if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() };
            let mut db = Db(null_mut());
            let flags = 2 | if create { 4 } else { 0 };
            if sqlite3_open_v2(name.as_ptr(), &mut db.0, flags, null()) != 0 {
                return Err(format!("{}: {}", path.display(), text(sqlite3_errmsg(db.0))));
            }
            sqlite3_busy_timeout(db.0, 3000);
            let (mut out, mut at) = (vec![], sql.as_ptr());
            while *at != 0 {
                let mut s = null_mut();
                if sqlite3_prepare_v2(db.0, at, -1, &mut s, &mut at) != 0 {
                    return Err(text(sqlite3_errmsg(db.0)));
                }
                if s.is_null() {
                    continue;
                }
                let n = sqlite3_column_count(s);
                let mut t = Table { columns: (0..n).map(|i| text(sqlite3_column_name(s, i))).collect(), ..Default::default() };
                let mut code = sqlite3_step(s);
                // Statements that change data must always run to the end.
                while code == 100 && (n == 0 || t.rows.len() < max) {
                    t.rows.push(
                        (0..n)
                            .map(|i| match sqlite3_column_type(s, i) {
                                5 => None,
                                4 => Some(format!("[{} bytes]", sqlite3_column_bytes(s, i))),
                                _ => {
                                    let p = sqlite3_column_text(s, i);
                                    let len = sqlite3_column_bytes(s, i) as usize;
                                    let b = if p.is_null() { &[][..] } else { std::slice::from_raw_parts(p, len) };
                                    Some(String::from_utf8_lossy(b).chars().take(MAX_CELL).collect())
                                }
                            })
                            .collect(),
                    );
                    code = sqlite3_step(s);
                }
                let error = (code != 100 && code != 101).then(|| text(sqlite3_errmsg(db.0)));
                sqlite3_finalize(s);
                if let Some(e) = error {
                    return Err(e);
                }
                if n > 0 { note(&mut t, code == 100) } else { t.note = format!("done, {} rows changed", sqlite3_changes(db.0)) }
                out.push(t);
            }
            Ok(out)
        }
    }

    // ---- ODBC ----
    type H = *mut c_void;
    #[link(name = "odbc32")]
    unsafe extern "system" {
        fn SQLAllocHandle(kind: i16, parent: H, out: *mut H) -> i16;
        fn SQLFreeHandle(kind: i16, h: H) -> i16;
        fn SQLSetEnvAttr(env: H, attribute: i32, value: *const c_void, len: i32) -> i16;
        fn SQLSetConnectAttrW(dbc: H, attribute: i32, value: *const c_void, len: i32) -> i16;
        fn SQLDriverConnectW(dbc: H, window: H, s: *const u16, len: i16, out: *mut u16, cap: i16, out_len: *mut i16, completion: u16) -> i16;
        fn SQLDisconnect(dbc: H) -> i16;
        fn SQLExecDirectW(s: H, sql: *const u16, len: i32) -> i16;
        fn SQLNumResultCols(s: H, n: *mut i16) -> i16;
        fn SQLDescribeColW(s: H, i: u16, name: *mut u16, cap: i16, len: *mut i16, kind: *mut i16, size: *mut usize, digits: *mut i16, nullable: *mut i16) -> i16;
        fn SQLFetch(s: H) -> i16;
        fn SQLGetData(s: H, i: u16, kind: i16, out: *mut c_void, cap: isize, len: *mut isize) -> i16;
        fn SQLRowCount(s: H, n: *mut isize) -> i16;
        fn SQLMoreResults(s: H) -> i16;
        fn SQLGetDiagRecW(kind: i16, h: H, n: i16, state: *mut u16, code: *mut i32, text: *mut u16, cap: i16, len: *mut i16) -> i16;
    }
    const ENV: i16 = 1;
    const DBC: i16 = 2;
    const STMT: i16 = 3;
    const NO_DATA: i16 = 100;

    struct Handle(i16, H, bool);
    impl Handle {
        fn new(kind: i16, parent: H) -> Result<Self, String> {
            let mut h = null_mut();
            // SAFETY: `h` is a valid place for the new handle.
            if unsafe { SQLAllocHandle(kind, parent, &mut h) } < 0 { Err("ODBC is not available".into()) } else { Ok(Self(kind, h, false)) }
        }
        /// Error code and message, without the driver's bracketed prefixes.
        fn error(&self) -> (String, String) {
            let (mut first, mut all) = (String::new(), vec![]);
            for n in 1..=5 {
                let (mut state, mut code, mut text, mut len) = ([0u16; 6], 0, [0u16; 1024], 0i16);
                // SAFETY: buffers and their sizes match.
                if unsafe { SQLGetDiagRecW(self.0, self.1, n, state.as_mut_ptr(), &mut code, text.as_mut_ptr(), 1024, &mut len) } < 0 || len <= 0 {
                    break;
                }
                let message = String::from_utf16_lossy(&text[..(len as usize).min(1023)]);
                all.push(message.rsplit(']').next().unwrap_or("").to_owned());
                if n == 1 {
                    first = String::from_utf16_lossy(&state[..5]);
                }
            }
            (first, if all.is_empty() { "unknown database error".into() } else { all.join("\n") })
        }
    }
    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: allocated by us and freed once, children before parents.
            unsafe {
                if self.2 {
                    SQLDisconnect(self.1);
                }
                SQLFreeHandle(self.0, self.1);
            }
        }
    }

    pub fn odbc(connection: &str, sql: &str, max: usize) -> Result<Vec<Table>, String> {
        let env = Handle::new(ENV, null_mut())?;
        // SAFETY: attribute 200 is the ODBC version, passed as an integer.
        unsafe { SQLSetEnvAttr(env.1, 200, 3 as *const c_void, 0) };
        let mut dbc = Handle::new(DBC, env.1)?;
        // SAFETY: attribute 103 is the login timeout in seconds.
        unsafe { SQLSetConnectAttrW(dbc.1, 103, 10 as *const c_void, 0) };
        let given = connection.to_lowercase().contains("driver=") || connection.to_lowercase().contains("dsn=");
        let drivers: &[&str] = if given { &[""] } else { &["Driver={ODBC Driver 18 for SQL Server};", "Driver={ODBC Driver 17 for SQL Server};", "Driver={ODBC Driver 13 for SQL Server};"] };
        let mut failure = String::new();
        for d in drivers {
            let s: Vec<u16> = format!("{d}{connection}").encode_utf16().chain([0]).collect();
            // SAFETY: `s` is null-terminated; no output string is requested.
            if unsafe { SQLDriverConnectW(dbc.1, null_mut(), s.as_ptr(), -3, null_mut(), 0, null_mut(), 0) } >= 0 {
                dbc.2 = true;
                break;
            }
            let (state, message) = dbc.error();
            failure = message;
            // IM002 means this driver isn't installed, so try the next one.
            if state != "IM002" {
                break;
            }
        }
        if !dbc.2 {
            return Err(failure);
        }
        let s = Handle::new(STMT, dbc.1)?;
        let sql: Vec<u16> = sql.encode_utf16().chain([0]).collect();
        // SAFETY: null-terminated text; all buffers below match their stated sizes.
        unsafe {
            let mut code = SQLExecDirectW(s.1, sql.as_ptr(), -3);
            let mut out = vec![];
            loop {
                if code < 0 {
                    return Err(s.error().1);
                }
                if code == NO_DATA && !out.is_empty() {
                    break;
                }
                let mut n = 0;
                SQLNumResultCols(s.1, &mut n);
                let mut t = Table::default();
                if n == 0 {
                    let mut rows = -1;
                    SQLRowCount(s.1, &mut rows);
                    t.note = if rows >= 0 { format!("done, {rows} rows changed") } else { "done".into() };
                } else {
                    let mut binary = vec![];
                    for i in 1..=n as u16 {
                        let (mut name, mut len, mut kind, mut size, mut digits, mut nullable) = ([0u16; 256], 0, 0, 0, 0, 0);
                        SQLDescribeColW(s.1, i, name.as_mut_ptr(), 256, &mut len, &mut kind, &mut size, &mut digits, &mut nullable);
                        t.columns.push(String::from_utf16_lossy(&name[..(len as usize).min(255)]));
                        binary.push((-4..=-2).contains(&kind));
                    }
                    let mut more = false;
                    loop {
                        let f = SQLFetch(s.1);
                        if f < 0 {
                            return Err(s.error().1);
                        }
                        if f == NO_DATA {
                            break;
                        }
                        if t.rows.len() >= max {
                            more = true;
                            break;
                        }
                        let mut row = vec![];
                        for i in 0..n as usize {
                            let (mut buf, mut len) = ([0u16; MAX_CELL], 0isize);
                            // -8 is wide text; the driver converts every type to it.
                            let g = SQLGetData(s.1, i as u16 + 1, -8, buf.as_mut_ptr().cast(), (MAX_CELL * 2) as isize, &mut len);
                            row.push(if g < 0 {
                                Some("[unreadable]".into())
                            } else if len == -1 {
                                None
                            } else if binary[i] && len >= 0 {
                                Some(format!("[{} bytes]", len / 4))
                            } else {
                                let end = buf.iter().position(|c| *c == 0).unwrap_or(MAX_CELL);
                                Some(String::from_utf16_lossy(&buf[..end]))
                            });
                        }
                        t.rows.push(row);
                    }
                    note(&mut t, more);
                }
                out.push(t);
                code = SQLMoreResults(s.1);
            }
            Ok(out)
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Table;
    pub fn sqlite(_: &std::path::Path, _: &str, _: usize, _: bool) -> Result<Vec<Table>, String> {
        Err("databases only work on Windows so far".into())
    }
    pub fn odbc(_: &str, _: &str, _: usize) -> Result<Vec<Table>, String> {
        Err("databases only work on Windows so far".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_dotnet_connection_strings() {
        let (s, remote) = to_odbc("Server=tcp:db.example.com,1433;Initial Catalog=Shop;User Id=me;Password=\"a;b}c\";TrustServerCertificate=True");
        assert_eq!(s, "Server={tcp:db.example.com,1433};Database={Shop};UID={me};PWD={a;b}}c};TrustServerCertificate=yes;Encrypt=yes;");
        assert!(remote);
        for local in [r"Server=.\SQLEXPRESS", r"Data Source=(localdb)\MSSQLLocalDB", "Server=localhost,1433"] {
            assert!(!to_odbc(local).1, "{local}");
        }
        assert!(matches!(connection("x", "Data Source=app.db", Path::new("/p")).target, Target::Sqlite(_)));
    }

    #[test]
    fn flags_risky_queries() {
        assert!(risk("update t set a=1", false).is_some());
        assert!(risk("update t set a=1 where id=2", false).is_none());
        assert!(risk("update t set a=1 where id=2", true).is_some());
        assert!(risk("select 1; delete from t -- where x", false).is_some());
        assert!(risk("select 'drop table x' /* delete */ from [update]", true).is_none());
        assert!(risk("DROP TABLE x", false).is_some());
    }

    #[cfg(windows)]
    #[test]
    fn sqlite_works() {
        let p = std::env::temp_dir().join(format!("grimoire-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&p);
        let c = connection("t", &p.to_string_lossy(), Path::new(""));
        assert!(c.query("select 1").is_err(), "must not create missing files");
        imp::sqlite(&p, "create table a(id integer, name text); insert into a values (1,'é'),(2,null),(3,'x');", 10, true).unwrap();
        let t = c.run("select * from a order by id; select x'0102';", 2).unwrap();
        assert_eq!(t[0].columns, ["id", "name"]);
        assert_eq!(t[0].rows, [vec![Some("1".into()), Some("é".into())], vec![Some("2".into()), None]]);
        assert_eq!((t[0].note.as_str(), t[1].rows[0][0].as_deref()), ("first 2 rows", Some("[2 bytes]")));
        assert_eq!(c.query(c.schema_query()).unwrap()[0].rows.len(), 2);
        assert!(c.query("select nope").unwrap_err().contains("nope"));
        assert_eq!(c.query(&c.preview("", "a")).unwrap()[0].rows.len(), 3);
        std::fs::remove_file(p).unwrap();
    }

    /// Uses the free LocalDB engine when it's installed; reads nothing of yours.
    #[cfg(windows)]
    #[test]
    #[ignore = "needs SQL Server LocalDB"]
    fn sql_server_works() {
        let c = connection("t", r"Server=(localdb)\MSSQLLocalDB;Integrated Security=true", Path::new(""));
        let t = c.query("select 42 as n, N'é' as s, null as z, 0x0102 as b, cast('2026-01-02' as date) as d; select 1/0").unwrap_err();
        assert!(t.to_lowercase().contains("divide by zero"), "{t}");
        let t = c.query("select 42 as n, N'é' as s, null as z, 0x0102 as b, cast('2026-01-02' as date) as d").unwrap();
        let row: Vec<_> = t[0].rows[0].iter().map(|v| v.as_deref()).collect();
        assert_eq!(row, [Some("42"), Some("é"), None, Some("[2 bytes]"), Some("2026-01-02")]);
    }
}
