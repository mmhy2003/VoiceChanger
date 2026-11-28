//! The global Start/Stop hotkey: parsing, recording and registering a key combination.

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use crate::window::Waker;

/// A key with at least one of Ctrl, Alt or Shift.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Combo {
    /// Only Ctrl, Alt and Shift.
    pub mods: Modifiers,
    pub code: Code,
}

/// The modifiers a combo can hold.
const COMBO_MODS: Modifiers = Modifiers::CONTROL
    .union(Modifiers::ALT)
    .union(Modifiers::SHIFT);

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ComboError {
    #[error("Press a key combination.")]
    Empty,
    #[error("Add Ctrl, Alt or Shift to the key.")]
    NeedsModifier,
    #[error("Unknown key \"{0}\".")]
    UnknownKey(String),
}
/// The keys a hotkey can use, with their key code and display name. The names match GPUI's
/// `Keystroke::key` case-insensitively; they are the names settings.toml has always saved.
/// Escape is not in the list: it cancels recording.
const KEYS: &[(Code, &str)] = &[
    (Code::KeyA, "A"),
    (Code::KeyB, "B"),
    (Code::KeyC, "C"),
    (Code::KeyD, "D"),
    (Code::KeyE, "E"),
    (Code::KeyF, "F"),
    (Code::KeyG, "G"),
    (Code::KeyH, "H"),
    (Code::KeyI, "I"),
    (Code::KeyJ, "J"),
    (Code::KeyK, "K"),
    (Code::KeyL, "L"),
    (Code::KeyM, "M"),
    (Code::KeyN, "N"),
    (Code::KeyO, "O"),
    (Code::KeyP, "P"),
    (Code::KeyQ, "Q"),
    (Code::KeyR, "R"),
    (Code::KeyS, "S"),
    (Code::KeyT, "T"),
    (Code::KeyU, "U"),
    (Code::KeyV, "V"),
    (Code::KeyW, "W"),
    (Code::KeyX, "X"),
    (Code::KeyY, "Y"),
    (Code::KeyZ, "Z"),
    (Code::Digit0, "0"),
    (Code::Digit1, "1"),
    (Code::Digit2, "2"),
    (Code::Digit3, "3"),
    (Code::Digit4, "4"),
    (Code::Digit5, "5"),
    (Code::Digit6, "6"),
    (Code::Digit7, "7"),
    (Code::Digit8, "8"),
    (Code::Digit9, "9"),
    (Code::F1, "F1"),
    (Code::F2, "F2"),
    (Code::F3, "F3"),
    (Code::F4, "F4"),
    (Code::F5, "F5"),
    (Code::F6, "F6"),
    (Code::F7, "F7"),
    (Code::F8, "F8"),
    (Code::F9, "F9"),
    (Code::F10, "F10"),
    (Code::F11, "F11"),
    (Code::F12, "F12"),
    (Code::Space, "Space"),
    (Code::Insert, "Insert"),
    (Code::Delete, "Delete"),
    (Code::Home, "Home"),
    (Code::End, "End"),
    (Code::PageUp, "PageUp"),
    (Code::PageDown, "PageDown"),
    (Code::ArrowUp, "Up"),
    (Code::ArrowDown, "Down"),
    (Code::ArrowLeft, "Left"),
    (Code::ArrowRight, "Right"),
];

/// Ctrl, Alt and Shift as hotkey modifiers.
pub fn modifiers(ctrl: bool, alt: bool, shift: bool) -> Modifiers {
    let mut mods = Modifiers::empty();
    mods.set(Modifiers::CONTROL, ctrl);
    mods.set(Modifiers::ALT, alt);
    mods.set(Modifiers::SHIFT, shift);
    mods
}

/// A key name with its first letter in upper case: "tab" -> "Tab".
fn display_name(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

fn key_name(code: Code) -> &'static str {
    KEYS.iter()
        .find(|(c, _)| *c == code)
        .map(|&(_, name)| name)
        .expect("a combo only holds keys from KEYS")
}

impl Combo {
    /// Needs a key from `KEYS` (any case) and Ctrl, Alt or Shift. Other modifiers are dropped.
    pub fn from_name(mods: Modifiers, name: &str) -> Result<Self, ComboError> {
        let &(code, _) = KEYS
            .iter()
            .find(|(_, n)| n.eq_ignore_ascii_case(name))
            .ok_or_else(|| ComboError::UnknownKey(display_name(name)))?;
        let mods = mods & COMBO_MODS;
        if mods.is_empty() {
            return Err(ComboError::NeedsModifier);
        }
        Ok(Self { mods, code })
    }

    /// Parses "Ctrl+Alt+V": modifier and key names are case-insensitive and the key comes last.
    pub fn parse(s: &str) -> Result<Self, ComboError> {
        if s.trim().is_empty() {
            return Err(ComboError::Empty);
        }
        let mut tokens: Vec<&str> = s.split('+').map(str::trim).collect();
        let key_name = tokens.pop().unwrap_or_default();
        if key_name.is_empty() {
            return Err(ComboError::Empty);
        }
        let mut mods = Modifiers::empty();
        for token in tokens {
            match token.to_ascii_lowercase().as_str() {
                "ctrl" => mods |= Modifiers::CONTROL,
                "alt" => mods |= Modifiers::ALT,
                "shift" => mods |= Modifiers::SHIFT,
                _ => return Err(ComboError::UnknownKey(token.to_owned())),
            }
        }
        Self::from_name(mods, key_name)
    }

    pub fn hotkey(&self) -> HotKey {
        HotKey::new(Some(self.mods), self.code)
    }
}

impl fmt::Display for Combo {
    /// "Ctrl+Alt+Shift+V", in that order.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (flag, name) in [
            (Modifiers::CONTROL, "Ctrl"),
            (Modifiers::ALT, "Alt"),
            (Modifiers::SHIFT, "Shift"),
        ] {
            if self.mods.contains(flag) {
                write!(f, "{name}+")?;
            }
        }
        f.write_str(key_name(self.code))
    }
}

/// What a key press does while a hotkey is being recorded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordOutcome {
    Cancel,
    Combo(Combo),
    Invalid(String),
}

/// Escape cancels; any other key must be in `KEYS` and needs a modifier.
pub fn record_key(name: &str, mods: Modifiers) -> RecordOutcome {
    if name.eq_ignore_ascii_case("escape") {
        return RecordOutcome::Cancel;
    }
    match Combo::from_name(mods, name) {
        Ok(combo) => RecordOutcome::Combo(combo),
        Err(e) => RecordOutcome::Invalid(e.to_string()),
    }
}

/// The registered global hotkey, and whether it was pressed since the last check.
pub struct Hotkeys {
    manager: Option<GlobalHotKeyManager>,
    current: Option<HotKey>,
    pressed: Arc<AtomicBool>,
    /// Shared with the process-wide handler and taken back on drop, so the waker is dropped
    /// on the UI thread rather than wherever the handler is next replaced.
    waker: Arc<Mutex<Option<Waker>>>,
}

impl Hotkeys {
    /// Creates the manager on the UI thread. A press sets `pressed` and wakes the app, so it is
    /// seen while minimised or hidden in the tray.
    pub fn new(waker: Waker) -> Self {
        let pressed = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&pressed);
        let waker = Arc::new(Mutex::new(Some(waker)));
        let handler_waker = Arc::clone(&waker);
        GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
            if e.state == HotKeyState::Pressed {
                flag.store(true, Ordering::Relaxed);
                if let Some(waker) = &*handler_waker.lock().unwrap_or_else(PoisonError::into_inner)
                {
                    waker.wake();
                }
            }
        }));
        let manager = GlobalHotKeyManager::new()
            .inspect_err(|e| tracing::error!("global hotkeys unavailable: {e}"))
            .ok();
        Self {
            manager,
            current: None,
            pressed,
            waker,
        }
    }

    /// Unregisters the current hotkey and registers `combo`. On failure nothing is registered.
    /// Clearing always succeeds, even without a manager.
    pub fn set(&mut self, combo: Option<Combo>) -> Result<(), String> {
        let Some(manager) = &self.manager else {
            return match combo {
                Some(_) => Err("Global hotkeys are unavailable.".into()),
                None => Ok(()),
            };
        };
        if let Some(old) = self.current.take()
            && let Err(e) = manager.unregister(old)
        {
            tracing::warn!("could not unregister the hotkey: {e}");
        }
        let Some(combo) = combo else {
            return Ok(());
        };
        let hotkey = combo.hotkey();
        match manager.register(hotkey) {
            Ok(()) => {
                self.current = Some(hotkey);
                Ok(())
            }
            Err(e) => {
                tracing::warn!(%combo, "could not register the hotkey: {e}");
                Err(format!("{combo} is already used by another app."))
            }
        }
    }

    /// Whether the hotkey was pressed since the last call.
    pub fn take_pressed(&self) -> bool {
        self.pressed.swap(false, Ordering::Relaxed)
    }
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        drop(
            self.waker
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The global handler outlives `Hotkeys` and is replaced from whichever thread makes the
    /// next one, so it must not keep the app's `Waker`.
    #[test]
    fn dropping_hotkeys_drops_the_waker() {
        let (waker, mut rx) = crate::window::waker();
        drop(Hotkeys::new(waker));
        assert!(rx.is_closed(), "the global handler kept the waker");
    }

    #[test]
    fn parse_format_round_trip() {
        for s in ["Ctrl+Alt+V", "Shift+F9"] {
            assert_eq!(Combo::parse(s).unwrap().to_string(), s);
        }
        assert_eq!(
            Combo::parse("ctrl+shift+1").unwrap().to_string(),
            "Ctrl+Shift+1"
        );
        assert_eq!(
            Combo::parse(" Shift + alt + ctrl + up ")
                .unwrap()
                .to_string(),
            "Ctrl+Alt+Shift+Up"
        );
        assert_eq!(
            Combo::parse("Ctrl+Alt+V").unwrap(),
            Combo {
                mods: Modifiers::CONTROL | Modifiers::ALT,
                code: Code::KeyV
            }
        );
    }

    #[test]
    fn every_key_round_trips() {
        for &(code, name) in KEYS {
            let combo = Combo::parse(&format!("Ctrl+{name}")).unwrap();
            assert_eq!(combo.code, code);
            assert_eq!(combo.to_string(), format!("Ctrl+{name}"));
            let lower = Combo::parse(&format!("shift+{}", name.to_ascii_lowercase())).unwrap();
            assert_eq!(
                lower,
                Combo {
                    mods: Modifiers::SHIFT,
                    code
                }
            );
        }
    }

    #[test]
    fn old_saved_strings_still_parse() {
        for (s, mods, code) in [
            (
                "Ctrl+Alt+V",
                Modifiers::CONTROL | Modifiers::ALT,
                Code::KeyV,
            ),
            ("Shift+F9", Modifiers::SHIFT, Code::F9),
            (
                "ctrl+shift+1",
                Modifiers::CONTROL | Modifiers::SHIFT,
                Code::Digit1,
            ),
            (" Shift + alt + ctrl + up ", COMBO_MODS, Code::ArrowUp),
            ("Alt+Space", Modifiers::ALT, Code::Space),
        ] {
            assert_eq!(Combo::parse(s), Ok(Combo { mods, code }), "{s}");
        }
    }

    #[test]
    fn modifier_required() {
        assert_eq!(Combo::parse("V"), Err(ComboError::NeedsModifier));
        assert_eq!(
            Combo::from_name(Modifiers::empty(), "V"),
            Err(ComboError::NeedsModifier)
        );
        assert_eq!(Combo::parse(""), Err(ComboError::Empty));
        assert_eq!(Combo::parse("  "), Err(ComboError::Empty));
        assert_eq!(
            ComboError::NeedsModifier.to_string(),
            "Add Ctrl, Alt or Shift to the key."
        );
    }

    #[test]
    fn unknown_key_rejected() {
        assert_eq!(
            Combo::parse("Ctrl+Foo"),
            Err(ComboError::UnknownKey("Foo".into()))
        );
        assert_eq!(
            ComboError::UnknownKey("Foo".into()).to_string(),
            "Unknown key \"Foo\"."
        );
        assert_eq!(
            Combo::parse("Ctrl+Escape"),
            Err(ComboError::UnknownKey("Escape".into()))
        );
        assert_eq!(
            Combo::from_name(Modifiers::empty(), "Foo"),
            Err(ComboError::UnknownKey("Foo".into()))
        );
    }

    #[test]
    fn key_names_map() {
        let code = |name| Combo::from_name(Modifiers::CONTROL, name).map(|c| c.code);
        assert_eq!(code("v"), Ok(Code::KeyV));
        assert_eq!(code("1"), Ok(Code::Digit1));
        assert_eq!(code("F9"), Ok(Code::F9));
        assert_eq!(code("space"), Ok(Code::Space));
        assert_eq!(code("left"), Ok(Code::ArrowLeft));
        assert_eq!(code("escape"), Err(ComboError::UnknownKey("Escape".into())));
    }

    #[test]
    fn combo_to_hotkey() {
        let combo = Combo::parse("Ctrl+Shift+F9").unwrap();
        assert_eq!(
            combo.hotkey(),
            HotKey::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::F9)
        );
        let combo = Combo::parse("Alt+Space").unwrap();
        assert_eq!(
            combo.hotkey(),
            HotKey::new(Some(Modifiers::ALT), Code::Space)
        );
    }

    #[test]
    fn record_key_cases() {
        assert_eq!(
            record_key("Escape", Modifiers::CONTROL),
            RecordOutcome::Cancel
        );
        assert_eq!(
            record_key("escape", Modifiers::empty()),
            RecordOutcome::Cancel
        );
        assert_eq!(
            record_key("v", Modifiers::CONTROL | Modifiers::ALT),
            RecordOutcome::Combo(Combo::parse("Ctrl+Alt+V").unwrap())
        );
        assert_eq!(
            record_key("v", Modifiers::empty()),
            RecordOutcome::Invalid("Add Ctrl, Alt or Shift to the key.".into())
        );
        for name in ["tab", "Tab"] {
            assert_eq!(
                record_key(name, Modifiers::CONTROL),
                RecordOutcome::Invalid("Unknown key \"Tab\".".into())
            );
        }
    }

    #[test]
    fn keys_outside_the_list_rejected() {
        for name in ["tab", "enter", "minus", "f13"] {
            assert_eq!(
                Combo::from_name(Modifiers::CONTROL, name),
                Err(ComboError::UnknownKey(display_name(name)))
            );
        }
        assert_eq!(display_name("tab"), "Tab");
        assert_eq!(display_name("f13"), "F13");
    }

    #[test]
    fn extra_modifiers_dropped() {
        let combo = Combo::from_name(Modifiers::CONTROL | Modifiers::META, "v").unwrap();
        assert_eq!(combo.mods, Modifiers::CONTROL);
    }

    #[test]
    fn trailing_plus_is_empty() {
        assert_eq!(Combo::parse("Ctrl+"), Err(ComboError::Empty));
        assert_eq!(Combo::parse("Ctrl + "), Err(ComboError::Empty));
    }

    #[test]
    fn clearing_without_a_manager_succeeds() {
        let mut hotkeys = Hotkeys {
            manager: None,
            current: None,
            pressed: Arc::default(),
            waker: Arc::default(),
        };
        assert_eq!(hotkeys.set(None), Ok(()));
        assert_eq!(
            hotkeys.set(Some(Combo::parse("Ctrl+V").unwrap())),
            Err("Global hotkeys are unavailable.".into())
        );
    }
}
