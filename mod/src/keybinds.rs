//! Client-side rebindable flight controls persisted to `<instance>/config/skycraft/keybinds.cfg`.

use crate::game::lock;
use mod_api::ClientHost;
use std::path::PathBuf;
use std::sync::Mutex;

/// One bindable flight control action in the Helm Dashboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlightControl {
    Forward,
    Backward,
    Left,
    Right,
    Climb,
    Descend,
    HoverToggle,
}

impl FlightControl {
    pub const ALL: [Self; 7] = [
        Self::Forward,
        Self::Backward,
        Self::Left,
        Self::Right,
        Self::Climb,
        Self::Descend,
        Self::HoverToggle,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Forward => "Forward",
            Self::Backward => "Reverse",
            Self::Left => "Turn Left",
            Self::Right => "Turn Right",
            Self::Climb => "Climb",
            Self::Descend => "Descend",
            Self::HoverToggle => "Hover Lock",
        }
    }

    pub fn config_key(self) -> &'static str {
        match self {
            Self::Forward => "forward",
            Self::Backward => "backward",
            Self::Left => "left",
            Self::Right => "right",
            Self::Climb => "climb",
            Self::Descend => "descend",
            Self::HoverToggle => "hover",
        }
    }
}

/// Complete client keybind set for Skycraft piloting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyBindings {
    pub forward: String,
    pub backward: String,
    pub left: String,
    pub right: String,
    pub climb: String,
    pub descend: String,
    pub hover_toggle: String,
}

impl Default for KeyBindings {
    fn default() -> Self {
        Self {
            forward: "key.keyboard.w".to_owned(),
            backward: "key.keyboard.s".to_owned(),
            left: "key.keyboard.a".to_owned(),
            right: "key.keyboard.d".to_owned(),
            climb: "key.keyboard.space".to_owned(),
            descend: "key.keyboard.left.shift".to_owned(),
            hover_toggle: "key.keyboard.h".to_owned(),
        }
    }
}

impl KeyBindings {
    pub fn get(&self, control: FlightControl) -> &str {
        match control {
            FlightControl::Forward => &self.forward,
            FlightControl::Backward => &self.backward,
            FlightControl::Left => &self.left,
            FlightControl::Right => &self.right,
            FlightControl::Climb => &self.climb,
            FlightControl::Descend => &self.descend,
            FlightControl::HoverToggle => &self.hover_toggle,
        }
    }

    pub fn set(&mut self, control: FlightControl, key: String) {
        let norm = normalize_key_name(&key);
        match control {
            FlightControl::Forward => self.forward = norm,
            FlightControl::Backward => self.backward = norm,
            FlightControl::Left => self.left = norm,
            FlightControl::Right => self.right = norm,
            FlightControl::Climb => self.climb = norm,
            FlightControl::Descend => self.descend = norm,
            FlightControl::HoverToggle => self.hover_toggle = norm,
        }
    }

    pub fn encode(&self) -> String {
        let mut out = String::new();
        for c in FlightControl::ALL {
            out.push_str(c.config_key());
            out.push('=');
            out.push_str(self.get(c));
            out.push('\n');
        }
        out
    }

    pub fn decode(text: &str) -> Self {
        let mut b = Self::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim();
            if v.is_empty() {
                continue;
            }
            match k.trim() {
                "forward" => b.forward = normalize_key_name(v),
                "backward" => b.backward = normalize_key_name(v),
                "left" => b.left = normalize_key_name(v),
                "right" => b.right = normalize_key_name(v),
                "climb" => b.climb = normalize_key_name(v),
                "descend" => b.descend = normalize_key_name(v),
                "hover" => b.hover_toggle = normalize_key_name(v),
                _ => {}
            }
        }
        b
    }
}

/// Normalizes key names from `screen_key_pressed_pre`, `input_key`, and `is_key_down` into
/// vanilla's canonical physical key format (`key.keyboard.<name>`).
pub fn normalize_key_name(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.starts_with("key.keyboard.") || trimmed.starts_with("key.mouse.") {
        return trimmed;
    }
    let mapped = match trimmed.as_str() {
        "left shift" | "left_shift" | "lshift" | "shift" => "left.shift",
        "right shift" | "right_shift" | "rshift" => "right.shift",
        "left control" | "left_control" | "left ctrl" | "lctrl" | "ctrl" | "control" => {
            "left.control"
        }
        "right control" | "right_control" | "right ctrl" | "rctrl" => "right.control",
        "left alt" | "left_alt" | "lalt" | "alt" => "left.alt",
        "right alt" | "right_alt" | "ralt" => "right.alt",
        "up" | "arrowup" | "arrow_up" => "up",
        "down" | "arrowdown" | "arrow_down" => "down",
        "left" | "arrowleft" | "arrow_left" => "left",
        "right" | "arrowright" | "arrow_right" => "right",
        "return" | "enter" => "enter",
        " " | "spacebar" | "space" => "space",
        other => other,
    };
    format!("key.keyboard.{}", mapped.replace([' ', '_'], "."))
}

/// Compact uppercase key badge for buttons & Pilot HUD (e.g. `key.keyboard.left.shift` → `LSHF`).
pub fn short_key_label(key: &str) -> String {
    let norm = normalize_key_name(key);
    let body = norm
        .strip_prefix("key.keyboard.")
        .or_else(|| norm.strip_prefix("key.mouse."))
        .unwrap_or(&norm);
    match body {
        "space" => "SPC".to_owned(),
        "left.shift" => "LSHF".to_owned(),
        "right.shift" => "RSHF".to_owned(),
        "left.control" => "LCTL".to_owned(),
        "right.control" => "RCTL".to_owned(),
        "left.alt" => "LALT".to_owned(),
        "right.alt" => "RALT".to_owned(),
        "enter" => "ENT".to_owned(),
        "tab" => "TAB".to_owned(),
        "up" => "UP".to_owned(),
        "down" => "DN".to_owned(),
        "left" => "LT".to_owned(),
        "right" => "RT".to_owned(),
        other => other.to_ascii_uppercase(),
    }
}

struct StoredBinds {
    loaded_path: Option<PathBuf>,
    binds: KeyBindings,
}

static STORE: Mutex<StoredBinds> = Mutex::new(StoredBinds {
    loaded_path: None,
    binds: KeyBindings {
        forward: String::new(),
        backward: String::new(),
        left: String::new(),
        right: String::new(),
        climb: String::new(),
        descend: String::new(),
        hover_toggle: String::new(),
    },
});

fn ensure_initialized(store: &mut StoredBinds) {
    if store.binds.forward.is_empty() {
        store.binds = KeyBindings::default();
    }
}

fn config_path(host: &dyn ClientHost) -> PathBuf {
    host.instance_dir()
        .join("config")
        .join("skycraft")
        .join("keybinds.cfg")
}

/// Loads persisted keybinds from `<instance>/config/skycraft/keybinds.cfg` once per session.
pub fn ensure_loaded(host: &dyn ClientHost) {
    let path = config_path(host);
    let mut s = lock(&STORE);
    ensure_initialized(&mut s);
    if s.loaded_path.as_ref() == Some(&path) {
        return;
    }
    s.loaded_path = Some(path.clone());
    if let Ok(text) = std::fs::read_to_string(&path) {
        s.binds = KeyBindings::decode(&text);
    }
}

pub fn snapshot() -> KeyBindings {
    let mut s = lock(&STORE);
    ensure_initialized(&mut s);
    s.binds.clone()
}

pub fn set_binding(host: &dyn ClientHost, control: FlightControl, raw_key: &str) {
    let path = config_path(host);
    let text = {
        let mut s = lock(&STORE);
        ensure_initialized(&mut s);
        s.binds.set(control, raw_key.to_owned());
        s.loaded_path = Some(path.clone());
        s.binds.encode()
    };
    save_file(&path, &text);
}

pub fn reset_defaults(host: &dyn ClientHost) {
    let path = config_path(host);
    let text = {
        let mut s = lock(&STORE);
        s.binds = KeyBindings::default();
        s.loaded_path = Some(path.clone());
        s.binds.encode()
    };
    save_file(&path, &text);
}

fn save_file(path: &PathBuf, text: &str) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, text);
}
