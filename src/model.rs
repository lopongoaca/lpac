//! Lo que se guarda entre reinicios: grupos, sesiones y pestañas.

use std::path::{Path, PathBuf};
use std::{fs, io};

use crate::split::{Node, Split};
use serde::{Deserialize, Serialize};

use crate::restore::Running;

pub type Id = u64;

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Group {
    pub id: Id,
    pub name: String,
    #[serde(default)]
    pub collapsed: bool,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Tab {
    pub id: Id,
    /// Nombre puesto a mano; si falta se muestra el programa en ejecución.
    #[serde(default)]
    pub name: Option<String>,
    pub cwd: PathBuf,
    /// Programa que estaba corriendo, para relanzarlo al reabrir.
    #[serde(default)]
    pub run: Option<Running>,
    /// Archivo de la nota, en las sesiones de notas.
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Session {
    pub id: Id,
    /// Nombre puesto a mano; si falta se muestra la carpeta actual.
    #[serde(default)]
    pub name: Option<String>,
    pub color: usize,
    #[serde(default)]
    pub group: Option<Id>,
    pub cwd: PathBuf,
    #[serde(default)]
    pub tabs: Vec<Tab>,
    #[serde(default)]
    pub active: usize,
    /// Sus pestañas son notas en vez de consolas.
    #[serde(default)]
    pub notes: bool,
    /// Servidor de `~/.ssh/config` al que se conectan sus consolas.
    #[serde(default)]
    pub ssh: Option<String>,
    /// Pestañas divididas en paneles. Cada panel es un `Tab`, seguidos en `tabs`;
    /// `active` es el panel en uso.
    #[serde(default)]
    pub splits: Vec<Split>,
}

impl Session {
    pub fn split_of(&self, tab: Id) -> Option<&Split> {
        self.splits.iter().find(|s| s.root.panes().contains(&tab))
    }

    pub fn split_mut(&mut self, tab: Id) -> Option<&mut Split> {
        self.splits.iter_mut().find(|s| s.root.panes().contains(&tab))
    }

    /// Lo que se ve como una pestaña: sus paneles, o ella sola.
    pub fn unit(&self, tab: Id) -> Vec<Id> {
        self.split_of(tab).map_or_else(|| vec![tab], |s| s.root.panes())
    }

    /// Las pestañas de la barra, en orden.
    pub fn units(&self) -> Vec<Vec<Id>> {
        let mut units: Vec<Vec<Id>> = vec![];
        for tab in &self.tabs {
            if !units.iter().any(|u| u.contains(&tab.id)) {
                units.push(self.unit(tab.id));
            }
        }
        units
    }

    /// Pasa a un panel o pestaña. `false` si ya no existe.
    pub fn focus(&mut self, tab: Id) -> bool {
        let Some(i) = self.tabs.iter().position(|t| t.id == tab) else { return false };
        self.active = i;
        if let Some(split) = self.split_mut(tab)
            && split.focus != tab
        {
            split.focus = tab;
            split.zoom = false;
        }
        true
    }

    /// Pasa a una pestaña de la barra, en el panel donde se estaba.
    pub fn select(&mut self, unit: usize) {
        if let Some(first) = self.units().get(unit).map(|u| u[0]) {
            let tab = self.split_of(first).map_or(first, |s| s.focus);
            self.focus(tab);
        }
    }

    /// Mueve la pestaña completa a ese lugar de la barra.
    pub fn move_unit(&mut self, tab: Id, to: usize) {
        let active = self.tabs.get(self.active).map(|t| t.id);
        let mut units = self.units();
        let Some(from) = units.iter().position(|u| u.contains(&tab)) else { return };
        let unit = units.remove(from);
        let to = if from < to { to - 1 } else { to };
        units.insert(to.min(units.len()), unit);
        self.arrange(&units);
        self.active = self.tabs.iter().position(|t| Some(t.id) == active).unwrap_or(0);
    }

    fn arrange(&mut self, units: &[Vec<Id>]) {
        let order: Vec<Id> = units.concat();
        self.tabs.sort_by_key(|t| order.iter().position(|o| *o == t.id));
    }

    /// Descarta divisiones que no cuadran con las pestañas.
    fn repair(&mut self) {
        let mut seen: Vec<Id> = vec![];
        let tabs: Vec<Id> = self.tabs.iter().map(|t| t.id).collect();
        self.splits.retain_mut(|s| {
            let panes = s.root.panes();
            let good = panes.len() > 1 && panes.iter().enumerate().all(|(i, p)| {
                tabs.contains(p) && !seen.contains(p) && !panes[..i].contains(p)
            });
            if good {
                s.root.repair();
                if !panes.contains(&s.focus) {
                    s.focus = panes[0];
                }
                seen.extend(panes);
            }
            good
        });
        let active = tabs.get(self.active).or(tabs.last()).copied();
        self.arrange(&self.units());
        self.active = 0;
        if let Some(active) = active {
            self.focus(active);
        }
    }

    pub fn title(&self) -> String {
        if let Some(name) = &self.name {
            return name.clone();
        }
        if self.notes {
            return "Notas".into();
        }
        let cwd = self.tabs.get(self.active).map_or(&self.cwd, |t| &t.cwd);
        folder_name(cwd)
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct State {
    /// Versión del formato; 0 en archivos anteriores a la interfaz compacta.
    pub version: u32,
    pub next_id: Id,
    pub groups: Vec<Group>,
    pub sessions: Vec<Session>,
    /// Orden del primer nivel: grupos y sesiones sueltas mezclados. Leer con `top`.
    pub order: Vec<Id>,
    /// Grupos y sesiones fijados arriba, en su orden. Una sesión fijada conserva
    /// su grupo, para volver a él.
    pub pinned: Vec<Id>,
    pub active: Option<Id>,
    /// Sesiones de la última usada a la más antigua. Leer con `recents`.
    pub recent: Vec<Id>,
    pub font_size: f32,
    pub sidebar: bool,
    pub sidebar_width: f32,
    pub files: bool,
    pub files_width: f32,
    /// Lista de servidores plegada.
    pub servers_collapsed: bool,
    /// Buscar y bajar versiones nuevas sin preguntar.
    pub updates: bool,
    pub window: [f32; 2],
}

impl Default for State {
    fn default() -> Self {
        Self {
            version: 1,
            next_id: 1,
            groups: vec![],
            sessions: vec![],
            order: vec![],
            pinned: vec![],
            active: None,
            recent: vec![],
            font_size: 12.0,
            sidebar: true,
            sidebar_width: 190.0,
            files: false,
            files_width: 230.0,
            servers_collapsed: false,
            updates: true,
            window: [1200.0, 760.0],
        }
    }
}

impl State {
    pub fn load(path: &Path) -> Self {
        let Ok(text) = fs::read_to_string(path) else { return Self::default() };
        match serde_json::from_str::<Self>(&text) {
            Ok(mut state) => {
                state.migrate(&text);
                state.repair();
                state
            },
            Err(err) => {
                // No pisar un archivo que no entendemos: se aparta.
                eprintln!("estado ilegible, se guarda copia .bak: {err}");
                let _ = fs::rename(path, path.with_extension("json.bak"));
                Self::default()
            },
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        // Incluye comandos, que pueden llevar secretos.
        fs::set_permissions(&tmp, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        fs::rename(tmp, path)
    }

    /// Pasa a los tamaños compactos a quien seguía con los de fábrica.
    fn migrate(&mut self, text: &str) {
        let old = serde_json::from_str::<serde_json::Value>(text).is_ok_and(|v| v.get("version").is_none());
        if old {
            let new = Self::default();
            if self.font_size == 13.0 {
                self.font_size = new.font_size;
            }
            if (self.sidebar_width - 220.0).abs() < 1.0 {
                self.sidebar_width = new.sidebar_width;
            }
        }
    }

    /// Corrige referencias rotas si el archivo se editó a mano.
    fn repair(&mut self) {
        let groups: Vec<Id> = self.groups.iter().map(|g| g.id).collect();
        let mut max = groups.iter().copied().max().unwrap_or(0);
        for s in &mut self.sessions {
            if s.group.is_some_and(|g| !groups.contains(&g)) {
                s.group = None;
            }
            s.repair();
            max = s.tabs.iter().map(|t| t.id).chain([s.id, max]).max().unwrap_or(max);
        }
        self.next_id = self.next_id.max(max + 1);
        if self.active.is_none_or(|a| self.session(a).is_none()) {
            self.active = self.sessions.first().map(|s| s.id);
        }
        self.font_size = self.font_size.clamp(8.0, 32.0);
        self.sidebar_width = self.sidebar_width.clamp(140.0, 420.0);
        self.files_width = self.files_width.clamp(150.0, 600.0);
    }

    pub fn new_id(&mut self) -> Id {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn session(&self, id: Id) -> Option<&Session> {
        self.sessions.iter().find(|s| s.id == id)
    }

    pub fn session_mut(&mut self, id: Id) -> Option<&mut Session> {
        self.sessions.iter_mut().find(|s| s.id == id)
    }

    pub fn current(&self) -> Option<&Session> {
        self.active.and_then(|id| self.session(id))
    }

    pub fn current_mut(&mut self) -> Option<&mut Session> {
        self.active.and_then(|id| self.session_mut(id))
    }

    pub fn add_session(&mut self, cwd: PathBuf, group: Option<Id>) -> Id {
        self.order = self.unpinned_order();
        let id = self.new_id();
        let tab = Tab { id: self.new_id(), name: None, cwd: cwd.clone(), run: None, note: None };
        let color = self.sessions.len();
        self.sessions.push(Session { id, name: None, color, group, cwd, tabs: vec![tab], active: 0, notes: false, ssh: None, splits: vec![] });
        if group.is_none() {
            self.order.push(id);
        }
        self.active = Some(id);
        id
    }

    /// Crea un grupo con una sesión dentro, en el lugar donde ella se veía.
    pub fn add_group(&mut self, name: String, session: Id) -> Id {
        let id = self.new_id();
        let beside = self.session(session).map(|_| self.home(session).unwrap_or(session));
        self.groups.push(Group { id, name, collapsed: false });
        if let Some(beside) = beside {
            self.move_top(id, beside, true);
        }
        self.move_to_group(session, Some(id));
        id
    }

    pub fn add_tab(&mut self, session: Id) {
        let id = self.new_id();
        if let Some(s) = self.session_mut(session) {
            let cwd = s.tabs.get(s.active).map_or(&s.cwd, |t| &t.cwd).clone();
            // Después de todos los paneles de la actual.
            let unit = s.tabs.get(s.active).map(|t| s.unit(t.id)).unwrap_or_default();
            let at = s.tabs.iter().rposition(|t| unit.contains(&t.id)).map_or(0, |i| i + 1);
            s.tabs.insert(at, Tab { id, name: None, cwd, run: None, note: None });
            s.active = at;
        }
    }

    /// Divide el panel en uso y pasa al nuevo, que empieza en la misma carpeta.
    pub fn add_pane(&mut self, session: Id, down: bool) -> Option<Id> {
        let id = self.new_id();
        let s = self.session_mut(session)?;
        let from = s.tabs.get(s.active)?;
        let (at, cwd) = (from.id, from.cwd.clone());
        s.tabs.insert(s.active + 1, Tab { id, name: None, cwd, run: None, note: None });
        if s.split_of(at).is_none() {
            s.splits.push(Split { root: Node::Pane(at), focus: at, zoom: false });
        }
        s.split_mut(at)?.root.divide(at, id, down);
        // Las pestañas siguen el orden en que se ven los paneles.
        s.arrange(&s.units());
        s.focus(id);
        Some(id)
    }

    /// Pestaña con nombre al final de la sesión, sin quitar de la vista la actual.
    pub fn add_back_tab(&mut self, session: Id, cwd: PathBuf, name: &str) -> Option<Id> {
        let id = self.new_id();
        let tabs = &mut self.session_mut(session)?.tabs;
        tabs.push(Tab { id, name: Some(name.into()), cwd, run: None, note: None });
        Some(id)
    }

    /// Quita una pestaña o panel. La sesión se conserva aunque quede vacía.
    pub fn remove_tab(&mut self, tab: Id) {
        for s in &mut self.sessions {
            if let Some(i) = s.tabs.iter().position(|t| t.id == tab) {
                let was = i == s.active;
                // El espacio de un panel queda para el de al lado.
                let mut beside = None;
                if let Some(split) = s.split_mut(tab) {
                    beside = split.root.remove(tab);
                    split.zoom = false;
                    if split.focus == tab {
                        split.focus = beside.unwrap_or(tab);
                    }
                }
                s.splits.retain(|split| matches!(split.root, Node::Row { .. }));
                let gone = s.tabs.remove(i);
                s.cwd = gone.cwd;
                if i < s.active || s.active >= s.tabs.len() {
                    s.active = s.active.saturating_sub(1);
                }
                if was && let Some(next) = beside.or_else(|| {
                    let next = s.tabs.get(s.active)?.id;
                    Some(s.split_of(next).map_or(next, |split| split.focus))
                }) {
                    s.focus(next);
                }
            }
        }
    }

    pub fn remove_session(&mut self, id: Id) {
        let order = self.visual_order();
        let pos = order.iter().position(|&s| s == id);
        self.sessions.retain(|s| s.id != id);
        self.pinned.retain(|&p| p != id);
        if self.active == Some(id) {
            let left: Vec<Id> = order.into_iter().filter(|&s| s != id).collect();
            self.active = pos.and_then(|p| left.get(p).or(left.last()).copied());
        }
    }

    /// Elimina el grupo; sus sesiones quedan sueltas en su lugar.
    pub fn remove_group(&mut self, id: Id) {
        let members: Vec<Id> = self.members(id).collect();
        self.order = self.unpinned_order();
        for list in [&mut self.pinned, &mut self.order] {
            if let Some(at) = list.iter().position(|&o| o == id) {
                list.splice(at..=at, members.iter().copied());
            }
        }
        self.groups.retain(|g| g.id != id);
        for s in &mut self.sessions {
            if s.group == Some(id) {
                s.group = None;
            }
        }
    }

    pub fn members(&self, group: Id) -> impl Iterator<Item = Id> {
        self.sessions.iter().filter(move |s| s.group == Some(group) && !self.is_pinned(s.id)).map(|s| s.id)
    }

    pub fn is_pinned(&self, id: Id) -> bool {
        self.pinned.contains(&id)
    }

    /// Fija arriba, o devuelve a su sitio.
    pub fn toggle_pin(&mut self, id: Id) {
        if self.is_pinned(id) {
            self.pinned.retain(|&p| p != id);
        } else {
            self.pinned.push(id);
        }
    }

    /// Grupo dentro del que se ve una sesión; las fijadas se ven fuera del suyo.
    pub fn home(&self, id: Id) -> Option<Id> {
        self.session(id).filter(|_| !self.is_pinned(id))?.group
    }

    /// Lo que se ve en el primer nivel: primero lo fijado.
    pub fn top(&self) -> Vec<Id> {
        let exists = |id: Id| self.session(id).is_some() || self.groups.iter().any(|g| g.id == id);
        let mut top: Vec<Id> = self.pinned.iter().copied().filter(|&id| exists(id)).collect();
        top.extend(self.unpinned_order().into_iter().filter(|&id| !self.is_pinned(id)));
        top
    }

    /// Grupos y sesiones sueltas como si nada estuviera fijado. Lo que no esté en
    /// `order` (archivos anteriores) va al final: primero sueltas, luego grupos.
    fn unpinned_order(&self) -> Vec<Id> {
        let loose = self.sessions.iter().filter(|s| s.group.is_none()).map(|s| s.id);
        let all: Vec<Id> = loose.chain(self.groups.iter().map(|g| g.id)).collect();
        let mut top: Vec<Id> = vec![];
        for &id in self.order.iter().filter(|id| all.contains(id)).chain(&all) {
            if !top.contains(&id) {
                top.push(id);
            }
        }
        top
    }

    /// Orden en que se ven las sesiones, con las de cada grupo en su sitio.
    /// Sesiones a la vista en la barra, sin las de grupos cerrados.
    pub fn visible_order(&self) -> Vec<Id> {
        let hidden = |id: &Id| {
            self.home(*id).is_some_and(|home| self.groups.iter().any(|g| g.id == home && g.collapsed))
        };
        self.visual_order().into_iter().filter(|id| !hidden(id)).collect()
    }

    /// Anota la sesión activa como la última usada. Devuelve si cambió algo.
    pub fn note_recent(&mut self) -> bool {
        let Some(active) = self.active.filter(|a| self.recent.first() != Some(a)) else { return false };
        self.recent.retain(|id| *id != active && self.sessions.iter().any(|s| s.id == *id));
        self.recent.insert(0, active);
        true
    }

    /// Todas las sesiones, primero las usadas hace menos.
    pub fn recents(&self) -> Vec<Id> {
        let mut order = self.recent.clone();
        order.retain(|id| self.session(*id).is_some());
        let rest = self.visual_order().into_iter().filter(|id| !order.contains(id)).collect::<Vec<_>>();
        order.extend(rest);
        order
    }

    pub fn visual_order(&self) -> Vec<Id> {
        let mut order = vec![];
        for id in self.top() {
            if self.groups.iter().any(|g| g.id == id) {
                order.extend(self.members(id));
            } else {
                order.push(id);
            }
        }
        order
    }

    /// Mueve una sesión al final de un grupo (o a las sueltas).
    pub fn move_to_group(&mut self, id: Id, group: Option<Id>) {
        if let Some(i) = self.sessions.iter().position(|s| s.id == id) {
            let mut s = self.sessions.remove(i);
            s.group = group;
            self.sessions.push(s);
            self.pinned.retain(|&p| p != id);
            self.order = self.unpinned_order();
            if group.is_none() {
                self.move_to_end(id);
            }
        }
    }

    /// Lleva un grupo o una sesión al final del primer nivel.
    pub fn move_to_end(&mut self, id: Id) {
        if let Some(s) = self.session_mut(id) {
            s.group = None;
        }
        self.pinned.retain(|&p| p != id);
        self.order = self.unpinned_order();
        if let Some(i) = self.order.iter().position(|&o| o == id) {
            self.order.remove(i);
            self.order.push(id);
        }
    }

    /// Coloca una sesión junto a otra, adoptando su grupo.
    pub fn move_next_to(&mut self, id: Id, target: Id, after: bool) {
        if id == target {
            return;
        }
        let Some(group) = self.home(target) else { return self.move_top(id, target, after) };
        self.pinned.retain(|&p| p != id);
        let Some(i) = self.sessions.iter().position(|s| s.id == id) else { return };
        let mut s = self.sessions.remove(i);
        s.group = Some(group);
        let at = self.sessions.iter().position(|s| s.id == target).unwrap() + after as usize;
        self.sessions.insert(at, s);
    }

    /// Coloca un grupo o una sesión junto a otro elemento del primer nivel. Junto
    /// a algo fijado queda fijado; junto a lo demás, deja de estarlo.
    pub fn move_top(&mut self, id: Id, target: Id, after: bool) {
        if id == target || !self.top().contains(&target) {
            return;
        }
        if self.is_pinned(target) {
            self.pinned.retain(|&p| p != id);
            let at = self.pinned.iter().position(|&p| p == target).unwrap() + after as usize;
            self.pinned.insert(at, id);
            return;
        }
        self.move_to_end(id);
        if self.order.last() == Some(&id) {
            self.order.pop();
            let at = self.order.iter().position(|&o| o == target).unwrap() + after as usize;
            self.order.insert(at, id);
        }
    }
}

pub fn folder_name(path: &Path) -> String {
    if dirs::home_dir().as_deref() == Some(path) {
        return "~".into();
    }
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// Ruta con el directorio personal abreviado como `~`.
pub fn short_path(path: &Path) -> String {
    match dirs::home_dir().and_then(|h| path.strip_prefix(h).ok().map(Path::to_path_buf)) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn three() -> (State, Id, Id, Id) {
        let mut st = State::default();
        let a = st.add_session("/a".into(), None);
        let b = st.add_session("/b".into(), None);
        let c = st.add_session("/c".into(), None);
        (st, a, b, c)
    }

    #[test]
    fn grouping_and_order() {
        let (mut st, a, b, c) = three();
        let g = st.new_id();
        st.groups.push(Group { id: g, name: "G".into(), collapsed: false });
        st.move_to_group(a, Some(g));
        assert_eq!(st.visual_order(), [b, c, a]);
        st.move_next_to(c, a, false);
        assert_eq!(st.visual_order(), [b, c, a]);
        assert_eq!(st.session(c).unwrap().group, Some(g));
        st.remove_group(g);
        assert!(st.sessions.iter().all(|s| s.group.is_none()));
    }

    #[test]
    fn groups_and_loose_sessions_share_one_order() {
        let (mut st, a, b, c) = three();
        // Archivo anterior, sin orden guardado: sueltas y luego grupos.
        let g = st.new_id();
        st.groups.push(Group { id: g, name: "G".into(), collapsed: false });
        st.session_mut(b).unwrap().group = Some(g);
        st.order.clear();
        assert_eq!(st.top(), [a, c, g]);

        st.move_top(g, a, false);
        assert_eq!(st.visual_order(), [b, a, c]);
        st.move_top(g, a, true);
        assert_eq!(st.top(), [a, g, c]);
        st.move_top(b, g, false);
        assert_eq!(st.top(), [a, b, g, c]);
        st.move_next_to(c, a, false);
        assert_eq!(st.top(), [c, a, b, g]);
        st.move_to_end(a);
        assert_eq!(st.top(), [c, b, g, a]);
        st.move_top(g, g, true);
        st.move_top(g, 999, true);
        assert_eq!(st.top(), [c, b, g, a]);

        // Agrupar y desagrupar no mueve nada de sitio.
        let h = st.add_group("H".into(), b);
        assert_eq!(st.top(), [c, h, g, a]);
        st.remove_group(h);
        assert_eq!(st.top(), [c, b, g, a]);
    }

    #[test]
    fn pinning_keeps_the_way_back() {
        let (mut st, a, b, c) = three();
        let g = st.add_group("G".into(), b);
        assert_eq!(st.top(), [a, g, c]);
        // Una sesión de un grupo se ve arriba, y al desfijarla vuelve a él.
        st.toggle_pin(b);
        assert_eq!((st.top(), st.members(g).count()), (vec![b, a, g, c], 0));
        st.toggle_pin(c);
        st.toggle_pin(g);
        assert_eq!(st.top(), [b, c, g, a]);
        assert_eq!(st.visual_order(), [b, c, a]);
        st.toggle_pin(b);
        assert_eq!(st.visual_order(), [c, b, a]);
        st.toggle_pin(c);
        st.toggle_pin(g);
        assert_eq!(st.top(), [a, g, c]);

        // Arrastrar junto a algo fijado fija; fuera de ahí, desfija.
        st.toggle_pin(a);
        st.move_next_to(c, a, false);
        assert_eq!((st.top(), st.is_pinned(c)), (vec![c, a, g], true));
        st.move_top(a, g, true);
        assert_eq!((st.top(), st.is_pinned(a)), (vec![c, g, a], false));
        st.move_next_to(c, b, true);
        assert_eq!((st.top(), st.home(c)), (vec![g, a], Some(g)));
        // Desagrupar algo fijado deja sus sesiones fijadas en su lugar.
        st.toggle_pin(g);
        st.remove_group(g);
        assert_eq!((st.top(), st.is_pinned(b)), (vec![b, c, a], true));
        st.remove_session(b);
        assert_eq!(st.pinned, [c]);
    }

    #[test]
    fn closing_active_session_selects_neighbour() {
        let (mut st, a, b, c) = three();
        st.active = Some(b);
        st.remove_session(b);
        assert_eq!(st.active, Some(c));
        st.remove_session(c);
        assert_eq!(st.active, Some(a));
        st.remove_session(a);
        assert_eq!(st.active, None);
    }

    #[test]
    fn tabs_keep_active_index_valid() {
        let (mut st, a, ..) = three();
        st.add_tab(a);
        st.add_tab(a);
        assert_eq!(st.session(a).unwrap().active, 2);
        let ids: Vec<Id> = st.session(a).unwrap().tabs.iter().map(|t| t.id).collect();
        st.remove_tab(ids[0]);
        assert_eq!(st.session(a).unwrap().active, 1);
        st.remove_tab(ids[2]);
        assert_eq!(st.session(a).unwrap().active, 0);
        st.remove_tab(ids[1]);
        assert!(st.session(a).unwrap().tabs.is_empty());
        st.add_tab(a);
        assert_eq!(st.session(a).unwrap().active, 0);
    }

    #[test]
    fn panes_stay_together() {
        let (mut st, a, ..) = three();
        let first = st.session(a).unwrap().tabs[0].id;
        st.add_tab(a);
        let last = st.session(a).unwrap().tabs[1].id;
        st.session_mut(a).unwrap().select(0);
        let right = st.add_pane(a, false).unwrap();
        st.session_mut(a).unwrap().focus(first);
        let below = st.add_pane(a, true).unwrap();
        let s = st.session(a).unwrap();
        assert_eq!(s.units(), [vec![first, below, right], vec![last]]);
        assert_eq!(s.tabs.iter().map(|t| t.id).collect::<Vec<_>>(), [first, below, right, last]);
        // Una pestaña nueva va después de los paneles; al volver se recuerda cuál era.
        st.add_tab(a);
        let s = st.session_mut(a).unwrap();
        let new = s.tabs[3].id;
        assert_eq!(s.units(), [vec![first, below, right], vec![new], vec![last]]);
        s.select(0);
        assert_eq!(s.tabs[s.active].id, below);
        s.move_unit(first, 3);
        assert_eq!(s.units(), [vec![new], vec![last], vec![first, below, right]]);
        assert_eq!(s.tabs[s.active].id, below);
        // Se guarda y se lee igual; lo que no cuadra se descarta.
        let text = serde_json::to_string(&st).unwrap();
        let mut back: State = serde_json::from_str(&text).unwrap();
        back.repair();
        assert_eq!(back.session(a).unwrap().units(), st.session(a).unwrap().units());
        let s = back.session_mut(a).unwrap();
        s.tabs.retain(|t| t.id != right);
        back.repair();
        assert!(back.session(a).unwrap().splits.is_empty());
        // Cerrar un panel pasa al de al lado, y con uno solo ya no hay división.
        st.remove_tab(below);
        let s = st.session(a).unwrap();
        assert_eq!((s.tabs[s.active].id, s.units().len()), (first, 3));
        st.remove_tab(right);
        let s = st.session(a).unwrap();
        assert!(s.splits.is_empty() && s.tabs[s.active].id == first);
    }

    #[test]
    fn old_files_get_compact_sizes_once() {
        let path = std::env::temp_dir().join(format!("elepe-old-{}.json", std::process::id()));
        fs::write(&path, r#"{"font_size":13.0,"sidebar_width":220.0}"#).unwrap();
        let mut st = State::load(&path);
        assert_eq!((st.font_size, st.sidebar_width), (12.0, 190.0));
        st.font_size = 13.0;
        st.save(&path).unwrap();
        assert_eq!(State::load(&path).font_size, 13.0);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn round_trip_and_corrupt_file() {
        let dir = std::env::temp_dir().join(format!("elepe-test-{}", std::process::id()));
        let path = dir.join("state.json");
        let (st, ..) = three();
        st.save(&path).unwrap();
        assert_eq!(State::load(&path), st);
        fs::write(&path, "{ roto").unwrap();
        assert_eq!(State::load(&path), State::default());
        assert!(path.with_extension("json.bak").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
