//! Saber si lazygit trabaja o necesita a la persona. No avisa de nada: se
//! reconoce por su pantalla y por los programas que lanza.

#[derive(Clone, PartialEq, Debug)]
pub enum Look {
    Idle,
    Working,
    /// Hay algo por responder, y qué es.
    Needs(String),
}

const EDITORS: [&str; 11] =
    ["vi", "vim", "nvim", "nano", "pico", "hx", "helix", "emacs", "micro", "kak", "joe"];

/// `tui`: lazygit está dibujando su interfaz. Al lanzar un comando en la
/// terminal la suspende. `children`: programas que tiene en marcha.
pub fn look(lines: &[String], tui: bool, children: &[String]) -> Look {
    if children.iter().any(|c| EDITORS.contains(&c.as_str())) {
        let commit = lines.iter().any(|l| l.contains("COMMIT_EDITMSG"));
        return Look::Needs(if commit { "El mensaje del commit espera tu revisión" } else { "Hay un editor abierto" }.into());
    }
    if !tui {
        return if children.is_empty() {
            Look::Needs("El comando terminó: Enter para volver".into())
        } else {
            Look::Working
        };
    }
    match popup(lines) {
        Some((title, body)) => Look::Needs(describe(&title, &body)),
        None if lines.iter().any(|l| spins(l)) => Look::Working,
        None => Look::Idle,
    }
}

fn describe(title: &str, body: &str) -> String {
    match title {
        "Username" => "Pide tu usuario de git".into(),
        "Password" => "Pide tu contraseña de git".into(),
        t if t.starts_with("Passphrase") => "Pide la clave de tu llave SSH".into(),
        t if t.starts_with("PIN") => "Pide el PIN de tu llave SSH".into(),
        t if t.starts_with("Token") || t.starts_with("2FA") => "Pide un código de verificación".into(),
        _ if body.is_empty() => title.into(),
        _ => format!("{title}: {body}"),
    }
}

/// El indicador de «Pushing ∙∙●».
fn spins(line: &str) -> bool {
    let chars: Vec<char> = line.chars().collect();
    chars.windows(3).any(|w| w.contains(&'●') && w.iter().filter(|c| **c == '∙').count() == 2)
}

/// Título y texto de la ventana flotante. A diferencia de los paneles, no
/// empieza pegada al borde ni a otro panel, y la última fila dice cómo cerrarla.
fn popup(lines: &[String]) -> Option<(String, String)> {
    let last = lines.iter().rev().find(|l| !l.trim().is_empty())?;
    if !last.contains("<esc>") && !last.contains("<enter>") {
        return None;
    }
    let rows: Vec<Vec<char>> = lines.iter().map(|l| l.chars().collect()).collect();
    for (y, row) in rows.iter().enumerate() {
        for x in 1..row.len() {
            let corner = matches!(row[x], '╭' | '┌') && row.get(x + 1) == Some(&'─');
            let side = |y: usize| rows.get(y).and_then(|r| r.get(x)) == Some(&'│');
            if !corner || !matches!(row[x - 1], ' ' | '─') || !side(y + 1) {
                continue;
            }
            let Some(width) = row[x..].iter().position(|c| matches!(c, '╮' | '┐')) else { continue };
            let title: String = row[x + 1..x + width].iter().collect();
            let body: Vec<String> = (y + 1..)
                .take_while(|y| side(*y))
                .map(|y| rows[y].iter().skip(x + 1).take(width - 1).collect::<String>().trim().to_owned())
                .filter(|l| !l.is_empty())
                .collect();
            return Some((title.trim_matches(['─', ' ']).to_owned(), body.join(" ")));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_owned).collect()
    }

    #[test]
    fn reads_the_screen() {
        // Tomado de lazygit 0.66.
        let screen = |middle: &str, foot: &str| {
            lines(&format!(
                "╭─[3]─Local branches────────╮╭─[0]─Diff──────────────────╮\n{middle}\n│                           │╭─Command log───────────────╮\n│                           ││  git push                 │\n╰───────────────────────────╯╰───────────────────────────╯\n{foot}"
            ))
        };
        let normal = "Commit: c | Stash: s | Keybindings: ?";
        let prompt = "Confirm: <enter> | Close/Cancel: <esc>";
        assert_eq!(look(&screen("│  * main ↑1                ││                           │", normal), true, &[]), Look::Idle);
        assert_eq!(look(&screen("│  * main Pushing ∙●∙       ││                           │", normal), true, &[]), Look::Working);
        let popup = |title: &str, body: &str| {
            format!("│              ╭─{title:─<30}╮              │\n│              │{body:<31}│              │\n│              ╰───────────────────────────────╯              │")
        };
        let needs = |text: &str| Look::Needs(text.into());
        assert_eq!(look(&screen(&popup("Username", ""), prompt), true, &[]), needs("Pide tu usuario de git"));
        assert_eq!(look(&screen(&popup("Error", "failed to push"), prompt), true, &[]), needs("Error: failed to push"));
        // Un recuadro dentro de un diff no cuenta.
        assert_eq!(look(&screen(&popup("Hola", "x"), normal), true, &[]), Look::Idle);
        assert_eq!(look(&screen("│                           ││                           │", prompt), true, &[]), Look::Idle);
    }

    #[test]
    fn reads_what_it_runs() {
        let run = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert_eq!(look(&[], false, &run(&["zsh", "claude"])), Look::Working);
        assert!(matches!(look(&[], false, &[]), Look::Needs(_)));
        let commit = lines("mensaje\n\".git/COMMIT_EDITMSG\" 12L");
        assert_eq!(look(&commit, true, &run(&["zsh", "git", "vi"])), Look::Needs("El mensaje del commit espera tu revisión".into()));
    }
}
