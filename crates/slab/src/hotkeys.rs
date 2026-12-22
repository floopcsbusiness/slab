//! Key combinations as text, such as `Ctrl+Alt+N`.
use windows::Win32::UI::Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN};

/// Keys with names of more than one letter, by their Windows number.
const NAMED: [(&str, u32); 24] = [
    ("Space", 0x20), ("PageUp", 0x21), ("PageDown", 0x22), ("End", 0x23), ("Home", 0x24), ("Left", 0x25), ("Up", 0x26), ("Right", 0x27), ("Down", 0x28),
    ("Insert", 0x2D), ("Delete", 0x2E), ("Tab", 0x09), ("Enter", 0x0D), ("Backspace", 0x08), ("Plus", 0xBB), ("Comma", 0xBC), ("Minus", 0xBD),
    ("Period", 0xBE), ("Next", 0xB0), ("Previous", 0xB1), ("Play", 0xB3), ("Pause", 0x13), ("Semicolon", 0xBA), ("Slash", 0xBF),
];

/// Modifiers and key for `RegisterHotKey`. Combinations without a modifier would take a key away from every program, so only F keys may do that.
pub fn parse(s: &str) -> Option<(u32, u32)> {
    let (mut mods, mut key) = (0, None);
    for p in s.split('+').map(str::trim) {
        match p.to_lowercase().as_str() {
            "ctrl" => mods |= MOD_CONTROL.0,
            "alt" => mods |= MOD_ALT.0,
            "shift" => mods |= MOD_SHIFT.0,
            "win" => mods |= MOD_WIN.0,
            _ if key.is_some() => return None,
            _ => key = Some(number(p)?),
        }
    }
    let key = key?;
    (mods != 0 || (0x70..=0x87).contains(&key)).then_some((mods, key))
}

fn number(p: &str) -> Option<u32> {
    if let Some((_, n)) = NAMED.iter().find(|(name, _)| name.eq_ignore_ascii_case(p)) {
        return Some(*n);
    }
    if let Some(n) = p.strip_prefix(['F', 'f']).and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n)) {
        return Some(0x6F + n);
    }
    let c = p.chars().next().filter(|c| p.len() == 1 && c.is_ascii_alphanumeric())?;
    Some(c.to_ascii_uppercase() as u32)
}

#[cfg(test)]
mod tests {
    #[test]
    fn keys() {
        for (s, want) in [
            ("Ctrl+Alt+N", Some((3, 0x4E))),
            ("shift + win + 7", Some((12, 0x37))),
            ("F9", Some((0, 0x78))),
            ("Ctrl+PageDown", Some((2, 0x22))),
            ("N", None),
            ("Ctrl", None),
            ("Ctrl+A+B", None),
            ("Ctrl+F25", None),
            ("", None),
        ] {
            assert_eq!(super::parse(s), want, "{s}");
        }
    }
}
