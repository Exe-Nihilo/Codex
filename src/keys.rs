//! Keybinds as text, "Ctrl+Shift+P", and back.

use eframe::egui::{Event, InputState, Key, Modifiers};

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

/// The two steps of "Ctrl+K, Ctrl+D".
pub fn chord(s: &str) -> Option<[(Modifiers, Key); 2]> {
    let (a, b) = s.split_once(", ")?;
    Some([parse(a)?, parse(b)?])
}

/// Whether both can't be keybinds at once: the first step of one may not be all
/// of another.
pub fn clash(a: &str, b: &str) -> bool {
    let begins = |a: &str, b: &str| a.strip_prefix(b).is_some_and(|r| r.is_empty() || r.starts_with(", "));
    !a.is_empty() && !b.is_empty() && (begins(a, b) || begins(b, a))
}

/// The key that was pressed, and nothing that it would do elsewhere.
pub fn take_any(i: &mut InputState) -> Option<(Modifiers, Key)> {
    let k = i.events.iter().find_map(|e| match e {
        Event::Key { key, pressed: true, modifiers, .. } if !is_held(*key) => Some((*modifiers, *key)),
        // What egui makes of these three.
        Event::Copy => Some((Modifiers::COMMAND, Key::C)),
        Event::Cut => Some((Modifiers::COMMAND, Key::X)),
        Event::Paste(_) => Some((Modifiers::COMMAND, Key::V)),
        _ => None,
    })?;
    i.events.retain(|e| !matches!(e, Event::Key { pressed: true, .. } | Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_)));
    Some(k)
}

fn keys_held(m: Modifiers) -> String {
    let held = [(m.command || m.ctrl, "Ctrl+"), (m.alt, "Alt+"), (m.shift, "Shift+")];
    held.iter().filter(|h| h.0).map(|h| h.1).collect()
}

pub fn name(m: Modifiers, k: Key) -> String {
    keys_held(m) + k.name()
}

/// The one keybind with the mouse wheel, and its usual keys.
pub const ZOOM: (&str, &str) = ("Change the size of code", "Ctrl+Wheel");

/// Tapping Shift two times, which is a keybind as well.
pub const TWICE: &str = "Shift+Shift";

/// Notices when Shift is tapped twice with nothing in between.
#[derive(Default)]
pub struct Twice {
    down: Option<f64>,
    /// When the first tap ended.
    first: Option<f64>,
}

impl Twice {
    /// The longest a tap takes, and the pause between two.
    const TAP: f64 = 0.35;

    pub fn pressed(&mut self, events: &[Event], now: f64) -> bool {
        let mut twice = false;
        for e in events {
            match e {
                Event::Key { key: Key::ShiftLeft | Key::ShiftRight, pressed, repeat, modifiers: m, .. } if !m.ctrl && !m.command && !m.alt => {
                    if *repeat {
                        // Held down.
                    } else if *pressed {
                        self.first = self.first.filter(|t| now - t < Self::TAP);
                        self.down = Some(now);
                    } else if self.down.take().is_some_and(|t| now - t < Self::TAP) {
                        twice |= self.first.is_some();
                        self.first = if self.first.is_some() { None } else { Some(now) };
                    } else {
                        self.first = None;
                    }
                }
                Event::Key { .. } | Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_) | Event::Ime(_) | Event::PointerButton { .. } | Event::MouseWheel { .. } | Event::WindowFocused(_) => *self = Self::default(),
                _ => {}
            }
        }
        twice
    }
}

/// Ctrl, Shift and so on, which are no keybind without another key.
pub fn is_held(k: Key) -> bool {
    matches!(k, Key::ShiftLeft | Key::ShiftRight | Key::ControlLeft | Key::ControlRight | Key::AltLeft | Key::AltRight | Key::SuperLeft | Key::SuperRight)
}

/// What has to be held for "Ctrl+Wheel".
pub fn wheel(s: &str) -> Option<Modifiers> {
    parse(&format!("{}A", s.strip_suffix("Wheel")?)).map(|k| k.0).filter(|m| *m != Modifiers::NONE)
}

/// Without a key, the wheel scrolls.
pub fn wheel_name(m: Modifiers) -> Option<String> {
    Some(keys_held(m)).filter(|h| !h.is_empty()).map(|h| h + "Wheel")
}

/// Takes a keybind from what was pressed, and the letter that Windows sends along
/// with Alt: otherwise Alt+O would also write an "o".
pub fn take(i: &mut InputState, m: Modifiers, k: Key) -> bool {
    // Without a number pad, + is on the key of = and needs no Shift here.
    let hit = i.consume_key(m, k) || (k == Key::Plus && i.consume_key(m, Key::Equals));
    if hit {
        i.events.retain(|e| !matches!(e, Event::Text(_)));
    }
    hit
}

/// Keys that would get in the way of writing without Ctrl or Alt.
pub fn usable(m: Modifiers, k: Key) -> bool {
    !is_held(k) && (m.command || m.ctrl || m.alt || (Key::F1..=Key::F35).contains(&k))
}

/// The more keys have to be held, the earlier a keybind is looked at:
/// otherwise Ctrl+S would take Ctrl+Shift+S.
pub fn held(m: Modifiers) -> usize {
    [m.command || m.ctrl, m.alt, m.shift].iter().filter(|h| **h).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_keybind_writes_nothing() {
        let ctx = eframe::egui::Context::default();
        let press = |key, modifiers| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let mut seen = vec![];
        for (events, took) in [(vec![press(Key::O, Modifiers::ALT), Event::Text("o".into())], true), (vec![press(Key::O, Modifiers::NONE), Event::Text("o".into())], false)] {
            let input = eframe::egui::RawInput { events, ..Default::default() };
            let mut full = ctx.run_ui(input, |ui| {
                assert_eq!(ui.input_mut(|i| take(i, Modifiers::ALT, Key::O)), took);
                seen.push(ui.input(|i| i.events.iter().any(|e| matches!(e, Event::Text(_)))));
            });
            full.textures_delta.clear();
        }
        assert_eq!(seen, [false, true]);
    }

    #[test]
    fn keybinds_can_have_two_steps() {
        let k = |m, k| (m, k);
        assert_eq!(chord("Ctrl+K, Ctrl+D"), Some([k(Modifiers::COMMAND, Key::K), k(Modifiers::COMMAND, Key::D)]));
        assert_eq!((chord("Ctrl+K"), parse("Ctrl+K, Ctrl+D")), (None, None));
        assert!(clash("Ctrl+K", "Ctrl+K, Ctrl+D") && clash("Ctrl+K, Ctrl+D", "Ctrl+K") && clash("F5", "F5"));
        assert!(!clash("Ctrl+K, Ctrl+D", "Ctrl+K, Ctrl+F") && !clash("F1", "F12") && !clash("", ""));
    }

    #[test]
    fn shift_is_tapped_twice() {
        let key = |key, pressed, modifiers| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        let run = |v: &[(f64, Event)]| {
            let mut t = Twice::default();
            v.iter().filter(|(at, e)| t.pressed(std::slice::from_ref(e), *at)).count()
        };
        let tap = |at: f64, m| [(at, key(Key::ShiftLeft, true, m)), (at + 0.08, key(Key::ShiftLeft, false, m))];
        let (s, none) = (Modifiers::SHIFT, Modifiers::NONE);
        assert_eq!(run(&[tap(1.0, s), tap(1.2, none)].concat()), 1);
        assert_eq!(run(&[tap(1.0, s), tap(1.2, s), tap(1.4, s)].concat()), 1);
        assert_eq!(run(&[tap(1.0, s), tap(2.0, s)].concat()), 0);
        assert_eq!(run(&[tap(1.0, s | Modifiers::ALT), tap(1.2, s | Modifiers::ALT)].concat()), 0);
        // A capital letter, before or within the second.
        assert_eq!(run(&[&tap(1.0, s)[..], &[(1.1, key(Key::A, true, none))], &tap(1.2, s)].concat()), 0);
        let [down, up] = tap(1.2, s);
        assert_eq!(run(&[&tap(1.0, s)[..], &[down, (1.22, Event::Text("A".into())), up]].concat()), 0);
        // Held too long.
        assert_eq!(run(&[&tap(1.0, s)[..], &[(1.2, key(Key::ShiftLeft, true, s)), (1.9, key(Key::ShiftLeft, false, s))]].concat()), 0);
    }

    #[test]
    fn the_wheel_needs_a_key() {
        assert_eq!(wheel(ZOOM.1), Some(Modifiers::COMMAND));
        for m in [Modifiers::ALT, Modifiers::COMMAND | Modifiers::SHIFT] {
            assert_eq!(wheel(&wheel_name(m).unwrap()), Some(m));
        }
        assert!(wheel("").is_none() && wheel("Wheel").is_none() && wheel("Ctrl+A").is_none() && wheel_name(Modifiers::NONE).is_none());
    }

    #[test]
    fn every_usual_keybind_is_understood() {
        let mut seen = std::collections::HashSet::new();
        for (name_, keys, _) in crate::app::MENUS.iter().flat_map(|m| m.1).filter(|e| !e.1.is_empty() && e.1 != TWICE) {
            let steps = chord(keys).map(Vec::from).or_else(|| Some(vec![parse(keys)?])).unwrap_or_else(|| panic!("{name_}: {keys}"));
            for (m, k) in &steps {
                assert_eq!(parse(&name(*m, *k)), Some((*m, *k)));
                assert!(usable(*m, *k));
            }
            assert!(!seen.iter().any(|s: &String| clash(s, keys)), "{keys} twice");
            seen.insert(keys.to_string());
        }
        assert!(parse("Ctrl").is_none() && parse("Ctrl+Nonsense").is_none() && !usable(Modifiers::SHIFT, Key::A));
        assert!(parse(TWICE).is_none() && !usable(Modifiers::COMMAND, Key::ShiftLeft));
    }
}
