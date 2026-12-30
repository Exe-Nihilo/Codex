//! Terminal screen: turns console output into a grid of styled characters.

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Color {
    #[default]
    Default,
    Ansi(u8),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Cell {
    /// `\0` marks the second half of a wide character.
    pub c: char,
    pub fg: Color,
    pub bg: Color,
    pub inverse: bool,
}

const BLANK: Cell = Cell { c: ' ', fg: Color::Default, bg: Color::Default, inverse: false };
const HISTORY: usize = 5000;

#[derive(Default, PartialEq)]
enum Mode {
    #[default]
    Text,
    Esc,
    Csi,
    Osc,
    OscEsc,
    Skip,
}

pub struct Screen {
    pub cols: usize,
    pub rows: usize,
    pub grid: Vec<Vec<Cell>>,
    pub history: std::collections::VecDeque<Vec<Cell>>,
    pub x: usize,
    pub y: usize,
    pub hide_cursor: bool,
    pub app_keys: bool,
    pub paste_marks: bool,
    /// Answers the program asked for, to be sent back to it.
    pub reply: Vec<u8>,
    pen: Cell,
    top: usize,
    bottom: usize,
    saved: (usize, usize, Cell),
    other: Option<Vec<Vec<Cell>>>,
    wrap: bool,
    mode: Mode,
    params: String,
    utf8: Vec<u8>,
}

fn wide(c: char) -> bool {
    matches!(c as u32, 0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE6F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x1F300..=0x1F64F | 0x1F900..=0x1F9FF | 0x20000..=0x3FFFD)
}

impl Screen {
    pub fn new(cols: usize, rows: usize) -> Self {
        Self {
            cols,
            rows,
            grid: vec![vec![BLANK; cols]; rows],
            history: Default::default(),
            x: 0,
            y: 0,
            hide_cursor: false,
            app_keys: false,
            paste_marks: false,
            reply: vec![],
            pen: BLANK,
            top: 0,
            bottom: rows - 1,
            saved: (0, 0, BLANK),
            other: None,
            wrap: false,
            mode: Mode::Text,
            params: String::new(),
            utf8: vec![],
        }
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        while self.y >= rows {
            let line = self.grid.remove(0);
            if self.other.is_none() {
                self.push_history(line);
            }
            self.y -= 1;
        }
        for g in std::iter::once(&mut self.grid).chain(self.other.as_mut()) {
            g.resize(rows, vec![BLANK; cols]);
            for r in g {
                r.resize(cols, BLANK);
            }
        }
        (self.cols, self.rows, self.top, self.bottom, self.wrap) = (cols, rows, 0, rows - 1, false);
        self.x = self.x.min(cols - 1);
    }

    fn push_history(&mut self, line: Vec<Cell>) {
        self.history.push_back(line);
        if self.history.len() > HISTORY {
            self.history.pop_front();
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        for &b in bytes {
            if b < 0x80 {
                if !self.utf8.is_empty() {
                    self.utf8.clear();
                    self.char('\u{FFFD}');
                }
                self.char(b as char);
                continue;
            }
            self.utf8.push(b);
            match std::str::from_utf8(&self.utf8) {
                Ok(s) => {
                    let c = s.chars().next().unwrap();
                    self.utf8.clear();
                    self.char(c);
                }
                Err(e) if e.error_len().is_some() => {
                    self.utf8.clear();
                    self.char('\u{FFFD}');
                }
                _ => {}
            }
        }
    }

    fn char(&mut self, c: char) {
        match self.mode {
            Mode::Text => match c {
                '\u{1b}' => self.mode = Mode::Esc,
                '\r' => (self.x, self.wrap) = (0, false),
                '\n' | '\u{b}' | '\u{c}' => self.down(),
                '\u{8}' => (self.x, self.wrap) = (self.x.saturating_sub(1), false),
                '\t' => self.x = ((self.x / 8 + 1) * 8).min(self.cols - 1),
                c if (c as u32) < 32 || c == '\u{7f}' => {}
                c => self.put(c),
            },
            Mode::Esc => {
                self.mode = Mode::Text;
                match c {
                    '[' => {
                        self.params.clear();
                        self.mode = Mode::Csi;
                    }
                    ']' | 'P' | '_' | '^' | 'X' => self.mode = Mode::Osc,
                    '(' | ')' | '*' | '+' | '#' | '%' => self.mode = Mode::Skip,
                    '7' => self.saved = (self.x, self.y, self.pen),
                    '8' => self.restore(),
                    'D' => self.down(),
                    'E' => {
                        self.x = 0;
                        self.down();
                    }
                    'M' if self.y == self.top => self.scroll_down(1),
                    'M' => self.y = self.y.saturating_sub(1),
                    'c' => {
                        let history = std::mem::take(&mut self.history);
                        *self = Self::new(self.cols, self.rows);
                        self.history = history;
                    }
                    _ => {}
                }
            }
            Mode::Skip => self.mode = Mode::Text,
            Mode::Osc => match c {
                '\u{7}' => self.mode = Mode::Text,
                '\u{1b}' => self.mode = Mode::OscEsc,
                _ => {}
            },
            Mode::OscEsc => self.mode = if c == '\\' { Mode::Text } else { Mode::Osc },
            Mode::Csi => match c {
                '\u{1b}' => self.mode = Mode::Esc,
                '@'..='~' => {
                    self.mode = Mode::Text;
                    self.csi(c);
                }
                c if self.params.len() < 256 => self.params.push(c),
                _ => {}
            },
        }
    }

    fn restore(&mut self) {
        let (x, y, pen) = self.saved;
        (self.x, self.y, self.pen, self.wrap) = (x.min(self.cols - 1), y.min(self.rows - 1), pen, false);
    }

    fn put(&mut self, c: char) {
        let w = 1 + wide(c) as usize;
        if self.wrap || self.x + w > self.cols {
            self.x = 0;
            self.down();
        }
        let y = self.y;
        self.grid[y][self.x] = Cell { c, ..self.pen };
        if w == 2 && self.x + 1 < self.cols {
            self.grid[y][self.x + 1] = Cell { c: '\0', ..self.pen };
        }
        self.wrap = self.x + w >= self.cols;
        self.x = (self.x + w).min(self.cols - 1);
    }

    fn down(&mut self) {
        self.wrap = false;
        if self.y == self.bottom {
            self.scroll_up(1);
        } else if self.y + 1 < self.rows {
            self.y += 1;
        }
    }
    fn empty(&self) -> Vec<Cell> {
        vec![Cell { c: ' ', fg: Color::Default, inverse: false, ..self.pen }; self.cols]
    }
    fn scroll_up(&mut self, n: usize) {
        for _ in 0..n.min(self.rows) {
            let line = self.grid.remove(self.top);
            if self.top == 0 && self.other.is_none() {
                self.push_history(line);
            }
            let e = self.empty();
            self.grid.insert(self.bottom, e);
        }
    }
    fn scroll_down(&mut self, n: usize) {
        for _ in 0..n.min(self.rows) {
            self.grid.remove(self.bottom);
            let e = self.empty();
            self.grid.insert(self.top, e);
        }
    }

    fn csi(&mut self, end: char) {
        let raw = std::mem::take(&mut self.params);
        let private = raw.starts_with(['?', '>', '=', '<']);
        let p: Vec<usize> = raw.trim_start_matches(['?', '>', '=', '<']).split([';', ':']).map(|x| x.parse().unwrap_or(0)).collect();
        let n = p[0].clamp(1, 10_000);
        let arg = |i: usize| p.get(i).copied().unwrap_or(0).max(1) - 1;
        let blank = Cell { c: ' ', fg: Color::Default, inverse: false, ..self.pen };
        if end != 'm' {
            self.wrap = false;
        }
        match end {
            'm' if !private => self.style(&p),
            'A' => self.y = self.y.saturating_sub(n),
            'B' | 'e' => self.y = (self.y + n).min(self.rows - 1),
            'C' | 'a' => self.x = (self.x + n).min(self.cols - 1),
            'D' => self.x = self.x.saturating_sub(n),
            'E' => (self.x, self.y) = (0, (self.y + n).min(self.rows - 1)),
            'F' => (self.x, self.y) = (0, self.y.saturating_sub(n)),
            'G' | '`' => self.x = arg(0).min(self.cols - 1),
            'd' => self.y = arg(0).min(self.rows - 1),
            'H' | 'f' => (self.y, self.x) = (arg(0).min(self.rows - 1), arg(1).min(self.cols - 1)),
            'J' => {
                let (x, y) = (self.x, self.y);
                match p[0] {
                    0 => {
                        self.grid[y][x..].fill(blank);
                        self.grid[y + 1..].iter_mut().for_each(|r| r.fill(blank));
                    }
                    1 => {
                        self.grid[..y].iter_mut().for_each(|r| r.fill(blank));
                        self.grid[y][..=x].fill(blank);
                    }
                    2 => self.grid.iter_mut().for_each(|r| r.fill(blank)),
                    _ => self.history.clear(),
                }
            }
            'K' => {
                let x = self.x;
                let r = &mut self.grid[self.y];
                match p[0] {
                    0 => r[x..].fill(blank),
                    1 => r[..=x].fill(blank),
                    _ => r.fill(blank),
                }
            }
            'X' => {
                let to = (self.x + n).min(self.cols);
                self.grid[self.y][self.x..to].fill(blank);
            }
            'P' | '@' => {
                let n = n.min(self.cols - self.x);
                let part = &mut self.grid[self.y][self.x..];
                if end == 'P' {
                    part.rotate_left(n);
                    let k = part.len() - n;
                    part[k..].fill(blank);
                } else {
                    part.rotate_right(n);
                    part[..n].fill(blank);
                }
            }
            'L' | 'M' if (self.top..=self.bottom).contains(&self.y) => {
                let top = std::mem::replace(&mut self.top, self.y);
                if end == 'L' {
                    self.scroll_down(n);
                } else {
                    // Deleted lines are gone, not scrolled into the history.
                    let keep = std::mem::take(&mut self.history);
                    self.scroll_up(n);
                    self.history = keep;
                }
                self.top = top;
            }
            'S' => self.scroll_up(n),
            'T' if p.len() == 1 => self.scroll_down(n),
            'r' if !private => {
                let bottom = p.get(1).copied().filter(|b| *b > 0).unwrap_or(self.rows).min(self.rows) - 1;
                if arg(0) < bottom {
                    (self.top, self.bottom, self.x, self.y) = (arg(0), bottom, 0, 0);
                }
            }
            's' if !private => self.saved = (self.x, self.y, self.pen),
            'u' if !private => self.restore(),
            'n' if p[0] == 6 => self.reply.extend(format!("\x1b[{};{}R", self.y + 1, self.x + 1).bytes()),
            'n' if p[0] == 5 => self.reply.extend(b"\x1b[0n"),
            'c' if raw.is_empty() || raw == "0" => self.reply.extend(b"\x1b[?1;2c"),
            'h' | 'l' if private => {
                let on = end == 'h';
                for m in p {
                    match m {
                        1 => self.app_keys = on,
                        25 => self.hide_cursor = !on,
                        2004 => self.paste_marks = on,
                        47 | 1047 | 1049 if on && self.other.is_none() => {
                            self.saved = (self.x, self.y, self.pen);
                            self.other = Some(std::mem::replace(&mut self.grid, vec![vec![BLANK; self.cols]; self.rows]));
                        }
                        47 | 1047 | 1049 if !on => {
                            if let Some(g) = self.other.take() {
                                self.grid = g;
                                self.restore();
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn style(&mut self, p: &[usize]) {
        let mut i = 0;
        while i < p.len() {
            let color = |i: &mut usize| match p.get(*i + 1) {
                Some(5) => {
                    *i += 2;
                    p.get(*i).map(|n| Color::Ansi(*n as u8))
                }
                Some(2) => {
                    *i += 4;
                    (*i < p.len()).then(|| Color::Rgb(p[*i - 2] as u8, p[*i - 1] as u8, p[*i] as u8))
                }
                _ => None,
            };
            match p[i] {
                0 => self.pen = BLANK,
                7 => self.pen.inverse = true,
                27 => self.pen.inverse = false,
                n @ 30..=37 => self.pen.fg = Color::Ansi(n as u8 - 30),
                n @ 40..=47 => self.pen.bg = Color::Ansi(n as u8 - 40),
                n @ 90..=97 => self.pen.fg = Color::Ansi(n as u8 - 82),
                n @ 100..=107 => self.pen.bg = Color::Ansi(n as u8 - 92),
                38 => self.pen.fg = color(&mut i).unwrap_or_default(),
                48 => self.pen.bg = color(&mut i).unwrap_or_default(),
                39 => self.pen.fg = Color::Default,
                49 => self.pen.bg = Color::Default,
                _ => {}
            }
            i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &Screen) -> String {
        s.grid.iter().map(|r| r.iter().map(|c| c.c).collect::<String>().trim_end().to_owned()).collect::<Vec<_>>().join("\n").trim_end().into()
    }

    #[test]
    fn moves_erases_scrolls_and_colors() {
        let mut s = Screen::new(10, 3);
        s.feed(b"one\r\ntwo\r\nthree\r\nfour");
        assert_eq!(text(&s), "two\nthree\nfour");
        assert_eq!(s.history.len(), 1);
        s.feed(b"\x1b[1;1H\x1b[2K\x1b[31mred\x1b[0m\x1b[6n");
        assert_eq!(s.grid[0][0].fg, Color::Ansi(1));
        assert_eq!(s.reply, b"\x1b[1;4R");
        s.feed(b"\x1b[?1049hfull\x1b[?1049l");
        assert_eq!(text(&s), "red\nthree\nfour");
        s.feed("\x1b]0;title\x07\x1b[3;1Hé日x".as_bytes());
        assert_eq!(s.x, 4);
        s.feed(b"\x1b[3;1H\x1b[K0123456789ab");
        assert_eq!(text(&s), "three\n0123456789\nab");
    }

    #[test]
    fn garbage_and_resizing_never_break_it() {
        let mut seed = 99u64;
        let mut r = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        let mut s = Screen::new(20, 6);
        let alphabet = b"\x1b[;?0123459ABCDEFGHJKLMPSTXdfhlmnrsu@78c()\r\n\t\x08ab\xe6\x97\xa5\xff";
        for _ in 0..60_000 {
            s.feed(&[alphabet[r(alphabet.len())]]);
            if r(400) == 0 {
                s.resize(1 + r(40), 1 + r(12));
            }
            assert!(s.x < s.cols && s.y < s.rows && s.grid.len() == s.rows && s.grid.iter().all(|l| l.len() == s.cols));
        }
    }
}
