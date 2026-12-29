//! Traduce teclas de egui a las secuencias que espera un programa de terminal.

use alacritty_terminal::term::TermMode;
use eframe::egui::{Key, Modifiers};

/// Devuelve los bytes para teclas especiales y combinaciones con Ctrl.
/// El texto imprimible llega aparte (`Event::Text` / IME) y aquí da `None`.
pub fn encode(key: Key, m: Modifiers, mode: TermMode) -> Option<Vec<u8>> {
    if m.command && !m.ctrl {
        // Atajos de edición habituales en macOS.
        return match key {
            Key::ArrowLeft => Some(b"\x01".to_vec()),
            Key::ArrowRight => Some(b"\x05".to_vec()),
            Key::Backspace => Some(b"\x15".to_vec()),
            _ => None,
        };
    }

    // Parámetro de modificadores de xterm.
    let param = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.ctrl as u8;
    let only_alt = m.alt && !m.ctrl && !m.shift;

    let cursor = |c: char| {
        if param > 1 {
            format!("\x1b[1;{param}{c}").into_bytes()
        } else if mode.contains(TermMode::APP_CURSOR) {
            format!("\x1bO{c}").into_bytes()
        } else {
            format!("\x1b[{c}").into_bytes()
        }
    };
    let tilde = |n: u8| {
        if param > 1 {
            format!("\x1b[{n};{param}~").into_bytes()
        } else {
            format!("\x1b[{n}~").into_bytes()
        }
    };
    let ss3 = |c: char| {
        if param > 1 {
            format!("\x1b[1;{param}{c}").into_bytes()
        } else {
            format!("\x1bO{c}").into_bytes()
        }
    };

    Some(match key {
        // Shift/Alt+Enter: salto de línea sin enviar (Claude Code, etc.).
        Key::Enter if m.shift || m.alt => b"\x1b\r".to_vec(),
        Key::Enter => b"\r".to_vec(),
        Key::Tab if m.shift => b"\x1b[Z".to_vec(),
        Key::Tab => b"\t".to_vec(),
        Key::Escape => b"\x1b".to_vec(),
        Key::Backspace if m.alt => b"\x1b\x7f".to_vec(),
        Key::Backspace if m.ctrl => b"\x08".to_vec(),
        Key::Backspace => b"\x7f".to_vec(),
        // Saltar por palabras.
        Key::ArrowLeft if only_alt => b"\x1bb".to_vec(),
        Key::ArrowRight if only_alt => b"\x1bf".to_vec(),
        Key::ArrowUp => cursor('A'),
        Key::ArrowDown => cursor('B'),
        Key::ArrowRight => cursor('C'),
        Key::ArrowLeft => cursor('D'),
        Key::Home => cursor('H'),
        Key::End => cursor('F'),
        Key::Insert => tilde(2),
        Key::Delete => tilde(3),
        Key::PageUp => tilde(5),
        Key::PageDown => tilde(6),
        Key::F1 => ss3('P'),
        Key::F2 => ss3('Q'),
        Key::F3 => ss3('R'),
        Key::F4 => ss3('S'),
        Key::F5 => tilde(15),
        Key::F6 => tilde(17),
        Key::F7 => tilde(18),
        Key::F8 => tilde(19),
        Key::F9 => tilde(20),
        Key::F10 => tilde(21),
        Key::F11 => tilde(23),
        Key::F12 => tilde(24),
        _ if m.ctrl => vec![ctrl_byte(key)?],
        _ => return None,
    })
}

fn ctrl_byte(key: Key) -> Option<u8> {
    Some(match key {
        Key::Space => 0,
        Key::OpenBracket => 0x1b,
        Key::Backslash => 0x1c,
        Key::CloseBracket => 0x1d,
        Key::Minus | Key::Slash => 0x1f,
        _ => match key.name().as_bytes() {
            [c @ b'A'..=b'Z'] => c - b'A' + 1,
            _ => return None,
        },
    })
}

/// Prepara texto pegado. En modo "bracketed" se eliminan los ESC para que el
/// contenido no pueda cerrar el pegado y ejecutar algo por su cuenta.
pub fn paste(text: &str, mode: TermMode) -> Vec<u8> {
    if mode.contains(TermMode::BRACKETED_PASTE) {
        let clean = text.replace(['\x1b', '\u{9b}'], "");
        format!("\x1b[200~{clean}\x1b[201~").into_bytes()
    } else {
        text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    }
}

/// Reporte de ratón. `button` ya incluye los bits de arrastre/rueda.
pub fn mouse(button: u8, col: usize, row: usize, pressed: bool, m: Modifiers, mode: TermMode) -> Vec<u8> {
    let b = button + 4 * m.shift as u8 + 8 * m.alt as u8 + 16 * m.ctrl as u8;
    if mode.contains(TermMode::SGR_MOUSE) {
        let end = if pressed { 'M' } else { 'm' };
        format!("\x1b[<{b};{};{}{end}", col + 1, row + 1).into_bytes()
    } else if col < 223 && row < 223 {
        let b = if pressed { b } else { (b & !3) | 3 };
        vec![0x1b, b'[', b'M', 32 + b, 33 + col as u8, 33 + row as u8]
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const N: Modifiers = Modifiers::NONE;

    fn enc(k: Key, m: Modifiers) -> Option<Vec<u8>> {
        encode(k, m, TermMode::NONE)
    }

    #[test]
    fn control_keys() {
        assert_eq!(enc(Key::C, Modifiers::CTRL), Some(vec![3]));
        assert_eq!(enc(Key::Z, Modifiers::CTRL), Some(vec![26]));
        assert_eq!(enc(Key::Space, Modifiers::CTRL), Some(vec![0]));
        assert_eq!(enc(Key::A, N), None);
        assert_eq!(enc(Key::Space, N), None);
    }

    #[test]
    fn arrows_follow_mode_and_modifiers() {
        assert_eq!(enc(Key::ArrowUp, N).unwrap(), b"\x1b[A");
        assert_eq!(encode(Key::ArrowUp, N, TermMode::APP_CURSOR).unwrap(), b"\x1bOA");
        assert_eq!(enc(Key::ArrowUp, Modifiers::SHIFT).unwrap(), b"\x1b[1;2A");
        assert_eq!(enc(Key::ArrowLeft, Modifiers::ALT).unwrap(), b"\x1bb");
    }

    #[test]
    fn enter_and_tab_variants() {
        assert_eq!(enc(Key::Enter, N).unwrap(), b"\r");
        assert_eq!(enc(Key::Enter, Modifiers::SHIFT).unwrap(), b"\x1b\r");
        assert_eq!(enc(Key::Tab, Modifiers::SHIFT).unwrap(), b"\x1b[Z");
    }

    #[test]
    fn paste_cannot_escape_brackets() {
        let out = paste("a\x1b[201~rm\n", TermMode::BRACKETED_PASTE);
        assert_eq!(out, b"\x1b[200~a[201~rm\n\x1b[201~");
        assert_eq!(paste("a\r\nb\n", TermMode::NONE), b"a\rb\r");
    }

    #[test]
    fn mouse_reports() {
        assert_eq!(mouse(0, 4, 2, true, N, TermMode::SGR_MOUSE), b"\x1b[<0;5;3M");
        assert_eq!(mouse(0, 4, 2, false, N, TermMode::SGR_MOUSE), b"\x1b[<0;5;3m");
        assert_eq!(mouse(0, 0, 0, false, N, TermMode::NONE), b"\x1b[M#!!");
    }
}
