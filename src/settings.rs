//! Reads the small part of TOML that settings and theme files use:
//! `[sections]`, `key = value`, quoted strings, numbers and comments.

/// (section, key, value) in file order. An error names the line at fault.
pub fn parse(text: &str) -> Result<Vec<(String, String, String)>, String> {
    let (mut out, mut section) = (vec![], String::new());
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim().trim_start_matches('\u{feff}');
        let bad = || format!("line {} is not valid", n + 1);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            section = rest.split_once(']').ok_or_else(bad)?.0.trim().to_owned();
            continue;
        }
        let (key, rest) = if line.starts_with(['"', '\'']) {
            string(line).ok_or_else(bad)?
        } else {
            let i = line.find('=').ok_or_else(bad)?;
            (line[..i].trim().to_owned(), &line[i..])
        };
        let rest = rest.trim_start().strip_prefix('=').ok_or_else(bad)?.trim_start();
        let (value, tail) = if rest.starts_with(['"', '\'']) {
            string(rest).ok_or_else(bad)?
        } else {
            let end = rest.find('#').unwrap_or(rest.len());
            (rest[..end].trim().to_owned(), &rest[end..])
        };
        let tail = tail.trim();
        if key.is_empty() || !(tail.is_empty() || tail.starts_with('#')) {
            return Err(bad());
        }
        out.push((section.clone(), key, value));
    }
    Ok(out)
}

/// Like `parse`, but skips what it doesn't understand, for other programs' files.
pub fn parse_loose(text: &str) -> Vec<(String, String, String)> {
    let (mut out, mut section) = (vec![], String::new());
    for line in text.lines().map(str::trim) {
        if let Some((s, _)) = line.strip_prefix('[').and_then(|r| r.split_once(']')) {
            section = s.trim_matches('[').to_owned();
        } else if let Some((k, v)) = line.split_once('=').filter(|_| !line.starts_with('#')) {
            out.push((section.clone(), k.trim().trim_matches('"').to_owned(), v.trim().trim_matches('"').to_owned()));
        }
    }
    out
}

/// A quoted string at the start of `s`, and whatever follows it.
fn string(s: &str) -> Option<(String, &str)> {
    let quote = s.chars().next()?;
    let (mut out, mut it) = (String::new(), s.char_indices().skip(1));
    while let Some((i, c)) = it.next() {
        if c == quote {
            return Some((out, &s[i + 1..]));
        }
        if c != '\\' || quote == '\'' {
            out.push(c);
            continue;
        }
        out.push(match it.next()?.1 {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            c @ ('"' | '\\') => c,
            _ => return None,
        });
    }
    None
}

pub fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out += "\\\"",
            '\\' => out += "\\\\",
            '\n' => out += "\\n",
            '\t' => out += "\\t",
            '\r' => out += "\\r",
            c => out.push(c),
        }
    }
    out + "\""
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_people_write() {
        let t = "a = \"x # y\" # note\nb=12.5\n[db]\n\"my db\" = 'C:\\x\\y'\n";
        let v = parse(t).unwrap();
        assert_eq!(v[0].2, "x # y");
        assert_eq!(v[1].2, "12.5");
        assert_eq!(v[2], ("db".into(), "my db".into(), "C:\\x\\y".into()));
        assert!(parse("a = \"open").is_err() && parse("nonsense").is_err() && parse("a = \"x\" y").is_err());
    }

    #[test]
    fn quoting_round_trips() {
        for s in ["", "a\\b\"c\n\t", "é🙂 # = ["] {
            assert_eq!(parse(&format!("{} = {}", quote("k k"), quote(s))).unwrap()[0].2, s);
        }
    }
}
