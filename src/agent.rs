//! Saber si un agente de IA está trabajando o esperando respuesta.

use std::path::Path;

use crate::restore;

/// Ordenados por urgencia: con varios agentes se muestra el mayor.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Agent {
    Working,
    /// Pide un permiso o una respuesta.
    Waiting,
}

/// Separa el estado que un agente pone en el título de la terminal: Codex y
/// Claude Code lo animan con puntos braille mientras trabajan. Devuelve el
/// título limpio, para que la animación no lo cambie a cada rato.
pub fn split_title(title: &str) -> (Option<Agent>, &str) {
    let title = title.trim();
    if let Some(rest) = title.strip_prefix("[ ! ] Action Required").or(title.strip_prefix("[ . ] Action Required")) {
        return (Some(Agent::Waiting), rest.trim_start_matches([' ', '|', '-', '·']));
    }
    match title.chars().next() {
        Some(c @ '\u{2800}'..='\u{28ff}') => (Some(Agent::Working), title[c.len_utf8()..].trim_start()),
        Some('✳') => (None, title['✳'.len_utf8()..].trim_start()),
        _ => (None, title),
    }
}

/// Lo que Claude Code anota de su propio proceso. `None` si no es Claude.
pub fn claude(pid: i32) -> Option<Option<Agent>> {
    claude_in(&restore::claude_dir(), pid)
}

fn claude_in(dir: &Path, pid: i32) -> Option<Option<Agent>> {
    let text = std::fs::read_to_string(dir.join(format!("sessions/{pid}.json"))).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some(match value.get("status")?.as_str()? {
        "busy" => Some(Agent::Working),
        "waiting" => Some(Agent::Waiting),
        _ => None,
    })
}

/// Agentes que no avisan de nada: se deduce de que no paran de escribir.
pub fn is_silent(program: &str) -> bool {
    program == "opencode"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_titles() {
        assert_eq!(split_title("⠋ probe"), (Some(Agent::Working), "probe"));
        assert_eq!(split_title("⠐ Arreglar el login"), (Some(Agent::Working), "Arreglar el login"));
        assert_eq!(split_title("✳ Arreglar el login"), (None, "Arreglar el login"));
        assert_eq!(split_title("[ . ] Action Required | probe"), (Some(Agent::Waiting), "probe"));
        assert_eq!(split_title("vim ⠋"), (None, "vim ⠋"));
        assert_eq!(split_title(""), (None, ""));
        assert!(Agent::Waiting > Agent::Working);
    }

    #[test]
    fn reads_claude_status() {
        let dir = std::env::temp_dir().join(format!("elepe-agent-status-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sessions")).unwrap();
        for (status, expected) in [
            ("busy", Some(Some(Agent::Working))),
            ("waiting", Some(Some(Agent::Waiting))),
            ("idle", Some(None)),
            ("shell", Some(None)),
        ] {
            std::fs::write(dir.join("sessions/7.json"), format!(r#"{{"pid":7,"status":"{status}"}}"#)).unwrap();
            assert_eq!(claude_in(&dir, 7), expected);
        }
        assert_eq!(claude_in(&dir, 8), None);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
