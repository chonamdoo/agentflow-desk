use alacritty_terminal::term::TermMode;
use gpui::{Keystroke, Modifiers};

pub fn keystroke_to_pty_bytes(keystroke: &Keystroke, mode: TermMode) -> Option<Vec<u8>> {
    if keystroke.modifiers.platform {
        return None;
    }

    let app_cursor = mode.contains(TermMode::APP_CURSOR);
    let mods = &keystroke.modifiers;
    let csi_mod = xterm_modifier(mods);

    match keystroke.key.as_str() {
        "enter" => return Some(if mods.alt { vec![0x1b, b'\r'] } else { vec![b'\r'] }),
        "backspace" => {
            return Some(if mods.alt { vec![0x1b, 0x7f] } else { vec![0x7f] });
        }
        "tab" => {
            return Some(if mods.shift {
                b"\x1b[Z".to_vec()
            } else {
                vec![b'\t']
            });
        }
        "escape" => return Some(vec![0x1b]),
        "up" => return Some(cursor_key(b'A', app_cursor, csi_mod)),
        "down" => return Some(cursor_key(b'B', app_cursor, csi_mod)),
        "right" => return Some(cursor_key(b'C', app_cursor, csi_mod)),
        "left" => return Some(cursor_key(b'D', app_cursor, csi_mod)),
        "home" => return Some(cursor_key(b'H', app_cursor, csi_mod)),
        "end" => return Some(cursor_key(b'F', app_cursor, csi_mod)),
        "insert" => return Some(tilde_key(2, csi_mod)),
        "delete" => return Some(tilde_key(3, csi_mod)),
        "pageup" => return Some(tilde_key(5, csi_mod)),
        "pagedown" => return Some(tilde_key(6, csi_mod)),
        "f1" => return Some(ss3_or_csi_f(b'P', csi_mod)),
        "f2" => return Some(ss3_or_csi_f(b'Q', csi_mod)),
        "f3" => return Some(ss3_or_csi_f(b'R', csi_mod)),
        "f4" => return Some(ss3_or_csi_f(b'S', csi_mod)),
        "f5" => return Some(tilde_key(15, csi_mod)),
        "f6" => return Some(tilde_key(17, csi_mod)),
        "f7" => return Some(tilde_key(18, csi_mod)),
        "f8" => return Some(tilde_key(19, csi_mod)),
        "f9" => return Some(tilde_key(20, csi_mod)),
        "f10" => return Some(tilde_key(21, csi_mod)),
        "f11" => return Some(tilde_key(23, csi_mod)),
        "f12" => return Some(tilde_key(24, csi_mod)),
        _ => {}
    }

    if mods.control
        && let Some(ctrl_byte) = control_byte(&keystroke.key)
    {
        if mods.alt {
            return Some(vec![0x1b, ctrl_byte]);
        }
        return Some(vec![ctrl_byte]);
    }

    if mods.alt && !mods.control && keystroke.key.len() == 1 {
        let mut bytes = vec![0x1b];
        bytes.extend_from_slice(keystroke.key.as_bytes());
        return Some(bytes);
    }

    None
}

pub fn format_paste(text: &str, bracketed: bool) -> String {
    if bracketed {
        let sanitized = text.replace("\x1b[200~", "").replace("\x1b[201~", "");
        format!("\x1b[200~{sanitized}\x1b[201~")
    } else {
        text.replace("\r\n", "\r").replace('\n', "\r")
    }
}

fn xterm_modifier(mods: &Modifiers) -> Option<u8> {
    let mut code = 1u8;
    if mods.shift {
        code += 1;
    }
    if mods.alt {
        code += 2;
    }
    if mods.control {
        code += 4;
    }
    (code > 1).then_some(code)
}

fn cursor_key(final_byte: u8, app_cursor: bool, csi_mod: Option<u8>) -> Vec<u8> {
    match csi_mod {
        Some(m) => format!("\x1b[1;{m}{}", final_byte as char).into_bytes(),
        None if app_cursor => vec![0x1b, b'O', final_byte],
        None => vec![0x1b, b'[', final_byte],
    }
}

fn ss3_or_csi_f(final_byte: u8, csi_mod: Option<u8>) -> Vec<u8> {
    match csi_mod {
        Some(m) => format!("\x1b[1;{m}{}", final_byte as char).into_bytes(),
        None => vec![0x1b, b'O', final_byte],
    }
}

fn tilde_key(code: u8, csi_mod: Option<u8>) -> Vec<u8> {
    match csi_mod {
        Some(m) => format!("\x1b[{code};{m}~").into_bytes(),
        None => format!("\x1b[{code}~").into_bytes(),
    }
}

fn control_byte(key: &str) -> Option<u8> {
    match key {
        "space" | " " => Some(0x00),
        "[" => Some(0x1b),
        "\\" => Some(0x1c),
        "]" => Some(0x1d),
        "^" | "6" => Some(0x1e),
        "_" | "-" => Some(0x1f),
        "?" => Some(0x7f),
        k if k.len() == 1 => {
            let b = k.as_bytes()[0].to_ascii_lowercase();
            if b.is_ascii_lowercase() {
                Some(b - b'a' + 1)
            } else {
                None
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ks(key: &str, mods: Modifiers) -> Keystroke {
        Keystroke {
            modifiers: mods,
            key: key.to_string(),
            key_char: None,
        }
    }

    #[test]
    fn maps_arrows_in_normal_and_app_cursor_modes() {
        assert_eq!(
            keystroke_to_pty_bytes(&ks("up", Modifiers::none()), TermMode::NONE),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(
            keystroke_to_pty_bytes(&ks("up", Modifiers::none()), TermMode::APP_CURSOR),
            Some(b"\x1bOA".to_vec())
        );
        assert_eq!(
            keystroke_to_pty_bytes(&ks("left", Modifiers::control()), TermMode::NONE),
            Some(b"\x1b[1;5D".to_vec())
        );
    }

    #[test]
    fn maps_ctrl_and_meta_sequences() {
        assert_eq!(
            keystroke_to_pty_bytes(&ks("c", Modifiers::control()), TermMode::NONE),
            Some(vec![0x03])
        );
        assert_eq!(
            keystroke_to_pty_bytes(&ks("b", Modifiers::alt()), TermMode::NONE),
            Some(vec![0x1b, b'b'])
        );
        assert_eq!(
            keystroke_to_pty_bytes(&ks("escape", Modifiers::none()), TermMode::NONE),
            Some(vec![0x1b])
        );
        assert_eq!(
            keystroke_to_pty_bytes(&ks("v", Modifiers::command()), TermMode::NONE),
            None
        );
    }

    #[test]
    fn formats_bracketed_and_plain_paste() {
        assert_eq!(
            format_paste("a\nb\x1b[201~c", true),
            "\x1b[200~a\nbc\x1b[201~"
        );
        assert_eq!(format_paste("a\r\nb\nc", false), "a\rb\rc");
    }

    #[test]
    fn skips_printable_chars_so_ime_handles_them_once() {
        for (key, key_char) in [("a", "a"), ("space", " "), ("g", "ㅎ"), ("1", "1")] {
            let ks = Keystroke {
                modifiers: Modifiers::none(),
                key: key.to_string(),
                key_char: Some(key_char.to_string()),
            };
            assert_eq!(keystroke_to_pty_bytes(&ks, TermMode::NONE), None);
        }
        assert_eq!(
            keystroke_to_pty_bytes(&ks("enter", Modifiers::none()), TermMode::NONE),
            Some(vec![b'\r'])
        );
        assert_eq!(
            keystroke_to_pty_bytes(&ks("backspace", Modifiers::none()), TermMode::NONE),
            Some(vec![0x7f])
        );
    }
}
