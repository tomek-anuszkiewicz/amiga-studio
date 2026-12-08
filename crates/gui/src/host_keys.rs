//! GUI key labels and shortcut positions.

pub use exchange::host_keys::*;

/// Frontend bindings name physical key positions, excluding derived text commands.
fn frontend_key(name: &str) -> Option<egui::Key> {
    use egui::Key;
    let key = Key::from_name(name)?;
    match key {
        Key::Copy
        | Key::Cut
        | Key::Paste
        | Key::Colon
        | Key::Plus
        | Key::Pipe
        | Key::Questionmark
        | Key::Exclamationmark
        | Key::OpenCurlyBracket
        | Key::CloseCurlyBracket => None,
        _ => Some(key),
    }
}

/// Resolve a frontend binding independently of whether the guest has this key.
pub fn frontend_key_position(name: &str) -> Option<&'static str> {
    let key = frontend_key(name)?;
    Some(frontend_position(key))
}

fn frontend_position(key: egui::Key) -> &'static str {
    use egui::Key;
    match key {
        Key::A => "KeyA",
        Key::B => "KeyB",
        Key::C => "KeyC",
        Key::D => "KeyD",
        Key::E => "KeyE",
        Key::F => "KeyF",
        Key::G => "KeyG",
        Key::H => "KeyH",
        Key::I => "KeyI",
        Key::J => "KeyJ",
        Key::K => "KeyK",
        Key::L => "KeyL",
        Key::M => "KeyM",
        Key::N => "KeyN",
        Key::O => "KeyO",
        Key::P => "KeyP",
        Key::Q => "KeyQ",
        Key::R => "KeyR",
        Key::S => "KeyS",
        Key::T => "KeyT",
        Key::U => "KeyU",
        Key::V => "KeyV",
        Key::W => "KeyW",
        Key::X => "KeyX",
        Key::Y => "KeyY",
        Key::Z => "KeyZ",
        Key::Num0 => "Digit0",
        Key::Num1 => "Digit1",
        Key::Num2 => "Digit2",
        Key::Num3 => "Digit3",
        Key::Num4 => "Digit4",
        Key::Num5 => "Digit5",
        Key::Num6 => "Digit6",
        Key::Num7 => "Digit7",
        Key::Num8 => "Digit8",
        Key::Num9 => "Digit9",
        Key::OpenBracket => "BracketLeft",
        Key::CloseBracket => "BracketRight",
        Key::Backtick => "Backquote",
        Key::Equals => "Equal",
        Key::ArrowUp => "ArrowUp",
        Key::ArrowDown => "ArrowDown",
        Key::ArrowLeft => "ArrowLeft",
        Key::ArrowRight => "ArrowRight",
        _ => key.name(),
    }
}

pub(crate) fn record_frontend_key(position: &str) -> Option<&'static str> {
    egui::Key::ALL.iter().find_map(|&key| {
        let name = key.name();
        (frontend_key_position(name) == Some(position)).then_some(name)
    })
}

pub(crate) fn frontend_binding_name(binding: &str) -> String {
    if binding.is_empty() {
        return "Unassigned".into();
    }
    frontend_key_position(binding).map_or_else(|| "Unrecognized key".into(), host_key_name)
}
