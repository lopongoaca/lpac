//! Saber cuándo un comando que lazygit lanza en la terminal, como redactar el
//! mensaje del commit, terminó y toca revisarlo. Lo demás que haga lazygit
//! (refrescar, traer cambios, subir) no interesa.

const EDITORS: [&str; 11] =
    ["vi", "vim", "nvim", "nano", "pico", "hx", "helix", "emacs", "micro", "kak", "joe"];

#[derive(Default, Clone, PartialEq, Debug)]
pub struct Lazygit {
    /// Ya mostró su interfaz: antes de eso solo está arrancando.
    started: bool,
    /// El comando ya abrió el editor: lo que siga lo está haciendo la persona.
    edited: bool,
    pub working: bool,
    /// Lo que hay por revisar.
    pub need: Option<&'static str>,
}

impl Lazygit {
    /// `tui`: está dibujando su interfaz, que suspende mientras corre un
    /// comando en la terminal. `children`: programas que tiene en marcha.
    pub fn next(&self, tui: bool, children: &[String]) -> Self {
        let editor = children.iter().any(|c| EDITORS.contains(&c.as_str()));
        let started = self.started || tui;
        // Solo cuenta lo que llega después de haberlo visto trabajar.
        let after = self.working || self.need.is_some();
        if !started || (tui && !editor) {
            return Self { started, ..Self::default() };
        }
        let need = match (editor, children.is_empty()) {
            (true, _) => Some("El mensaje del commit está listo para revisar"),
            (_, true) if !self.edited => Some("El comando terminó sin abrir el editor"),
            _ => None,
        };
        let edited = self.edited || editor;
        Self { started, edited, working: !editor && !children.is_empty() && !edited, need: need.filter(|_| after) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Recorre los pasos y dice, en cada uno, si trabaja y si pide algo.
    fn walk(steps: &[(bool, &[&str])]) -> Vec<(bool, bool)> {
        let mut now = Lazygit::default();
        let mut seen = vec![];
        for (tui, children) in steps {
            now = now.next(*tui, &children.iter().map(|c| c.to_string()).collect::<Vec<_>>());
            seen.push((now.working, now.need.is_some()));
        }
        seen
    }

    #[test]
    fn only_cares_about_commands_in_the_terminal() {
        let (idle, working, needs) = ((false, false), (true, false), (false, true));
        // Arrancar, refrescar, traer cambios y subir no son nada.
        assert_eq!(walk(&[(false, &["git"]), (true, &[]), (true, &["git"]), (true, &["git", "ssh"]), (true, &[])]), [idle; 5]);
        // Redactar, revisar en el editor, guardar y volver.
        let draft: &[(bool, &[&str])] = &[
            (true, &[]),
            (false, &["zsh", "claude"]),
            (true, &["zsh", "git", "vi"]),
            (false, &["zsh", "git"]),
            (false, &[]),
            (true, &[]),
        ];
        assert_eq!(walk(draft), [idle, working, needs, idle, idle, idle]);
        // Si la redacción falla, el editor no llega a abrirse.
        assert_eq!(walk(&[(true, &[]), (false, &["zsh"]), (false, &[]), (true, &[])]), [idle, working, needs, idle]);
        // Un archivo que la persona abre a editar no es un aviso.
        assert_eq!(walk(&[(true, &[]), (true, &["vi"]), (true, &[])]), [idle; 3]);
    }
}
