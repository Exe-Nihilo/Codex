//! Shortcuts as text, "Ctrl+Shift+P", and back.

use eframe::egui::{Key, Modifiers};

pub fn parse(s: &str) -> Option<(Modifiers, Key)> {
    let (mut m, mut key) = (Modifiers::NONE, None);
    for p in s.split('+').map(str::trim) {
        match p.to_ascii_lowercase().as_str() {
            "ctrl" => m = m | Modifiers::COMMAND,
            "shift" => m = m | Modifiers::SHIFT,
            "alt" => m = m | Modifiers::ALT,
            _ => key = Some(Key::from_name(p)?),
        }
    }
    key.map(|k| (m, k))
}

pub fn name(m: Modifiers, k: Key) -> String {
    let held = [(m.command || m.ctrl, "Ctrl+"), (m.alt, "Alt+"), (m.shift, "Shift+")];
    held.iter().filter(|h| h.0).map(|h| h.1).collect::<String>() + k.name()
}

/// Keys that would get in the way of writing without Ctrl or Alt.
pub fn usable(m: Modifiers, k: Key) -> bool {
    m.command || m.ctrl || m.alt || (Key::F1..=Key::F35).contains(&k)
}

/// The more keys have to be held, the earlier a shortcut is looked at:
/// otherwise Ctrl+S would take Ctrl+Shift+S.
pub fn held(m: Modifiers) -> usize {
    [m.command || m.ctrl, m.alt, m.shift].iter().filter(|h| **h).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_usual_shortcut_is_understood() {
        let mut seen = std::collections::HashSet::new();
        for (name_, keys, _) in crate::app::MENUS.iter().flat_map(|m| m.1).filter(|e| !e.1.is_empty()) {
            let (m, k) = parse(keys).unwrap_or_else(|| panic!("{name_}: {keys}"));
            assert_eq!(parse(&name(m, k)), Some((m, k)));
            assert!(usable(m, k) && seen.insert(name(m, k)), "{keys} twice");
        }
        assert!(parse("Ctrl").is_none() && parse("Ctrl+Nonsense").is_none() && !usable(Modifiers::SHIFT, Key::A));
    }
}
