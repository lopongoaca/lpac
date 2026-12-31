//! Ventana principal: barra lateral, pestañas y consola activa.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Event, Frame, Id as UiId, Key, Layout, Margin, Modal,
    Panel, PointerButton, Pos2, Rect, Response, ScrollArea, Sense, Stroke, TextEdit, Ui, UiBuilder,
    ViewportBuilder, ViewportCommand, ViewportId, pos2, vec2,
};

use crate::agent::Agent;
use crate::ask::{self, Ask};
use crate::editor::Editor;
use crate::files::{self, Files};
use crate::hotkeys;
use crate::images;
use crate::model::{Session, Id, State, short_path};
use crate::notify::{self, Message, Notifier};
use crate::notes::{self, Note};
use crate::restore::{self, Hooks, Running};
use crate::palette::{Entry, Hit, Outcome, Palette};
use crate::servers::{self, Project, Server, Servers};
use crate::split::Bar;
use crate::ssh::{self, Host, Link};
use crate::terminal::{Notice, Terminal};
use crate::theme::{self, ACCENT, CHROME, HOVER, SELECTED, SURFACE, TEXT, TEXT_DIM, TEXT_MID};
use crate::updates::{self, Updates};
use crate::view::{self, View};

const BAR: f32 = 34.0;
const HEAD: f32 = 24.0;
const ROW: f32 = 25.0;
/// De una fila a la siguiente, con su separación.
const ROW_STEP: f32 = ROW + 1.0;
/// Altura del centro de los botones de ventana de macOS.
const LIGHTS_Y: f32 = 16.0;
const BUTTON: f32 = 22.0;
const SERVER: f32 = 22.0;
/// Servidores a la vista antes de tener que desplazarse.
const SERVERS: usize = 8;
/// Nombre de las pestañas donde se levantan servidores desde la lista.
const SERVER_TAB: &str = "servidor";
/// Con la consola quieta este tiempo, el servidor no arrancó.
const GAVE_UP: Duration = Duration::from_secs(4);

/// Con ⌃ sostenido este tiempo salen la lista de recientes o los números.
const PEEK: Duration = Duration::from_millis(200);
const HINTS: Duration = Duration::from_millis(400);

/// Cambio de sesión con ⌃Q, que se decide al soltar ⌃.
struct Switch {
    order: Vec<Id>,
    index: usize,
    since: Instant,
    /// Se pulsó más de una vez: hace falta ver la lista.
    list: bool,
}

/// Servidor que se está levantando.
struct Start {
    dir: PathBuf,
    tab: Id,
    since: Instant,
    /// Desde cuándo no corre nada en su consola.
    quiet: Option<Instant>,
}

impl Start {
    fn failed(&self) -> bool {
        self.quiet.is_some_and(|q| q.elapsed() >= GAVE_UP)
    }
}
/// Espacio de los botones de ventana de macOS.
const LIGHTS: f32 = 78.0;

struct Console {
    terminal: Terminal,
    view: View,
}

#[derive(Clone, Copy, PartialEq)]
enum Item {
    Session(Id),
    Group(Id),
    Tab(Id),
}

struct Rename {
    item: Item,
    text: String,
    started: bool,
}

/// Dónde cae lo que se arrastra en la barra lateral.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Spot {
    /// Dentro de un grupo, al final.
    Into(Id),
    /// Antes o después de una sesión, en su mismo grupo.
    Beside(Id, bool),
    /// Antes o después de un grupo o sesión suelta, en el primer nivel.
    Top(Id, bool),
    End,
}

/// Cambios pedidos por la interfaz; se aplican al terminar de dibujar.
enum Action {
    Select(Id),
    NewSession(Option<Id>),
    NewNotes(Option<Id>),
    OpenFolder,
    /// Guarda en un .txt una nota, o todas las de una sesión.
    Export(Item),
    /// Muestra en Finder la carpeta de notas cerradas.
    ClosedNotes,
    /// Entra a un servidor por ssh, en su propia sesión.
    Connect(String),
    NewSessionAt(PathBuf),
    AskCloseSession(Id),
    NewTab,
    SelectTab(usize),
    /// Un panel, o una pestaña sin dividir.
    AskCloseTab(Id),
    /// La pestaña completa, con todos sus paneles.
    AskCloseUnit(Id),
    /// Divide la pestaña: a la derecha, o hacia abajo.
    Divide(bool),
    /// Pasa a otro panel de la pestaña.
    Pane(Id),
    /// Amplía el panel en uso, o vuelve a mostrar todos.
    Zoom,
    /// Vuelve cada panel una pestaña.
    Undivide(Id),
    /// Reparte de nuevo una división de la pestaña a la vista.
    Ratio(usize, f32),
    MoveTab(Id, usize),
    Drop(Item, Spot),
    ToGroup(Id, Option<Id>),
    ToNewGroup(Id),
    ToggleGroup(Id),
    /// Cierra (o abre) todos los grupos.
    CollapseGroups(bool),
    RemoveGroup(Id),
    TogglePin(Id),
    Color(Id, usize),
    Rename(Item),
    ToggleSidebar,
    ToggleServers,
    StartServer(Project),
    AskStop(i32, u16),
    GoToTab(Id),
    ToggleFiles,
    OpenFile(PathBuf),
}

#[derive(Clone, Copy, PartialEq)]
enum Close {
    Tab(Id),
    /// Todos los paneles de la pestaña donde está este.
    Unit(Id),
    Session(Id),
    /// Servidor levantado fuera de la app, por proceso y puerto.
    Server(i32, u16),
    App,
}

pub struct App {
    state: State,
    path: PathBuf,
    dirty: bool,
    consoles: HashMap<Id, Console>,
    failed: HashMap<Id, String>,
    notes: HashMap<Id, Note>,
    /// Pestañas que tocaron la campana sin que se hayan visto.
    alerts: HashSet<Id>,
    notices: (Sender<(Id, Notice)>, Receiver<(Id, Notice)>),
    rename: Option<Rename>,
    confirm: Option<Close>,
    quitting: bool,
    hooks: Hooks,
    /// Consolas con programas por relanzar desde la última vez.
    pending: Vec<Id>,
    files: Files,
    /// Explorador de cada servidor con sesión abierta.
    remotes: HashMap<String, Files>,
    servers: Servers,
    switch: Option<Switch>,
    /// Desde cuándo está ⌃ sostenido, sin otra tecla.
    control: Option<Instant>,
    starts: Vec<Start>,
    /// Lo que corría en cada consola la última vez que se miró.
    running: Vec<(Id, restore::Running)>,
    /// Comando que debe correr una consola al abrirse.
    commands: HashMap<Id, String>,
    /// Servidores de `~/.ssh/config`.
    hosts: Vec<Host>,
    editors: Vec<(PathBuf, Arc<Mutex<Editor>>)>,
    palette: Option<Palette>,
    /// Cuadro para pedir comandos (⌘I).
    ask: Option<Ask>,
    systems: ask::Systems,
    /// Otro `claude`, para las pruebas.
    claude: Option<PathBuf>,
    updates: Updates,
    /// Lista de atajos a la vista.
    hotkeys: bool,
    /// Imagen de una consola, en grande.
    picture: Option<Arc<images::Image>>,
    /// Dónde se dibujan las consolas y cuál tenía el teclado.
    area: Rect,
    typing: Option<Id>,
    title: String,
    notifier: Option<Notifier>,
    #[cfg(target_os = "macos")]
    _menu: Option<crate::menu::Menu>,
    #[cfg(target_os = "macos")]
    _pictures: Option<crate::clipboard::Watch>,
    /// Agentes que estaban trabajando, y cuándo dar por cierto que pararon.
    working: HashMap<Id, Option<f64>>,
    /// Pestañas con una notificación a la vista.
    notified: HashSet<Id>,
    #[cfg(test)]
    sent: Vec<Message>,
}

impl App {
    pub fn new(ctx: &egui::Context, mut state: State, path: PathBuf) -> Self {
        theme::install(ctx);
        ctx.set_theme(egui::Theme::Dark);
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        ctx.all_styles_mut(|s| {
            s.animation_time = 0.0;
            s.interaction.selectable_labels = false;
            s.visuals.panel_fill = CHROME;
            s.visuals.window_fill = Color32::from_rgb(0x22, 0x23, 0x27);
            s.visuals.window_stroke = Stroke::new(1.0, Color32::from_rgb(0x36, 0x38, 0x3e));
            s.visuals.override_text_color = Some(TEXT);
            s.visuals.selection.bg_fill = theme::SELECTION;
            s.visuals.selection.stroke = Stroke::new(1.0, ACCENT);
            for font in s.text_styles.values_mut() {
                font.size = 12.0;
            }
        });
        let mut hooks = Hooks::install(path.parent().unwrap_or(Path::new("."))).unwrap_or_else(|err| {
            eprintln!("no se podrán restaurar programas: {err}");
            Hooks::fallback()
        });
        let notices = channel();
        let (clicks, repaint) = (notices.0.clone(), ctx.clone());
        let notifier = Notifier::new(move |tab| {
            let _ = clicks.send((tab, Notice::Open));
            repaint.request_repaint();
        });
        #[cfg(target_os = "macos")]
        let menu = {
            let (choices, repaint) = (notices.0.clone(), ctx.clone());
            crate::menu::install(move |choice| {
                let _ = choices.send((0, choice));
                repaint.request_repaint();
            })
        };
        #[cfg(target_os = "macos")]
        let pictures = {
            let (copied, repaint) = (notices.0.clone(), ctx.clone());
            crate::clipboard::watch(move |png| {
                let _ = copied.send((0, Notice::Picture(png)));
                repaint.request_repaint();
            })
        };
        hooks.quiet = notifier.as_ref().is_some_and(Notifier::allowed);
        let auto = |run: &Running| restore::plan(run).is_some_and(|r| r.go);
        let pending = state
            .sessions
            .iter()
            .flat_map(|s| &s.tabs)
            .filter(|t| t.run.as_ref().is_some_and(auto))
            .map(|t| t.id)
            .collect();
        let fresh = state.sessions.is_empty();
        if fresh {
            state.add_session(dirs::home_dir().unwrap_or_else(|| "/".into()), None);
        }
        let staged = path.with_file_name("actualizacion");
        let updates = if cfg!(test) { Updates::off(staged) } else { Updates::watch(ctx, staged, state.updates) };
        let mut app = Self {
            state,
            path,
            updates,
            dirty: fresh,
            consoles: HashMap::new(),
            failed: HashMap::new(),
            notes: HashMap::new(),
            alerts: HashSet::new(),
            notices,
            rename: None,
            confirm: None,
            quitting: false,
            hooks,
            pending,
            files: Files::default(),
            remotes: HashMap::new(),
            switch: None,
            control: None,
            starts: vec![],
            running: vec![],
            commands: HashMap::new(),
            hosts: if cfg!(test) { vec![] } else { ssh::hosts() },
            // Las pruebas ponen su propia lista.
            servers: if cfg!(test) { Servers::default() } else { Servers::watch(ctx) },
            editors: Vec::new(),
            palette: None,
            ask: None,
            systems: Default::default(),
            claude: None,
            hotkeys: false,
            picture: None,
            area: Rect::ZERO,
            typing: None,
            title: String::new(),
            notifier,
            #[cfg(target_os = "macos")]
            _menu: menu,
            #[cfg(target_os = "macos")]
            _pictures: pictures,
            working: HashMap::new(),
            notified: HashSet::new(),
            #[cfg(test)]
            sent: vec![],
        };
        app.load_notes();
        app
    }

    /// Nombre de archivo y texto para exportar; nada si no hay qué guardar.
    fn exported(&self, item: Item) -> Option<(String, String)> {
        match item {
            Item::Tab(id) => {
                let note = self.notes.get(&id).filter(|n| !n.unreadable && !n.is_blank())?;
                Some((notes::file_name(&self.tab_label(id)), note.plain()))
            },
            Item::Session(id) => {
                let session = self.state.session(id).filter(|s| s.notes)?;
                let one = |t: &crate::model::Tab| {
                    let (_, text) = self.exported(Item::Tab(t.id))?;
                    let title = self.tab_label(t.id);
                    Some(format!("{title}\n{}\n\n{text}", "=".repeat(title.chars().count())))
                };
                let texts: Vec<String> = session.tabs.iter().filter_map(one).collect();
                (!texts.is_empty()).then(|| (notes::file_name(&session.title()), texts.join("\n\n")))
            },
            Item::Group(_) => None,
        }
    }

    fn export(&self, item: Item) {
        let Some((name, text)) = self.exported(item) else { return };
        let dialog = rfd::FileDialog::new().set_title("Exportar notas").set_file_name(name).add_filter("Texto", &["txt"]);
        let Some(path) = dialog.save_file() else { return };
        // Escribir encima del archivo de una nota abierta la dañaría.
        let result = if self.notes.values().any(|n| n.is_at(&path)) {
            Err("Ese archivo es una nota de lpac. Elige otro nombre o carpeta.".to_owned())
        } else {
            std::fs::write(&path, text).map_err(|err| err.to_string())
        };
        if let Err(err) = result {
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("No se pudo exportar")
                .set_description(err)
                .show();
        }
    }

    /// Abre las notas que falten, y crea el archivo de las nuevas.
    fn load_notes(&mut self) {
        let dir = self.path.with_file_name("notas");
        for tab in self.state.sessions.iter_mut().filter(|s| s.notes).flat_map(|s| &mut s.tabs) {
            if self.notes.contains_key(&tab.id) || self.failed.contains_key(&tab.id) {
                continue;
            }
            if tab.note.is_none() {
                match notes::create(&dir) {
                    Ok(name) => tab.note = Some(name),
                    Err(err) => {
                        self.failed.insert(tab.id, err.to_string());
                    },
                }
                self.dirty = true;
            }
            if let Some(name) = &tab.note {
                self.notes.insert(tab.id, Note::open(dir.join(name)));
            }
        }
    }

    /// Notas con texto entre estas pestañas.
    fn written(&self, tabs: &[Id]) -> usize {
        tabs.iter().filter(|t| self.notes.get(t).is_some_and(|n| !n.is_blank())).count()
    }

    fn current_tab(&self) -> Option<Id> {
        let s = self.state.current()?;
        s.tabs.get(s.active).map(|t| t.id)
    }

    /// Las consolas a la vista: una, o los paneles de la pestaña.
    fn visible(&self) -> Vec<Id> {
        let Some((s, id)) = self.state.current().and_then(|s| Some((s, s.tabs.get(s.active)?.id))) else { return vec![] };
        match s.split_of(id) {
            Some(split) if !split.zoom => split.root.panes(),
            _ => vec![id],
        }
    }

    /// La pestaña de la barra donde está `id`, con todos sus paneles.
    fn unit(&self, id: Id) -> Vec<Id> {
        self.state.sessions.iter().find(|s| s.tabs.iter().any(|t| t.id == id)).map_or_else(|| vec![id], |s| s.unit(id))
    }

    /// De qué panel toma su nombre la pestaña: del que tenga uno puesto a mano,
    /// para que no cambie al pasar de un panel a otro.
    fn namesake(&self, id: Id) -> Id {
        let Some(s) = self.state.sessions.iter().find(|s| s.tabs.iter().any(|t| t.id == id)) else { return id };
        let Some(split) = s.split_of(id) else { return id };
        let panes = split.root.panes();
        s.tabs.iter().find(|t| panes.contains(&t.id) && t.name.is_some()).map_or(split.focus, |t| t.id)
    }

    fn session_tabs(&self, id: Id) -> Vec<Id> {
        self.state.session(id).map(|s| s.tabs.iter().map(|t| t.id).collect()).unwrap_or_default()
    }

    fn busy(&self, tabs: &[Id]) -> usize {
        tabs.iter().filter(|t| self.consoles.get(t).is_some_and(|c| c.terminal.is_busy())).count()
    }

    /// Lo más urgente que hace un agente en estas consolas.
    fn agent(&self, tabs: &[Id]) -> Option<Agent> {
        tabs.iter().filter_map(|t| self.consoles.get(t)?.terminal.agent()).max()
    }

    fn drain_notices(&mut self, ctx: &egui::Context) {
        while let Ok((id, notice)) = self.notices.1.try_recv() {
            match notice {
                Notice::Title(title, agent) => {
                    if let Some(c) = self.consoles.get_mut(&id) {
                        c.terminal.set_title(title, agent);
                    }
                },
                Notice::Bell => {
                    let focused = ctx.input(|i| i.focused);
                    if !focused || !self.visible().contains(&id) {
                        self.alerts.insert(id);
                    }
                    if !focused {
                        let kind = egui::UserAttentionType::Informational;
                        ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(kind));
                    }
                },
                Notice::Copy(text) => ctx.copy_text(text),
                Notice::Open => self.open_tab(id, ctx),
                Notice::Quit => self.ask_close(Close::App, ctx),
                Notice::Updates => {
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                    self.updates.ask();
                },
                Notice::Hotkeys => {
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                    self.hotkeys = true;
                },
                Notice::Picture(png) => {
                    if let Some(console) = self.current_tab().and_then(|t| self.consoles.get_mut(&t)) {
                        console.view.paste = Some(png);
                    }
                },
                Notice::ClosedNotes => self.apply(Action::ClosedNotes, ctx),
                Notice::Exit => {
                    if self.consoles.contains_key(&id) {
                        self.close_tab(id);
                    }
                },
            }
        }
    }

    /// Trae la app al frente en una pestaña concreta.
    fn open_tab(&mut self, id: Id, ctx: &egui::Context) {
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        let found = self.state.sessions.iter_mut().find_map(|s| {
            s.focus(id).then_some(s.id)
        });
        // Pudo cerrarse mientras la notificación seguía a la vista.
        let Some(session) = found else { return };
        self.state.active = Some(session);
        if let Some(group) = self.state.home(session)
            && let Some(g) = self.state.groups.iter_mut().find(|g| g.id == group)
        {
            g.collapsed = false;
        }
        self.palette = None;
        self.dirty = true;
        ctx.request_repaint();
    }

    /// Avisa cuando un agente termina o pide algo en una pestaña que no se ve.
    fn watch_agents(&mut self, ctx: &egui::Context) {
        /// Entre un paso y otro el agente puede parecer libre un instante.
        const SETTLE: f64 = 1.0;
        let (time, focused) = ctx.input(|i| (i.time, i.focused));
        let visible = self.visible();
        let mut stopped = vec![];
        self.working.retain(|id, _| self.consoles.contains_key(id));
        for (&id, console) in &self.consoles {
            let agent = console.terminal.agent();
            if agent == Some(Agent::Working) {
                self.working.insert(id, None);
            } else if let Some(due) = self.working.get_mut(&id) {
                let due = *due.get_or_insert(time + SETTLE);
                if time >= due {
                    stopped.push((id, agent));
                } else {
                    ctx.request_repaint_after(std::time::Duration::from_secs_f64((due - time).max(0.01)));
                }
            }
        }
        for (id, agent) in stopped {
            self.working.remove(&id);
            if !(focused && visible.contains(&id)) {
                self.announce(id, agent == Some(Agent::Waiting));
            }
        }
    }

    fn announce(&mut self, id: Id, waiting: bool) {
        // Si el programa ya no está, lo cerró la persona.
        let Some(name) = self.consoles.get(&id).and_then(|c| c.terminal.agent_name()).map(str::to_owned) else {
            return;
        };
        let lazygit = self.consoles.get(&id).is_some_and(|c| c.terminal.is_lazygit());
        if lazygit && !waiting {
            return;
        }
        let need = self.consoles.get(&id).and_then(|c| c.terminal.need()).map(str::to_owned);
        let Some(session) = self.state.sessions.iter().find(|s| s.tabs.iter().any(|t| t.id == id)) else { return };
        let run = session.tabs.iter().find(|t| t.id == id).and_then(|t| t.run.as_ref());
        let said = run.and_then(|r| r.claude.as_deref()).filter(|_| !waiting).and_then(restore::last_message);
        let what = if lazygit {
            "te necesita"
        } else if waiting { "espera tu respuesta" } else { "terminó" };
        let message = Message {
            tab: id,
            title: format!("{} · {name} {what}", session.title()),
            subtitle: self.tab_label(id),
            body: need.or(said.map(|s| notify::summary(&s))).unwrap_or_default(),
            // En Claude el sonido ya lo pone `claude-notifier`.
            sound: name != "Claude",
        };
        if !waiting {
            self.alerts.insert(id);
        }
        if let Some(notifier) = &self.notifier {
            notifier.send(&message);
        }
        self.notified.insert(id);
        #[cfg(test)]
        self.sent.push(message);
    }

    /// La pestaña ya se vio: sobran su punto y su notificación.
    fn seen(&mut self, id: Id) {
        self.alerts.remove(&id);
        if self.notified.remove(&id)
            && let Some(notifier) = &self.notifier
        {
            notifier.clear(id);
        }
    }

    fn close_tab(&mut self, id: Id) {
        self.consoles.remove(&id);
        self.failed.remove(&id);
        if let Some(note) = self.notes.remove(&id)
            && let Err(err) = note.discard()
        {
            eprintln!("la nota cerrada queda en su carpeta: {err}");
        }
        self.seen(id);
        self.state.remove_tab(id);
        self.dirty = true;
    }

    fn close(&mut self, what: Close, ctx: &egui::Context) {
        match what {
            Close::Tab(id) => self.close_tab(id),
            Close::Unit(id) => {
                for tab in self.unit(id) {
                    self.close_tab(tab);
                }
            },
            Close::Session(id) => {
                for tab in self.session_tabs(id) {
                    self.close_tab(tab);
                }
                self.state.remove_session(id);
                self.dirty = true;
            },
            Close::Server(pid, port) => self.stop_server(pid, port, ctx),
            Close::App => {
                self.quitting = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            },
        }
    }

    /// Cierra directamente, o pregunta si hay programas corriendo.
    fn ask_close(&mut self, what: Close, ctx: &egui::Context) {
        let tabs = self.affected(what);
        if self.busy(&tabs) + self.written(&tabs) + self.unsaved(what) > 0 {
            self.confirm = Some(what);
        } else {
            self.close(what, ctx);
        }
    }

    fn affected(&self, what: Close) -> Vec<Id> {
        match what {
            Close::Tab(id) => vec![id],
            Close::Unit(id) => self.unit(id),
            Close::Session(id) => self.session_tabs(id),
            Close::Server(..) => vec![],
            Close::App => self.consoles.keys().copied().collect(),
        }
    }

    fn apply(&mut self, action: Action, ctx: &egui::Context) {
        self.dirty = true;
        match action {
            Action::Select(id) => self.state.active = Some(id),
            Action::NewSession(group) => {
                self.state.add_session(dirs::home_dir().unwrap_or_else(|| "/".into()), group);
            },
            Action::NewNotes(group) => {
                let id = self.state.add_session(dirs::home_dir().unwrap_or_else(|| "/".into()), group);
                if let Some(s) = self.state.session_mut(id) {
                    s.notes = true;
                }
                self.load_notes();
            },
            Action::OpenFolder => {
                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                    self.state.add_session(dir, None);
                }
            },
            Action::Export(item) => self.export(item),
            Action::Connect(alias) => self.connect(&alias, ctx),
            Action::ClosedNotes => {
                let dir = notes::closed_dir(&self.path.with_file_name("notas"));
                // Sin ninguna cerrada todavía no existe.
                let _ = std::fs::create_dir_all(&dir);
                crate::files::run_open(&[dir.as_ref()]);
            },
            Action::NewSessionAt(dir) => {
                self.state.add_session(dir, None);
            },
            Action::AskCloseSession(id) => self.ask_close(Close::Session(id), ctx),
            Action::NewTab => match self.state.active {
                Some(id) => {
                    self.state.add_tab(id);
                    self.begin_tab();
                },
                None => self.apply(Action::NewSession(None), ctx),
            },
            Action::SelectTab(i) => {
                if let Some(s) = self.state.current_mut() {
                    s.select(i);
                }
            },
            Action::AskCloseTab(id) => self.ask_close(Close::Tab(id), ctx),
            Action::AskCloseUnit(id) => self.ask_close(Close::Unit(id), ctx),
            Action::Divide(down) => {
                if let Some(id) = self.state.active.filter(|_| self.can_divide(down))
                    && self.state.add_pane(id, down).is_some()
                {
                    self.begin_tab();
                }
            },
            Action::Pane(id) => {
                if let Some(s) = self.state.current_mut() {
                    s.focus(id);
                }
            },
            Action::Zoom => {
                let id = self.current_tab();
                if let Some(split) = id.and_then(|id| self.state.current_mut()?.split_mut(id)) {
                    split.zoom = !split.zoom;
                }
            },
            Action::Undivide(id) => {
                if let Some(s) = self.state.current_mut() {
                    s.splits.retain(|split| !split.root.panes().contains(&id));
                }
            },
            Action::Ratio(index, ratio) => {
                let id = self.current_tab();
                if let Some(split) = id.and_then(|id| self.state.current_mut()?.split_mut(id)) {
                    split.root.set_ratio(index, ratio);
                }
            },
            Action::MoveTab(id, to) => {
                if let Some(s) = self.state.current_mut() {
                    s.move_unit(id, to);
                }
            },
            Action::Drop(Item::Session(id) | Item::Group(id), spot) => match spot {
                Spot::Into(group) => self.state.move_to_group(id, Some(group)),
                Spot::Beside(target, after) => self.state.move_next_to(id, target, after),
                Spot::Top(target, after) => self.state.move_top(id, target, after),
                Spot::End => self.state.move_to_end(id),
            },
            Action::Drop(Item::Tab(_), _) => {},
            Action::ToGroup(id, group) => self.state.move_to_group(id, group),
            Action::ToNewGroup(session) => {
                let id = self.state.add_group("Grupo nuevo".into(), session);
                self.start_rename(Item::Group(id));
            },
            Action::CollapseGroups(collapsed) => {
                for g in &mut self.state.groups {
                    g.collapsed = collapsed;
                }
            },
            Action::ToggleGroup(id) => {
                if let Some(g) = self.state.groups.iter_mut().find(|g| g.id == id) {
                    g.collapsed = !g.collapsed;
                }
            },
            Action::RemoveGroup(id) => self.state.remove_group(id),
            Action::TogglePin(id) => self.state.toggle_pin(id),
            Action::Color(id, color) => {
                if let Some(s) = self.state.session_mut(id) {
                    s.color = color;
                }
            },
            Action::Rename(item) => self.start_rename(item),
            Action::ToggleSidebar => self.state.sidebar = !self.state.sidebar,
            Action::ToggleServers => self.state.servers_collapsed = !self.state.servers_collapsed,
            Action::AskStop(pid, port) => {
                // Lo de fuera puede ser de otro trabajo: se confirma.
                match self.server(pid, port).map(|s| self.server_tab(&s)) {
                    Some(Some(_)) => self.stop_server(pid, port, ctx),
                    Some(None) => self.confirm = Some(Close::Server(pid, port)),
                    None => {},
                }
            },
            Action::StartServer(project) => self.start_server(project, ctx),
            Action::GoToTab(id) => self.open_tab(id, ctx),
            Action::ToggleFiles => {
                self.state.files = !self.state.files;
                self.files.refresh();
            },
            Action::OpenFile(path) => self.open_file(&path, ctx),
        }
    }

    /// Prepara la pestaña o el panel recién creado.
    fn begin_tab(&mut self) {
        self.load_notes();
        let alias = self.state.current().and_then(|s| s.ssh.clone());
        if let (Some(alias), Some(tab)) = (alias, self.current_tab()) {
            self.commands.insert(tab, ssh::command(&alias));
        }
    }

    /// Los paneles muy chicos no sirven para nada.
    fn can_divide(&self, down: bool) -> bool {
        let Some((s, id)) = self.state.current().and_then(|s| Some((s, s.tabs.get(s.active)?.id))) else { return false };
        let size = match s.split_of(id) {
            Some(split) => split.root.place(self.area).0.iter().find(|p| p.0 == id).map_or(self.area.size(), |p| p.1.size()),
            None => self.area.size(),
        };
        if down { size.y >= 140.0 } else { size.x >= 240.0 }
    }

    fn start_rename(&mut self, item: Item) {
        let text = match item {
            Item::Session(id) => self.state.session(id).map(|s| s.title()),
            Item::Group(id) => self.state.groups.iter().find(|g| g.id == id).map(|g| g.name.clone()),
            Item::Tab(id) => Some(self.tab_label(id)),
        };
        self.rename = text.map(|text| Rename { item, text, started: false });
    }

    /// Un nombre vacío vuelve al automático (los grupos conservan el suyo).
    fn finish_rename(&mut self, rename: Rename) {
        let name = Some(rename.text.trim().to_owned()).filter(|n| !n.is_empty());
        match rename.item {
            Item::Session(id) => {
                if let Some(s) = self.state.session_mut(id) {
                    s.name = name;
                }
            },
            Item::Group(id) => {
                if let (Some(g), Some(name)) = (self.state.groups.iter_mut().find(|g| g.id == id), name) {
                    g.name = name;
                }
            },
            Item::Tab(id) => {
                if let Some(t) = self.state.sessions.iter_mut().flat_map(|s| &mut s.tabs).find(|t| t.id == id) {
                    t.name = name;
                }
            },
        }
        self.dirty = true;
    }

    fn tab_label(&self, id: Id) -> String {
        let tab = self.state.sessions.iter().flat_map(|s| &s.tabs).find(|t| t.id == id);
        if let Some(name) = tab.and_then(|t| t.name.clone()) {
            return name;
        }
        if let Some(note) = self.notes.get(&id) {
            return note.title().unwrap_or("Nota").to_owned();
        }
        self.consoles.get(&id).map_or("consola", |c| c.terminal.label()).to_owned()
    }

    fn shortcuts(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let mut pressed = Vec::new();
        let mut quick = Vec::new();
        let mut push = Vec::new();
        let split = self.current_tab().and_then(|t| self.state.current()?.split_of(t));
        let (divided, notes) = (split.is_some(), self.state.current().is_some_and(|s| s.notes));
        ctx.input_mut(|i| {
            i.events.retain(|event| {
                let Event::Key { key, pressed: true, modifiers: m, repeat, .. } = event else { return true };
                let control = m.ctrl && !m.command && !m.alt;
                if control && (*key == Key::Q || (!m.shift && digit(*key).is_some())) {
                    if !repeat {
                        quick.push((*key, m.shift));
                    }
                    return false;
                }
                if control && *key == Key::Escape && self.switch.take().is_some() {
                    return false;
                }
                let arrow = matches!(key, Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown);
                if divided && arrow && m.command && m.ctrl && !m.alt && !m.shift {
                    push.push(*key);
                    return false;
                }
                // Solo hacen algo con paneles; ⇧⌘Enter en las notas abre un bloque.
                let pane = match key {
                    Key::OpenBracket | Key::CloseBracket => !m.shift && !m.alt,
                    Key::Enter => m.shift && !m.alt && !notes,
                    _ => false,
                };
                if divided && pane && m.command {
                    pressed.push((*key, m.shift, m.alt, *repeat));
                    return false;
                }
                let app = (m.command && is_shortcut(*key, m.shift, m.alt)) || (m.ctrl && *key == Key::Tab);
                if app {
                    pressed.push((*key, m.shift, m.alt, *repeat));
                }
                !app
            });
        });
        self.quick_switch(ctx, quick, actions);
        for arrow in push {
            let id = self.current_tab();
            if let Some((id, split)) = id.and_then(|id| Some((id, self.state.current_mut()?.split_mut(id)?))) {
                self.dirty |= split.root.push(id, arrow);
            }
        }
        for (key, shift, alt, repeat) in pressed {
            let size = self.state.font_size;
            match (key, shift, alt) {
                (Key::Plus | Key::Equals, ..) => self.set_font_size(size + 1.0),
                (Key::Minus, ..) => self.set_font_size(size - 1.0),
                (Key::Num0, ..) => self.set_font_size(State::default().font_size),
                (Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight, _, true)
                    if self.pane_toward(key).is_some() =>
                {
                    actions.extend(self.pane_toward(key).map(Action::Pane));
                },
                (Key::OpenBracket, ..) => self.step_pane(-1, actions),
                (Key::CloseBracket, ..) => self.step_pane(1, actions),
                (Key::ArrowUp, _, true) => self.step_session(-1, actions),
                (Key::ArrowDown, _, true) => self.step_session(1, actions),
                (Key::ArrowLeft, _, true) | (Key::Tab, true, _) => self.step_tab(-1, actions),
                (Key::ArrowRight, _, true) | (Key::Tab, false, _) => self.step_tab(1, actions),
                _ if repeat => {},
                (Key::S, ..) => actions.extend(self.current_tab().map(|t| Action::Export(Item::Tab(t)))),
                (Key::Enter, ..) => actions.push(Action::Zoom),
                (Key::D, down, _) => actions.push(Action::Divide(down)),
                (Key::T, false, _) => actions.push(Action::NewTab),
                (Key::N, false, _) => actions.push(Action::NewSession(None)),
                (Key::N, true, _) => actions.push(Action::NewNotes(None)),
                (Key::O, false, _) => actions.push(Action::OpenFolder),
                (Key::B, false, _) => actions.push(Action::ToggleSidebar),
                (Key::B, true, _) => actions.push(Action::ToggleFiles),
                (Key::P, ..) => {
                    self.ask = None;
                    self.palette = if self.palette.is_none() { Some(Palette::default()) } else { None };
                },
                (Key::I, ..) => self.toggle_ask(),
                (Key::W, true, _) => actions.extend(self.state.active.map(Action::AskCloseSession)),
                (Key::W, false, _) => actions.extend(match self.current_tab() {
                    Some(tab) => Some(Action::AskCloseTab(tab)),
                    None => self.state.active.map(Action::AskCloseSession),
                }),
                (Key::R, true, _) => actions.extend(self.state.active.map(|s| Action::Rename(Item::Session(s)))),
                (Key::R, false, _) => actions.extend(self.current_tab().map(|t| Action::Rename(Item::Tab(self.namesake(t))))),
                (Key::K, false, _) => {
                    if let Some(c) = self.current_tab().and_then(|t| self.consoles.get(&t)) {
                        c.terminal.term.lock().grid_mut().clear_history();
                        c.terminal.write("\x0c");
                    }
                },
                (Key::Q, false, _) => self.ask_close(Close::App, ctx),
                (Key::M, false, _) => ctx.send_viewport_cmd(ViewportCommand::Minimized(true)),
                (Key::H, false, _) => hide_app(),
                (key, ..) => {
                    if let Some(n) = digit(key) {
                        actions.push(Action::SelectTab(n - 1));
                    }
                },
            }
        }
    }

    /// ⌃Q brinca a la sesión anterior; con ⌃ sostenido sigue por las recientes.
    /// ⌃1…9 va directo a una sesión de la barra.
    fn quick_switch(&mut self, ctx: &egui::Context, keys: Vec<(Key, bool)>, actions: &mut Vec<Action>) {
        for (key, back) in keys {
            if let Some(n) = digit(key) {
                self.switch = None;
                if let Some(id) = self.state.visible_order().get(n - 1) {
                    self.palette = None;
                    actions.push(Action::Select(*id));
                }
                continue;
            }
            match &mut self.switch {
                Some(s) => {
                    let len = s.order.len();
                    s.index = (s.index + if back { len - 1 } else { 1 }) % len;
                    s.list = true;
                },
                None => {
                    let order = self.state.recents();
                    if order.len() > 1 {
                        self.palette = None;
                        // La primera es la que se está viendo.
                        let index = if back { order.len() - 1 } else { 1 };
                        self.switch = Some(Switch { order, index, since: Instant::now(), list: false });
                    }
                },
            }
        }

        let (held, other) = ctx.input(|i| {
            let m = i.modifiers;
            let key = |e: &Event| matches!(e, Event::Key { pressed: true, .. });
            (m.ctrl && !m.command && !m.alt, i.events.iter().any(key))
        });
        if !held {
            self.control = None;
            if let Some(s) = self.switch.take() {
                actions.push(Action::Select(s.order[s.index]));
            }
            return;
        }
        // ⌃C y similares: los números estorbarían.
        self.control = match self.control {
            Some(_) if other => Some(Instant::now()),
            None => Some(Instant::now()),
            since => since,
        };
        let wait = |since: Instant, delay: Duration| delay.checked_sub(since.elapsed());
        let next = [self.control.and_then(|c| wait(c, HINTS)), self.switch.as_ref().and_then(|s| wait(s.since, PEEK))];
        if let Some(next) = next.into_iter().flatten().min() {
            ctx.request_repaint_after(next + Duration::from_millis(5));
        }
    }

    /// Lista de sesiones recientes mientras se elige con ⌃Q.
    fn switcher(&self, ctx: &egui::Context) {
        const SHOWN: usize = 9;
        let Some(switch) = self.switch.as_ref().filter(|s| s.list || s.since.elapsed() >= PEEK) else { return };
        let row = 28.0;
        egui::Area::new(UiId::new("switcher"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_TOP, vec2(0.0, 70.0))
            .interactable(false)
            .show(ctx, |ui| {
                Frame::popup(ui.style()).inner_margin(8).corner_radius(10).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let first = (switch.index + 1).saturating_sub(SHOWN);
                    for (i, id) in switch.order.iter().enumerate().skip(first).take(SHOWN) {
                        let (rect, _) = ui.allocate_exact_size(vec2(320.0, row), Sense::hover());
                        let Some(s) = self.state.session(*id) else { continue };
                        let selected = i == switch.index;
                        if selected {
                            ui.painter().rect_filled(rect, 6, SELECTED);
                        }
                        let color = theme::SESSION_COLORS[s.color % theme::SESSION_COLORS.len()].1;
                        let dot = rect.left_center() + vec2(12.0, 0.0);
                        session_dot(ui, dot, s, color);
                        let split = rect.left() + rect.width() * 0.65;
                        let title = Rect::from_min_max(pos2(rect.left() + 24.0, rect.top()), pos2(split, rect.bottom()));
                        clipped(ui, title, &s.title(), theme::ui(12.5), if selected { TEXT } else { TEXT_MID });
                        if let Some(group) = self.state.groups.iter().find(|g| Some(g.id) == s.group) {
                            let place = Rect::from_min_max(pos2(split + 8.0, rect.top()), rect.max - vec2(8.0, 0.0));
                            clipped(ui, place, &group.name, theme::ui(11.0), TEXT_DIM);
                        }
                    }
                });
            });
    }

    fn set_font_size(&mut self, size: f32) {
        self.state.font_size = size.clamp(8.0, 32.0);
        self.dirty = true;
    }

    fn step_session(&self, step: isize, actions: &mut Vec<Action>) {
        let order = self.state.visual_order();
        if let Some(i) = order.iter().position(|&s| Some(s) == self.state.active) {
            let next = (i as isize + step).rem_euclid(order.len() as isize) as usize;
            actions.push(Action::Select(order[next]));
        }
    }

    fn step_tab(&self, step: isize, actions: &mut Vec<Action>) {
        if let Some(s) = self.state.current().filter(|s| !s.tabs.is_empty()) {
            let units = s.units();
            let now = s.tabs.get(s.active).and_then(|t| units.iter().position(|u| u.contains(&t.id))).unwrap_or(0);
            let next = (now as isize + step).rem_euclid(units.len() as isize) as usize;
            actions.push(Action::SelectTab(next));
        }
    }

    /// El panel que se ve hacia esa flecha. Sin ninguno, la flecha cambia de
    /// pestaña o de sesión, como siempre.
    fn pane_toward(&self, arrow: Key) -> Option<Id> {
        let id = self.current_tab()?;
        self.state.current()?.split_of(id)?.root.neighbor(id, arrow)
    }

    fn step_pane(&self, step: isize, actions: &mut Vec<Action>) {
        let Some(id) = self.current_tab() else { return };
        let panes = self.unit(id);
        let now = panes.iter().position(|p| *p == id).unwrap_or(0) as isize;
        actions.push(Action::Pane(panes[(now + step).rem_euclid(panes.len() as isize) as usize]));
    }

    // --- Archivos ---

    fn unsaved(&self, what: Close) -> usize {
        match what {
            Close::App => self.editors.iter().filter(|(_, e)| e.lock().unwrap().dirty()).count(),
            _ => 0,
        }
    }

    fn open_file(&mut self, path: &Path, ctx: &egui::Context) {
        if self.editors.iter().any(|(p, _)| p == path) {
            ctx.send_viewport_cmd_to(editor_id(path), ViewportCommand::Focus);
            return;
        }
        match Editor::open(path) {
            Ok(editor) => self.editors.push((path.to_path_buf(), Arc::new(Mutex::new(editor)))),
            Err(_) => files::open_outside(path),
        }
    }

    /// Cada editor es una ventana aparte que se dibuja por su cuenta.
    fn editor_windows(&mut self, ctx: &egui::Context) {
        self.editors.retain(|(_, e)| !e.lock().unwrap().closed);
        let mut quit = false;
        for (path, editor) in &self.editors {
            let title = {
                let mut e = editor.lock().unwrap();
                quit |= std::mem::take(&mut e.quit);
                e.title()
            };
            let builder = ViewportBuilder::default()
                .with_title(title)
                .with_inner_size([760.0, 620.0])
                .with_min_inner_size([360.0, 240.0]);
            let editor = editor.clone();
            let size = self.state.font_size;
            ctx.show_viewport_deferred(editor_id(path), builder, move |ui, _| {
                let mut e = editor.lock().unwrap();
                let before = e.title();
                e.draw(ui, size);
                // La ventana principal cambia el título, cierra o sale.
                if e.closed || e.quit || e.title() != before {
                    ui.ctx().request_repaint_of(ViewportId::ROOT);
                }
            });
        }
        if quit {
            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Focus);
            self.ask_close(Close::App, ctx);
        }
    }

    // --- Buscador ---

    fn search(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(mut palette) = self.palette.take() else { return };
        let mut entries = Vec::new();
        for id in self.state.visual_order() {
            let Some(s) = self.state.session(id) else { continue };
            let color = theme::SESSION_COLORS[s.color % theme::SESSION_COLORS.len()].1;
            let cwd = if s.notes { "Notas".into() } else if s.ssh.is_some() { "ssh".into() } else { short_path(s.tabs.get(s.active).map_or(&s.cwd, |t| &t.cwd)) };
            let group = self.state.groups.iter().find(|g| Some(g.id) == s.group);
            let detail = group.map_or(cwd.clone(), |g| format!("{} · {cwd}", g.name));
            entries.push(Entry { session: id, tab: None, title: s.title(), detail, color, host: None });
            for (i, tab) in s.tabs.iter().enumerate() {
                let title = self.tab_label(tab.id);
                entries.push(Entry { session: id, tab: Some(i), title, detail: s.title(), color, host: None });
            }
        }
        for h in self.hosts.iter().filter(|h| self.host_session(&h.alias).is_none()) {
            let detail = format!("ssh · {}", h.about);
            entries.push(Entry { session: 0, tab: None, title: h.alias.clone(), detail, color: TEXT_DIM, host: Some(h.alias.clone()) });
        }
        let find = |words: &[&str]| {
            let mut hits = Vec::new();
            for id in self.state.visual_order() {
                let Some(s) = self.state.session(id).filter(|s| s.notes) else { continue };
                let color = theme::SESSION_COLORS[s.color % theme::SESSION_COLORS.len()].1;
                for (tab, t) in s.tabs.iter().enumerate() {
                    let found = self.notes.get(&t.id).map(|n| n.find(words)).unwrap_or_default();
                    let detail = format!("{} · {}", self.tab_label(t.id), s.title());
                    // El título ya sale como nombre de la pestaña, si no tiene otro.
                    let found = found.into_iter().filter(|f| !f.title || t.name.is_some());
                    hits.extend(found.map(|found| Hit { session: id, tab, found, detail: detail.clone(), color }));
                }
            }
            hits
        };
        match palette.show(ctx, &entries, find) {
            Outcome::Open => self.palette = Some(palette),
            Outcome::Close => ctx.request_repaint(),
            Outcome::Connect(alias) => actions.push(Action::Connect(alias)),
            Outcome::Pick(session, tab, place) => {
                let id = tab.and_then(|t| Some(self.state.session(session)?.tabs.get(t)?.id));
                if let (Some(place), Some(note)) = (place, id.and_then(|id| self.notes.get_mut(&id))) {
                    note.reveal(place);
                }
                actions.push(Action::Select(session));
                actions.extend(id.map(Action::Pane));
            },
        }
    }

    // --- Barra lateral ---

    fn sidebar(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let (bar, response) = ui.allocate_exact_size(vec2(ui.available_width(), BAR), Sense::click_and_drag());
        drag_window(ui, &response);
        let toggle = Rect::from_center_size(pos2(bar.right() - 20.0, bar.top() + LIGHTS_Y), vec2(BUTTON, BUTTON));
        if icon_button(ui, toggle, "sidebar", "Ocultar barra lateral (⌘B)", sidebar_icon) {
            actions.push(Action::ToggleSidebar);
        }

        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEAD), Sense::hover());
        let title = pos2(head.left() + 16.0, head.center().y);
        ui.painter().text(title, Align2::LEFT_CENTER, "Sesiones", theme::ui(11.0), TEXT_DIM);
        let plus = Rect::from_center_size(pos2(head.right() - 20.0, head.center().y), vec2(BUTTON, BUTTON));
        if icon_button(ui, plus, "new-session", "Nueva sesión (⌘N)", plus_icon) {
            actions.push(Action::NewSession(None));
        }
        let folder = plus.translate(vec2(-24.0, 0.0));
        if icon_button(ui, folder, "open-folder", "Abrir carpeta como sesión (⌘O)", folder_icon) {
            actions.push(Action::OpenFolder);
        }
        let note = folder.translate(vec2(-24.0, 0.0));
        if icon_button(ui, note, "new-notes", "Nueva sesión de notas (⇧⌘N)", note_icon) {
            actions.push(Action::NewNotes(None));
        }
        // Con la barra muy angosta taparía el título; queda el clic derecho.
        let all = note.translate(vec2(-24.0, 0.0));
        if !self.state.groups.is_empty() && all.left() > head.left() + 70.0 {
            let close = self.state.groups.iter().any(|g| !g.collapsed);
            let (tip, icon): (_, fn(&Ui, Pos2, Stroke)) = if close {
                ("Cerrar todos los grupos", collapse_icon)
            } else {
                ("Abrir todos los grupos", expand_icon)
            };
            if icon_button(ui, all, "all-groups", tip, icon) {
                actions.push(Action::CollapseGroups(close));
            }
        }

        self.update_row(ui);
        self.server_list(ui, actions);
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = ROW_STEP - ROW;
            let top = self.state.top();
            for (i, &id) in top.iter().enumerate() {
                if i > 0 && self.state.is_pinned(top[i - 1]) && !self.state.is_pinned(id) {
                    // Separa lo fijado del resto.
                    let (gap, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
                    let line = Stroke::new(1.0, SELECTED);
                    ui.painter().hline(gap.shrink2(vec2(16.0, 0.0)).x_range(), gap.center().y, line);
                }
                let Some(group) = self.state.groups.iter().find(|g| g.id == id) else {
                    self.session_row(ui, id, 0.0, actions);
                    continue;
                };
                let collapsed = group.collapsed;
                self.group_row(ui, id, actions);
                if !collapsed {
                    for member in self.state.members(id).collect::<Vec<_>>() {
                        self.session_row(ui, member, 12.0, actions);
                    }
                }
            }
            // Zona vacía: soltar aquí lleva al final, fuera de cualquier grupo.
            let size = vec2(ui.available_width(), ui.available_height().max(ROW * 2.0));
            let (rect, rest) = ui.allocate_exact_size(size, Sense::click());
            if let Some(item) = rest.dnd_release_payload::<Item>()
                && !matches!(*item, Item::Tab(_))
            {
                actions.push(Action::Drop(*item, Spot::End));
            }
            if matches!(rest.dnd_hover_payload::<Item>().as_deref(), Some(Item::Session(_) | Item::Group(_))) {
                let line = Stroke::new(2.0, ACCENT);
                ui.painter().hline(rect.shrink2(vec2(10.0, 0.0)).x_range(), rect.top() + 1.0, line);
            }
            if rest.double_clicked() {
                actions.push(Action::NewSession(None));
            }
        });
    }

    /// Pie de la barra: qué servidores hay, en qué puerto y dónde.
    /// Aviso de que hay una versión lista, al pie de la barra.
    fn update_row(&mut self, ui: &mut Ui) {
        let Some(version) = self.updates.ready() else { return };
        Panel::bottom("update").frame(Frame::NONE.fill(CHROME)).show_separator_line(false).exact_size(36.0).show(ui, |ui| {
            let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click());
            let row = rect.shrink2(vec2(8.0, 4.0));
            ui.painter().rect_filled(row, 6, if response.hovered() { SELECTED } else { HOVER });
            ui.painter().circle_filled(pos2(row.left() + 12.0, row.center().y), 3.0, ACCENT);
            let label = Rect::from_min_max(pos2(row.left() + 23.0, row.top()), row.max - vec2(8.0, 0.0));
            clipped(ui, label, &format!("lpac {version} está lista"), theme::ui(11.5), TEXT_MID);
            if response.on_hover_text("Se instala al cerrar la app. Clic para reiniciar ahora.").clicked() {
                self.updates.open = true;
            }
        });
    }

    fn server_list(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let list = self.servers.list();
        let idle = self.servers.idle();
        if list.is_empty() && idle.is_empty() && self.hosts.is_empty() {
            return;
        }
        let rows = if self.state.servers_collapsed { 0 } else { (list.len() + idle.len()).min(SERVERS) + self.hosts.len().min(4) };
        let height = 1.0 + HEAD + 4.0 + rows as f32 * SERVER + 6.0;
        Panel::bottom("servers")
            .frame(Frame::NONE.fill(CHROME))
            .show_separator_line(false)
            .exact_size(height)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                ui.painter().hline(line.shrink2(vec2(16.0, 0.0)).x_range(), line.center().y, Stroke::new(1.0, SELECTED));
                ui.add_space(4.0);
                let (head, response) = ui.allocate_exact_size(vec2(ui.available_width(), HEAD), Sense::click());
                let ink = if response.hovered() { TEXT_MID } else { TEXT_DIM };
                chevron_icon(ui, pos2(head.left() + 20.0, head.center().y), self.state.servers_collapsed);
                let title = pos2(head.left() + 32.0, head.center().y);
                ui.painter().text(title, Align2::LEFT_CENTER, "Servidores", theme::ui(11.0), ink);
                let count = pos2(head.right() - 18.0, head.center().y);
                ui.painter().text(count, Align2::RIGHT_CENTER, list.len().to_string(), theme::ui(10.5), TEXT_DIM);
                if response.clicked() {
                    actions.push(Action::ToggleServers);
                }
                if !self.state.servers_collapsed {
                    ScrollArea::vertical().id_salt("servers").auto_shrink(false).show(ui, |ui| {
                        for server in &list {
                            self.server_row(ui, server, actions);
                        }
                        for project in &idle {
                            self.project_row(ui, project, actions);
                        }
                        for host in &self.hosts {
                            self.host_row(ui, host, actions);
                        }
                    });
                }
            });
    }

    fn host_session(&self, alias: &str) -> Option<&Session> {
        self.state.sessions.iter().find(|s| s.ssh.as_deref() == Some(alias))
    }

    /// Pestaña de la sesión de un servidor que está conectada.
    fn connected(&self, session: &Session) -> Option<Id> {
        let busy = |t: &Id| self.consoles.get(t).is_some_and(|c| c.terminal.is_busy());
        session.tabs.iter().map(|t| t.id).find(busy)
    }

    /// Va a la sesión de un servidor, o la crea. Si la conexión se cerró, vuelve a entrar.
    fn connect(&mut self, alias: &str, ctx: &egui::Context) {
        if !ssh::valid(alias) {
            return;
        }
        let command = ssh::command(alias);
        self.dirty = true;
        let Some(session) = self.host_session(alias).cloned() else {
            let id = self.state.add_session(dirs::home_dir().unwrap_or_else(|| "/".into()), None);
            if let Some(s) = self.state.session_mut(id) {
                s.name = Some(alias.to_owned());
                s.ssh = Some(alias.to_owned());
                self.commands.insert(s.tabs[0].id, command);
            }
            return;
        };
        if let Some(tab) = self.connected(&session) {
            return self.open_tab(tab, ctx);
        }
        self.apply(Action::Select(session.id), ctx);
        let Some(tab) = session.tabs.get(session.active) else { return self.apply(Action::NewTab, ctx) };
        match self.consoles.get(&tab.id) {
            Some(c) => c.terminal.write(format!("\x15{command}\r")),
            // Al reabrir la app aún no se ha lanzado: respeta lo que tenía.
            None if tab.run.is_none() => drop(self.commands.insert(tab.id, command)),
            None => {},
        }
    }

    /// Servidor guardado: un clic entra.
    fn host_row(&self, ui: &mut Ui, host: &Host, actions: &mut Vec<Action>) {
        let session = self.host_session(&host.alias);
        let on = session.is_some_and(|s| self.connected(s).is_some());
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), SERVER), Sense::click());
        let row = rect.shrink2(vec2(8.0, 0.5));
        if response.hovered() {
            ui.painter().rect_filled(row, 6, HOVER);
        }
        let color = session.map_or(TEXT_DIM, |s| theme::SESSION_COLORS[s.color % theme::SESSION_COLORS.len()].1);
        let dot = Rect::from_center_size(pos2(row.left() + 12.0, row.center().y), vec2(6.0, 6.0));
        if on {
            ui.painter().rect_filled(dot, 2, color);
        } else {
            let stroke = Stroke::new(1.0, color.gamma_multiply(0.6));
            ui.painter().rect_stroke(dot, 2, stroke, egui::StrokeKind::Middle);
        }
        let tag = pos2(row.right() - 10.0, row.center().y);
        let tag = ui.painter().text(tag, Align2::RIGHT_CENTER, "ssh", theme::ui(10.5), TEXT_DIM);
        let label = Rect::from_min_max(pos2(row.left() + 23.0, row.top()), pos2(tag.left() - 6.0, row.bottom()));
        clipped(ui, label, &host.alias, theme::ui(11.5), if on { TEXT_MID } else { TEXT_DIM });
        let state = if on { "Conectado: clic para ir" } else { "Clic para conectar" };
        if response.on_hover_text(format!("{state}\n{}", host.about)).clicked() {
            actions.push(Action::Connect(host.alias.clone()));
        }
    }

    /// Sesión donde está abierto un proyecto; si hay varias, la que se está viendo.
    fn project_session(&self, dir: &Path) -> Option<&Session> {
        let has = |s: &&Session, ok: &dyn Fn(&Path) -> bool| {
            !s.notes && (s.tabs.iter().any(|t| ok(&t.cwd)) || ok(&s.cwd))
        };
        let within = |cwd: &Path| cwd.starts_with(dir);
        let sessions = &self.state.sessions;
        self.state.current().filter(|s| has(s, &within))
            .or_else(|| sessions.iter().find(|s| has(s, &|cwd| cwd == dir)))
            .or_else(|| sessions.iter().find(|s| has(s, &within)))
    }

    /// Levanta un proyecto en una pestaña de su sesión, sin cambiar lo que se ve.
    fn start_server(&mut self, project: Project, ctx: &egui::Context) {
        let Project { dir, command, .. } = project;
        let session = match self.project_session(&dir).map(|s| s.id) {
            Some(id) => id,
            None => self.state.add_session(dir.clone(), None),
        };
        // La pestaña de la vez anterior sirve de nuevo.
        let old = self.state.session(session).and_then(|s| {
            s.tabs.iter().find(|t| t.name.as_deref() == Some(SERVER_TAB) && t.cwd == dir).map(|t| t.id)
        });
        let Some(tab) = old.or_else(|| self.state.add_back_tab(session, dir.clone(), SERVER_TAB)) else { return };
        self.dirty = true;
        match self.consoles.get(&tab) {
            Some(c) if c.terminal.is_busy() => self.open_tab(tab, ctx),
            // ⌃U borra lo que hubiera a medio escribir.
            Some(c) => c.terminal.write(format!("\x15{command}\r")),
            None => {
                self.failed.remove(&tab);
                self.commands.insert(tab, command);
                let size = self.consoles.values().next().map_or((120, 32), |c| c.terminal.dimensions());
                self.launch(tab, size, ctx);
            },
        }
        self.starts.retain(|s| s.dir != dir);
        self.starts.push(Start { dir, tab, since: Instant::now(), quiet: None });
        ctx.request_repaint();
    }

    /// Sigue los servidores que se están levantando hasta que abren su puerto.
    fn watch_starts(&mut self, ctx: &egui::Context) {
        let mut dirs: Vec<PathBuf> = vec![];
        for s in self.state.sessions.iter().filter(|s| !s.notes) {
            for cwd in s.tabs.iter().map(|t| &t.cwd).chain([&s.cwd]) {
                if !dirs.contains(cwd) {
                    dirs.push(cwd.clone());
                }
            }
        }
        self.servers.set_dirs(dirs);
        // Un programa que arranca o termina puede ser un servidor.
        let running = self.state.sessions.iter().flat_map(|s| &s.tabs).filter_map(|t| Some((t.id, t.run.clone()?)));
        let running: Vec<_> = running.collect();
        if running != self.running {
            self.running = running;
            self.servers.hurry(Duration::from_secs(20));
        }
        if self.starts.is_empty() {
            return;
        }
        let list = self.servers.list();
        let mut starts = std::mem::take(&mut self.starts);
        starts.retain(|start| {
            self.state.sessions.iter().any(|s| s.tabs.iter().any(|t| t.id == start.tab))
                && !list.iter().any(|s| s.cwd.starts_with(&start.dir))
        });
        for start in &mut starts {
            let busy = self.consoles.get(&start.tab).is_some_and(|c| c.terminal.is_busy());
            start.quiet = if busy { None } else { start.quiet.or(Some(Instant::now())) };
        }
        self.starts = starts;
        let mut waiting = self.starts.iter().filter(|s| !s.failed()).peekable();
        let any = waiting.peek().is_some();
        // Algunos `dev` nunca abren un puerto: no hay que apurarse para siempre.
        let recent = waiting.any(|s| s.since.elapsed() < Duration::from_secs(90));
        if recent {
            self.servers.hurry(Duration::from_secs(3));
        }
        if any {
            ctx.request_repaint_after(Duration::from_millis(if recent { 500 } else { 5000 }));
        }
    }

    /// Proyecto apagado, con su botón para levantarlo.
    fn project_row(&self, ui: &mut Ui, project: &Project, actions: &mut Vec<Action>) {
        let start = self.starts.iter().find(|s| s.dir == project.dir);
        let failed = start.is_some_and(Start::failed);
        let starting = start.is_some() && !failed;
        let session = self.project_session(&project.dir);
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), SERVER), Sense::click());
        let row = rect.shrink2(vec2(8.0, 0.5));
        if ui.rect_contains_pointer(rect) {
            ui.painter().rect_filled(row, 6, HOVER);
        }
        // El cuadro de su sesión, vacío mientras está apagado.
        let color = session.map_or(TEXT_DIM, |s| theme::SESSION_COLORS[s.color % theme::SESSION_COLORS.len()].1);
        let dot = Rect::from_center_size(pos2(row.left() + 12.0, row.center().y), vec2(6.0, 6.0));
        ui.painter().rect_stroke(dot, 2, Stroke::new(1.0, color.gamma_multiply(0.6)), egui::StrokeKind::Middle);
        let end = row.right() - if starting { 8.0 } else { 28.0 };
        let label = Rect::from_min_max(pos2(row.left() + 23.0, row.top()), pos2(end, row.bottom()));
        let (text, ink) = match start {
            Some(_) if failed => (format!("{} · no arrancó", project.name), theme::SESSION_COLORS[5].1),
            Some(_) => (format!("{} · iniciando…", project.name), TEXT_MID),
            None => (project.name.clone(), TEXT_DIM),
        };
        clipped(ui, label, &text, theme::ui(11.5), ink);
        if !starting {
            let button = Rect::from_center_size(pos2(row.right() - 14.0, row.center().y), vec2(18.0, 18.0));
            if icon_button(ui, button, ("start", &project.dir), "Iniciar", play_icon) {
                actions.push(Action::StartServer(project.clone()));
            }
        }
        let state = if failed { "No arrancó: clic para ver el error" } else if starting { "Iniciando" } else { "Apagado" };
        let response = response.on_hover_text(format!("{state}\n{}\n{}", short_path(&project.dir), project.command));
        let place = start.map(|s| s.tab).or_else(|| session.and_then(|s| Some(s.tabs.get(s.active)?.id)));
        if response.clicked()
            && let Some(tab) = place
        {
            actions.push(Action::GoToTab(tab));
        }
        response.context_menu(|ui| {
            if !starting && ui.button("Iniciar").clicked() {
                actions.push(Action::StartServer(project.clone()));
            }
            if let Some(tab) = place
                && ui.button("Ir a su consola").clicked()
            {
                actions.push(Action::GoToTab(tab));
            }
        });
    }

    fn server(&self, pid: i32, port: u16) -> Option<Server> {
        self.servers.list().into_iter().find(|s| s.pid() == pid && s.port == port)
    }

    fn stop_server(&self, pid: i32, port: u16, ctx: &egui::Context) {
        let Some(server) = self.server(pid, port) else { return };
        let console = self.server_tab(&server).and_then(|t| self.consoles.get(&t));
        self.servers.stop(&server, console.and_then(|c| c.terminal.foreground_group(pid)), ctx);
    }

    /// Consola de la app desde la que se levantó un servidor.
    fn server_tab(&self, server: &Server) -> Option<Id> {
        self.consoles.iter().find(|(_, c)| server.family.contains(&c.terminal.shell_pid())).map(|(id, _)| *id)
    }

    fn server_row(&self, ui: &mut Ui, server: &Server, actions: &mut Vec<Action>) {
        let tab = self.server_tab(server);
        let session = tab.and_then(|t| self.state.sessions.iter().find(|s| s.tabs.iter().any(|x| x.id == t)));
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), SERVER), Sense::click());
        let row = rect.shrink2(vec2(8.0, 0.5));
        let stopping = self.servers.is_stopping(server);
        let hovered = ui.rect_contains_pointer(rect);
        if hovered {
            ui.painter().rect_filled(row, 6, HOVER);
        }
        // El color de su sesión; un aro si se levantó fuera de la app.
        let dot = pos2(row.left() + 12.0, row.center().y);
        match session {
            Some(s) => {
                let color = theme::SESSION_COLORS[s.color % theme::SESSION_COLORS.len()].1;
                ui.painter().rect_filled(Rect::from_center_size(dot, vec2(7.0, 7.0)), 2, color);
            },
            None => {
                ui.painter().circle_stroke(dot, 3.0, Stroke::new(1.0, TEXT_DIM));
            },
        }
        let port = pos2(row.left() + 23.0, row.center().y);
        let port = ui.painter().text(port, Align2::LEFT_CENTER, server.port.to_string(), theme::mono(11.0, false, false), if stopping { TEXT_DIM } else { TEXT });
        let end = row.right() - if hovered && !stopping { 48.0 } else { 8.0 };
        let label = Rect::from_min_max(pos2(port.right() + 9.0, row.top()), pos2(end, row.bottom()));
        let (name, ink) = if stopping { ("Deteniendo…", TEXT_DIM) } else { (server.project.as_str(), TEXT_MID) };
        clipped(ui, label, name, theme::ui(11.5), ink);

        // Va después de la fila, para quedar encima y recibir su propio clic.
        if hovered && !stopping {
            let button = Rect::from_center_size(pos2(row.right() - 14.0, row.center().y), vec2(18.0, 18.0));
            let stop = button.translate(vec2(-20.0, 0.0));
            if icon_button(ui, stop, ("stop", server.port, server.pid()), "Detener", stop_icon) {
                actions.push(Action::AskStop(server.pid(), server.port));
            }
            if icon_button(ui, button, ("browse", server.port, server.pid()), "Abrir en el navegador", browse_icon) {
                servers::open_browser(server.port);
            }
        }
        let origin = match (session, tab) {
            (Some(s), Some(t)) => format!("{} › {}", s.title(), self.tab_label(t)),
            _ => "Fuera de lpac".to_owned(),
        };
        let tip = format!("localhost:{} · {}\n{}\n{origin}", server.port, server.program, short_path(&server.cwd));
        let response = response.on_hover_text(tip);
        if response.clicked() {
            match tab {
                Some(tab) => actions.push(Action::GoToTab(tab)),
                None => servers::open_browser(server.port),
            }
        }
        response.context_menu(|ui| {
            if let Some(tab) = tab
                && ui.button("Ir a su consola").clicked()
            {
                actions.push(Action::GoToTab(tab));
            }
            if ui.button("Abrir en el navegador").clicked() {
                servers::open_browser(server.port);
            }
            if ui.button("Copiar dirección").clicked() {
                ui.ctx().copy_text(format!("http://localhost:{}", server.port));
            }
            if ui.button("Abrir su carpeta como sesión").clicked() {
                actions.push(Action::NewSessionAt(server.cwd.clone()));
            }
            ui.separator();
            if ui.button("Detener").clicked() {
                actions.push(Action::AskStop(server.pid(), server.port));
            }
        });
    }

    fn group_row(&mut self, ui: &mut Ui, id: Id, actions: &mut Vec<Action>) {
        let Some(group) = self.state.groups.iter().find(|g| g.id == id).cloned() else { return };
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click_and_drag());
        let row = rect.shrink2(vec2(8.0, 1.0));
        if response.hovered() {
            ui.painter().rect_filled(row, 6, HOVER);
        }
        chevron_icon(ui, pos2(row.left() + 12.0, row.center().y), group.collapsed);
        // Cerrado, el grupo resume lo que pasa en sus sesiones.
        let members: Vec<Id> = self.state.members(id).collect();
        let tabs: Vec<Id> = members.iter().filter(|_| group.collapsed).flat_map(|&m| self.session_tabs(m)).collect();
        let end = self.marks(ui, row, id, &tabs, members.len());
        let label = Rect::from_min_max(row.min + vec2(24.0, 0.0), pos2(end, row.bottom()));
        if self.renaming(ui, Item::Group(id), label) {
            return;
        }
        clipped(ui, label, &group.name, theme::ui_medium(11.5), TEXT_MID);
        self.drag_and_drop(ui, &response, Item::Group(id), row, actions);
        if response.double_clicked() {
            actions.push(Action::Rename(Item::Group(id)));
        } else if response.clicked() {
            actions.push(Action::ToggleGroup(id));
        }
        response.context_menu(|ui| {
            if ui.button("Renombrar").clicked() {
                actions.push(Action::Rename(Item::Group(id)));
            }
            self.pin_button(ui, id, actions);
            if ui.button("Nueva sesión aquí").clicked() {
                actions.push(Action::NewSession(Some(id)));
            }
            if ui.button("Nuevas notas aquí").clicked() {
                actions.push(Action::NewNotes(Some(id)));
            }
            ui.separator();
            if ui.button("Abrir todos los grupos").clicked() {
                actions.push(Action::CollapseGroups(false));
            }
            if ui.button("Cerrar todos los grupos").clicked() {
                actions.push(Action::CollapseGroups(true));
            }
            ui.separator();
            if ui.button("Desagrupar").clicked() {
                actions.push(Action::RemoveGroup(id));
            }
        });
    }

    fn session_row(&mut self, ui: &mut Ui, id: Id, indent: f32, actions: &mut Vec<Action>) {
        let Some(session) = self.state.session(id).cloned() else { return };
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click_and_drag());
        let row = rect.shrink2(vec2(8.0, 1.0));
        let selected = self.state.active == Some(id);
        if selected || response.hovered() {
            ui.painter().rect_filled(row, 6, if selected { SELECTED } else { HOVER });
        }
        let color = theme::SESSION_COLORS[session.color % theme::SESSION_COLORS.len()].1;
        let left = row.left() + indent;
        let dot = Rect::from_center_size(pos2(left + 12.0, row.center().y), vec2(7.0, 7.0));
        // Con ⌃ sostenido, el número que lleva a cada sesión.
        let number = self
            .control
            .filter(|c| c.elapsed() >= HINTS && self.switch.is_none())
            .and_then(|_| self.state.visible_order().iter().take(9).position(|s| *s == id));
        if let Some(n) = number {
            let font = theme::mono(12.0, true, false);
            ui.painter().text(dot.center(), Align2::CENTER_CENTER, (n + 1).to_string(), font, color);
        } else if session.notes {
            for (y, width) in [(-3.0, 8.0), (0.0, 8.0), (3.0, 5.0)] {
                let x = dot.center().x - 4.0;
                ui.painter().hline(x..=x + width, dot.center().y + y, Stroke::new(1.4, color));
            }
        } else {
            session_dot(ui, dot.center(), &session, color);
        }

        let count = if session.tabs.len() > 1 { session.tabs.len() } else { 0 };
        let mut end = self.marks(ui, row, id, &self.session_tabs(id), count);
        if session.ssh.is_some() {
            let tag = pos2(end - 2.0, row.center().y);
            end = ui.painter().text(tag, Align2::RIGHT_CENTER, "ssh", theme::ui(10.5), TEXT_DIM).left() - 6.0;
        }
        let label = Rect::from_min_max(pos2(left + 23.0, row.top()), pos2(end, row.bottom()));
        if self.renaming(ui, Item::Session(id), label) {
            return;
        }
        let ink = if selected { TEXT } else { TEXT_MID };
        clipped(ui, label, &session.title(), theme::ui(12.0), ink);

        self.drag_and_drop(ui, &response, Item::Session(id), row, actions);
        if response.double_clicked() {
            actions.push(Action::Rename(Item::Session(id)));
        } else if response.clicked() {
            actions.push(Action::Select(id));
        }
        response.context_menu(|ui| {
            if ui.button("Renombrar").clicked() {
                actions.push(Action::Rename(Item::Session(id)));
            }
            self.pin_button(ui, id, actions);
            ui.menu_button("Mover a grupo", |ui| {
                for g in self.state.groups.iter().filter(|g| Some(g.id) != session.group) {
                    if ui.button(&g.name).clicked() {
                        actions.push(Action::ToGroup(id, Some(g.id)));
                    }
                }
                if session.group.is_some() && ui.button("Sin grupo").clicked() {
                    actions.push(Action::ToGroup(id, None));
                }
                if ui.button("Grupo nuevo…").clicked() {
                    actions.push(Action::ToNewGroup(id));
                }
            });
            ui.menu_button("Color", |ui| {
                for (i, (name, color)) in theme::SESSION_COLORS.iter().enumerate() {
                    if ui.button(egui::RichText::new(*name).color(*color)).clicked() {
                        actions.push(Action::Color(id, i));
                    }
                }
            });
            if session.notes {
                let full = self.exported(Item::Session(id)).is_some();
                if ui.add_enabled(full, egui::Button::new("Exportar todas en un .txt…")).clicked() {
                    actions.push(Action::Export(Item::Session(id)));
                }
                if ui.button("Abrir notas cerradas").clicked() {
                    actions.push(Action::ClosedNotes);
                }
            }
            ui.separator();
            if ui.button("Cerrar sesión").clicked() {
                actions.push(Action::AskCloseSession(id));
            }
        });
    }

    fn pin_button(&self, ui: &mut Ui, id: Id, actions: &mut Vec<Action>) {
        if ui.button(if self.state.is_pinned(id) { "Desfijar" } else { "Fijar arriba" }).clicked() {
            actions.push(Action::TogglePin(id));
        }
    }

    /// Señales a la derecha de una fila: fijada, agente, campana y, si no pasa
    /// nada, el número. Devuelve hasta dónde puede llegar el nombre.
    fn marks(&self, ui: &Ui, row: Rect, id: Id, tabs: &[Id], count: usize) -> f32 {
        let mut at = pos2(row.right() - 13.0, row.center().y);
        if self.state.is_pinned(id) {
            pin_icon(ui, at, Stroke::new(1.1, TEXT_DIM));
            at.x -= 15.0;
        }
        let agent = self.agent(tabs);
        if let Some(agent) = agent {
            agent_icon(ui, at, agent, ("agent", id));
            at.x -= 15.0;
        }
        if tabs.iter().any(|t| self.alerts.contains(t)) {
            ui.painter().circle_filled(at, 3.5, ACCENT);
            at.x -= 15.0;
        } else if agent.is_none() && count > 0 {
            let right = at + vec2(3.0, 0.0);
            let text = ui.painter().text(right, Align2::RIGHT_CENTER, count.to_string(), theme::ui(10.5), TEXT_DIM);
            at.x = text.left() - 10.0;
        }
        at.x + 5.0
    }

    fn drag_and_drop(&self, ui: &Ui, response: &Response, item: Item, row: Rect, actions: &mut Vec<Action>) {
        response.dnd_set_drag_payload(item);
        // Al soltar se consume la carga, para que solo una fila la reciba.
        let released = response.dnd_release_payload::<Item>();
        let dropped = released.is_some();
        let Some(from) = released.or_else(|| response.dnd_hover_payload::<Item>()) else { return };
        let Some(pointer) = ui.input(|i| i.pointer.latest_pos()) else { return };
        let Some((spot, mark)) = self.drop_spot(*from, item, row, pointer.y) else { return };
        if dropped {
            actions.push(Action::Drop(*from, spot));
        } else if let Some(y) = mark {
            ui.painter().hline(row.x_range(), y, Stroke::new(2.0, ACCENT));
        } else {
            ui.painter().rect_stroke(row, 6, Stroke::new(1.5, ACCENT), egui::StrokeKind::Inside);
        }
    }

    /// Dónde caería `from` sobre la fila `on`, y la altura de la línea que lo
    /// indica (sin línea: se resalta la fila).
    fn drop_spot(&self, from: Item, on: Item, row: Rect, y: f32) -> Option<(Spot, Option<f32>)> {
        let edge = |after| if after { row.bottom() + 1.0 } else { row.top() - 1.0 };
        let after = y > row.center().y;
        match (from, on) {
            (Item::Session(a), Item::Session(b)) if a != b => Some((Spot::Beside(b, after), Some(edge(after)))),
            // El borde del grupo es "junto a"; el centro, "dentro".
            (Item::Session(_), Item::Group(g)) => {
                let open = self.state.groups.iter().any(|x| x.id == g && !x.collapsed) && self.state.members(g).count() > 0;
                let margin = row.height() * 0.3;
                if y < row.top() + margin {
                    Some((Spot::Top(g, false), Some(edge(false))))
                } else if !open && y > row.bottom() - margin {
                    Some((Spot::Top(g, true), Some(edge(true))))
                } else {
                    Some((Spot::Into(g), None))
                }
            },
            // Un grupo se coloca respecto al bloque completo de otro.
            (Item::Group(a), Item::Session(_) | Item::Group(_)) => {
                let (target, index) = match on {
                    Item::Session(s) => match self.state.home(s) {
                        Some(g) => (g, 1 + self.state.members(g).position(|m| m == s)?),
                        None => return Some((Spot::Top(s, after), Some(edge(after)))),
                    },
                    Item::Group(g) => (g, 0),
                    Item::Tab(_) => return None,
                };
                if target == a {
                    return None;
                }
                let collapsed = self.state.groups.iter().any(|g| g.id == target && g.collapsed);
                let below = if collapsed { 0 } else { self.state.members(target).count() - index };
                let top = row.top() - index as f32 * ROW_STEP;
                let bottom = row.bottom() + below as f32 * ROW_STEP;
                let after = y > (top + bottom) / 2.0;
                Some((Spot::Top(target, after), Some(if after { bottom + 1.0 } else { top - 1.0 })))
            },
            _ => None,
        }
    }

    /// Si `item` se está renombrando dibuja el campo de texto y devuelve `true`.
    fn renaming(&mut self, ui: &mut Ui, item: Item, rect: Rect) -> bool {
        let Some(rename) = self.rename.as_mut().filter(|r| r.item == item) else { return false };
        let id = UiId::new("rename");
        let field = Rect::from_center_size(rect.center(), vec2(rect.width(), 19.0));
        ui.painter().rect_filled(field.expand2(vec2(4.0, 0.0)), 4, CHROME);
        ui.painter().rect_stroke(field.expand2(vec2(4.0, 0.0)), 4, Stroke::new(1.0, ACCENT), egui::StrokeKind::Inside);
        let edit = TextEdit::singleline(&mut rename.text)
            .id(id)
            .font(theme::ui(12.0))
            .frame(Frame::NONE)
            .margin(Margin::symmetric(0, 2))
            .desired_width(field.width());
        let mut child = ui.new_child(UiBuilder::new().max_rect(field));
        let output = edit.show(&mut child);
        if !rename.started {
            rename.started = true;
            output.response.request_focus();
            let end = rename.text.chars().count();
            let mut state = output.state;
            let range = egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(end),
            );
            state.cursor.set_char_range(Some(range));
            state.store(ui.ctx(), id);
        } else if ui.input(|i| i.key_pressed(Key::Escape)) {
            self.rename = None;
        } else if output.response.lost_focus() {
            let rename = self.rename.take().unwrap();
            self.finish_rename(rename);
        }
        true
    }

    // --- Pestañas ---

    fn tab_bar(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let bar = ui.max_rect();
        let response = ui.interact(bar, ui.id().with("bar"), Sense::click_and_drag());
        drag_window(ui, &response);

        let mut x = bar.left() + 10.0;
        if !self.state.sidebar {
            let full = ui.input(|i| i.viewport().fullscreen.unwrap_or(false));
            x = bar.left() + if full { 10.0 } else { LIGHTS };
            let rect = Rect::from_center_size(pos2(x + 13.0, bar.top() + LIGHTS_Y), vec2(BUTTON, BUTTON));
            if icon_button(ui, rect, "sidebar", "Mostrar barra lateral (⌘B)", sidebar_icon) {
                actions.push(Action::ToggleSidebar);
            }
            x += 36.0;
        }
        let button = Rect::from_center_size(pos2(bar.right() - 18.0, bar.center().y), vec2(BUTTON, BUTTON));
        if icon_button(ui, button, "files", "Archivos (⇧⌘B)", files_icon) {
            actions.push(Action::ToggleFiles);
        }
        let Some(session) = self.state.current().cloned() else { return };

        let room = button.left() - x - 40.0;
        let units = session.units();
        let width = (room / units.len().max(1) as f32).clamp(40.0, 150.0);
        let top = bar.top() + 5.0;
        let dragging = matches!(egui::DragAndDrop::payload::<Item>(ui.ctx()).as_deref(), Some(Item::Tab(_)));
        let current = session.tabs.get(session.active).map(|t| t.id);
        #[cfg(target_os = "macos")]
        {
            let tabs = Rect::from_min_max(pos2(x, top), pos2(x + width * units.len() as f32, bar.bottom()));
            crate::menu::hold_window(dragging || ui.rect_contains_pointer(tabs));
        }
        for (i, unit) in units.iter().enumerate() {
            let (first, name) = (unit[0], self.namesake(unit[0]));
            let split = session.split_of(first);
            let alert = unit.iter().any(|t| self.alerts.contains(t));
            let rect = Rect::from_min_max(pos2(x, top), pos2(x + width, bar.bottom()));
            x += width;
            let response = ui.interact(rect, ui.id().with(("tab", first)), Sense::click_and_drag());
            let active = current.is_some_and(|c| unit.contains(&c));
            let hovered = ui.rect_contains_pointer(rect);
            let corners = CornerRadius { nw: 7, ne: 7, sw: 0, se: 0 };
            if active || hovered {
                ui.painter().rect_filled(rect, corners, if active { SURFACE } else { HOVER });
            }
            let closable = width > 80.0 && (active || hovered);
            let pad = if closable || alert { 28.0 } else { 12.0 };
            let mut label = Rect::from_min_max(rect.min + vec2(12.0, 0.0), rect.max - vec2(pad, 0.0));
            if let Some(agent) = self.agent(unit) {
                agent_icon(ui, label.left_center() + vec2(4.0, 0.0), agent, ("agent-tab", first));
                label.min.x += 15.0;
            }
            if let Some(split) = split {
                let ink = if split.zoom { ACCENT } else { TEXT_DIM };
                split_icon(ui, label.left_center() + vec2(5.0, 0.0), Stroke::new(1.1, ink));
                label.min.x += 17.0;
            }
            if self.renaming(ui, Item::Tab(name), label) {
                continue;
            }
            let ink = if active { TEXT } else { TEXT_MID };
            clipped(ui, label, &self.tab_label(name), theme::ui(11.5), ink);

            let corner = pos2(rect.right() - 16.0, rect.center().y);
            if closable {
                let area = Rect::from_center_size(corner, vec2(18.0, 18.0));
                if icon_button(ui, area, ("close", first), if split.is_some() { "Cerrar todos los paneles" } else { "Cerrar (⌘W)" }, cross_icon) {
                    actions.push(Action::AskCloseUnit(first));
                }
            } else if alert {
                ui.painter().circle_filled(corner, 3.5, ACCENT);
            }

            response.dnd_set_drag_payload(Item::Tab(first));
            let after = ui.input(|i| i.pointer.latest_pos()).is_some_and(|p| p.x > rect.center().x);
            if dragging && response.dnd_hover_payload::<Item>().is_some_and(|f| *f != Item::Tab(first)) {
                let edge = if after { rect.right() } else { rect.left() };
                ui.painter().vline(edge, rect.y_range(), Stroke::new(2.0, ACCENT));
            }
            if dragging
                && let Some(from) = response.dnd_release_payload::<Item>()
                && let Item::Tab(from) = *from
            {
                actions.push(Action::MoveTab(from, i + after as usize));
            }
            if response.double_clicked() {
                actions.push(Action::Rename(Item::Tab(name)));
            } else if response.clicked() {
                actions.push(Action::SelectTab(i));
            } else if response.clicked_by(PointerButton::Middle) {
                actions.push(Action::AskCloseUnit(first));
            }
            response.context_menu(|ui| {
                if ui.button("Renombrar").clicked() {
                    actions.push(Action::Rename(Item::Tab(name)));
                }
                if active {
                    if ui.button("Dividir a la derecha   ⌘D").clicked() {
                        actions.push(Action::Divide(false));
                    }
                    if ui.button("Dividir hacia abajo   ⇧⌘D").clicked() {
                        actions.push(Action::Divide(true));
                    }
                }
                if split.is_some() && ui.button("Separar en pestañas").clicked() {
                    actions.push(Action::Undivide(first));
                }
                let shown = split.map_or(first, |s| s.focus);
                if session.notes {
                    let full = self.notes.get(&shown).is_some_and(|n| !n.unreadable && !n.is_blank());
                    if ui.add_enabled(full, egui::Button::new("Exportar como .txt…")).clicked() {
                        actions.push(Action::Export(Item::Tab(shown)));
                    }
                }
                if ui.button("Cerrar").clicked() {
                    actions.push(Action::AskCloseUnit(first));
                }
            });
        }
        let plus = Rect::from_center_size(pos2(x + 20.0, top + (bar.bottom() - top) / 2.0), vec2(BUTTON, BUTTON));
        let tip = if session.notes { "Nueva nota (⌘T)" } else { "Nueva consola (⌘T)" };
        if icon_button(ui, plus, "new-tab", tip, plus_icon) {
            actions.push(Action::NewTab);
        }

        if let Some(tab) = session.tabs.get(session.active) {
            let left = plus.right() + 16.0;
            if button.left() - left > 120.0 {
                let rect = Rect::from_min_max(pos2(left, top), pos2(button.left() - 6.0, bar.bottom()));
                let mut child = ui.new_child(
                    UiBuilder::new().max_rect(rect).layout(Layout::right_to_left(Align::Center)),
                );
                let (text, color) = match self.notes.get(&tab.id).map(|n| &n.error) {
                    Some(Some(error)) => (format!("No se pudo guardar: {error}"), theme::SESSION_COLORS[5].1),
                    Some(None) => (String::new(), TEXT_DIM),
                    None => (short_path(&tab.cwd), TEXT_DIM),
                };
                let text = egui::RichText::new(text).font(theme::ui(11.0)).color(color);
                child.add(egui::Label::new(text).truncate().sense(Sense::empty()));
            }
        }
    }

    // --- Consola activa ---

    /// Abre el shell de una pestaña, con el programa que tenía al cerrar.
    fn launch(&mut self, id: Id, size: (usize, usize), ctx: &egui::Context) {
        let Some(tab) = self.state.sessions.iter().flat_map(|s| &s.tabs).find(|t| t.id == id) else { return };
        let command = self.commands.remove(&id).map(|line| restore::Resume { line, go: true });
        let resume = command.or_else(|| tab.run.as_ref().and_then(restore::plan));
        // El permiso pudo concederse después de arrancar.
        self.hooks.quiet = self.notifier.as_ref().is_some_and(Notifier::allowed);
        match Terminal::spawn(id, &tab.cwd, ctx, self.notices.0.clone(), &self.hooks, resume, size) {
            Ok(terminal) => {
                self.consoles.insert(id, Console { terminal, view: View::default() });
            },
            Err(err) => {
                self.failed.insert(id, err.to_string());
            },
        }
    }

    /// Relanza lo que quedó corriendo en las pestañas que no se ven, con el
    /// tamaño de la visible. De a una por cuadro, para no frenar el arranque.
    fn restore_next(&mut self, ctx: &egui::Context) {
        let Some(size) = self.current_tab().and_then(|t| self.consoles.get(&t)).map(|c| c.terminal.dimensions())
        else {
            return;
        };
        while let Some(id) = self.pending.pop() {
            if !self.consoles.contains_key(&id) && !self.failed.contains_key(&id) {
                self.launch(id, size, ctx);
                ctx.request_repaint();
                return;
            }
        }
    }

    /// Recoge carpeta y programa de todas las consolas que tuvieron actividad.
    fn poll_consoles(&mut self, ctx: &egui::Context) {
        let current = self.current_tab();
        for (id, console) in &mut self.consoles {
            let before = console.terminal.agent();
            let status = console.terminal.poll();
            if console.terminal.agent() != before {
                ctx.request_repaint();
            }
            let Some(status) = status else { continue };
            let Some(tab) = self.state.sessions.iter_mut().flat_map(|s| &mut s.tabs).find(|t| t.id == *id) else {
                continue;
            };
            if Some(*id) == current {
                // Hubo actividad: pudo crear o borrar archivos.
                self.files.refresh();
            }
            if let Some(cwd) = status.cwd.filter(|cwd| *cwd != tab.cwd) {
                tab.cwd = cwd;
                self.dirty = true;
            }
            if let Some(run) = status.run.filter(|run| *run != tab.run) {
                tab.run = run;
                self.dirty = true;
            }
            if self.dirty {
                ctx.request_repaint();
            }
        }
    }

    fn console(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let visible = self.visible();
        for (id, console) in &self.consoles {
            console.terminal.set_visible(visible.contains(id));
        }
        self.area = ui.available_rect_before_wrap();
        let Some(id) = self.current_tab() else {
            let (text, button) = match self.state.current() {
                Some(s) if s.notes => ("Esta sesión no tiene notas", "Nueva nota   ⌘T"),
                Some(_) => ("Esta sesión no tiene consolas abiertas", "Abrir consola   ⌘T"),
                None => ("No hay sesiones", "Nueva sesión   ⌘N"),
            };
            let center = Rect::from_center_size(ui.max_rect().center(), vec2(320.0, 70.0));
            ui.scope_builder(UiBuilder::new().max_rect(center), |ui| {
                ui.vertical_centered(|ui| {
                    ui.label(egui::RichText::new(text).color(TEXT_MID));
                    ui.add_space(10.0);
                    if ui.button(button).clicked() {
                        actions.push(Action::NewTab);
                    }
                });
            });
            return;
        };

        let overlay = self.palette.is_some()
            || self.ask.is_some()
            || self.hotkeys || self.picture.is_some() || self.updates.open
            || self.rename.is_some() || self.confirm.is_some() || egui::Popup::is_any_open(ui.ctx());
        let split = self.state.current().and_then(|s| s.split_of(id)).filter(|s| !s.zoom);
        let (panes, bars) = split.map_or_else(|| (vec![(id, self.area)], vec![]), |s| s.root.place(self.area));

        // Un clic en otro panel pasa a él, desde el momento en que se pulsa.
        let mut id = id;
        let grip = |bar: &Bar| bar.line.expand2(if bar.down { vec2(0.0, 3.0) } else { vec2(3.0, 0.0) });
        let press = ui.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten());
        if let Some(pos) = press.filter(|p| !overlay && ui.ctx().layer_id_at(*p) == Some(ui.layer_id()))
            && !bars.iter().any(|b| grip(b).contains(pos))
            && let Some((other, _)) = panes.iter().find(|(p, r)| *p != id && r.contains(pos))
        {
            id = *other;
            self.apply(Action::Pane(id), ui.ctx());
        }
        // El teclado cambia de dueño: lo suelta quien lo tenía.
        if !overlay && self.typing != Some(id) {
            self.typing = Some(id);
            ui.memory_mut(|m| {
                if let Some(old) = m.focused() {
                    m.surrender_focus(old);
                }
            });
        }

        for &(pane, rect) in &panes {
            let mut child = ui.new_child(UiBuilder::new().id_salt(("pane", pane)).max_rect(rect));
            child.set_clip_rect(rect.intersect(ui.clip_rect()));
            self.pane(&mut child, pane, pane == id, overlay);
            if pane != id {
                // Apagado, para ver de un vistazo dónde se escribe.
                child.painter().rect_filled(rect, 0, SURFACE.gamma_multiply(0.35));
            }
        }
        for bar in &bars {
            ui.painter().rect_filled(bar.line, 0, Color32::from_rgb(0x36, 0x38, 0x3e));
            let response = ui.interact(grip(bar), ui.id().with(("split", id, bar.index)), Sense::click_and_drag());
            if response.hovered() || response.dragged() {
                ui.painter().rect_filled(bar.line.expand(0.5), 0, ACCENT);
                ui.set_cursor_icon(if bar.down { CursorIcon::ResizeVertical } else { CursorIcon::ResizeHorizontal });
            }
            if response.double_clicked() {
                actions.push(Action::Ratio(bar.index, 0.5));
            } else if response.dragged()
                && let Some(pos) = response.interact_pointer_pos()
            {
                let at = (pos - bar.whole.min) / bar.whole.size();
                actions.push(Action::Ratio(bar.index, if bar.down { at.y } else { at.x }));
            }
        }
    }

    /// Una consola o una nota, en su espacio.
    fn pane(&mut self, ui: &mut Ui, id: Id, active: bool, overlay: bool) {
        if self.state.current().is_some_and(|s| s.notes) {
            match self.notes.get_mut(&id) {
                Some(note) if !note.unreadable => note.show(ui, self.state.font_size, active && !overlay),
                note => {
                    let reason = note.and_then(|n| n.error.clone()).or(self.failed.get(&id).cloned());
                    let text = format!("No se pudo abrir la nota: {}", reason.unwrap_or_default());
                    ui.centered_and_justified(|ui| ui.label(text));
                },
            }
            return;
        }

        // Las consolas arrancan al verlas por primera vez.
        if !self.consoles.contains_key(&id) && !self.failed.contains_key(&id) {
            self.launch(id, (80, 24), ui.ctx());
        }
        if ui.input(|i| i.focused) {
            self.seen(id);
        }
        let Some(console) = self.consoles.get_mut(&id) else {
            let reason = self.failed.get(&id).cloned().unwrap_or_default();
            ui.centered_and_justified(|ui| ui.label(format!("No se pudo abrir la consola: {reason}")));
            return;
        };

        // Archivos arrastrados: se pega su ruta.
        let dropped = if active { ui.input(|i| i.raw.dropped_files.clone()) } else { vec![] };
        let paths: Vec<String> =
            dropped.iter().filter_map(|f| f.path.as_ref()).map(|p| view::quote_path(&p.to_string_lossy())).collect();
        if !paths.is_empty() {
            let mode = *console.terminal.term.lock().mode();
            console.terminal.write(crate::keys::paste(&format!("{} ", paths.join(" ")), mode));
        }

        view::show(ui, &mut console.terminal, &mut console.view, self.state.font_size, active, active && !overlay);
        self.picture = console.view.zoom.take().or(self.picture.take());
    }

    /// Abre o cierra el cuadro que sugiere comandos para la consola a la vista.
    fn toggle_ask(&mut self) {
        self.palette = None;
        if self.ask.take().is_some() {
            return;
        }
        let Some((session, tab)) = self.state.current().and_then(|s| Some((s, s.tabs.get(s.active)?))) else { return };
        let Some(console) = self.consoles.get(&tab.id) else { return };
        let place = ask::place(&tab.cwd, console.terminal.is_remote(), session.ssh.as_deref());
        self.ask = Some(Ask::new(tab.id, place, self.claude.clone(), self.systems.clone()));
    }

    fn ask_dialog(&mut self, ctx: &egui::Context) {
        // Es para una consola: si se cambia de pestaña ya no aplica.
        let tab = self.current_tab();
        let Some(mut ask) = self.ask.take().filter(|a| Some(a.tab) == tab) else { return };
        match ask.show(ctx) {
            ask::Outcome::Open => self.ask = Some(ask),
            ask::Outcome::Close => ctx.request_repaint(),
            ask::Outcome::Write(command) => {
                if let Some(c) = self.consoles.get(&ask.tab) {
                    c.terminal.write(command);
                }
                ctx.request_repaint();
            },
        }
    }

    fn confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(what) = self.confirm else { return };
        let tabs = self.affected(what);
        let count = self.busy(&tabs);
        let written = self.written(&tabs);
        let unsaved = self.unsaved(what);
        let server = match what {
            Close::Server(pid, port) => self.server(pid, port),
            _ => None,
        };
        if count + unsaved + written == 0 && server.is_none() {
            // El programa terminó mientras se preguntaba.
            self.confirm = None;
            self.close(what, ctx);
            return;
        }
        let title = match what {
            Close::Unit(_) if tabs.len() > 1 => "¿Cerrar todos los paneles?",
            Close::Tab(_) | Close::Unit(_) if written > 0 => "¿Cerrar esta nota?",
            Close::Tab(_) | Close::Unit(_) => "¿Cerrar esta consola?",
            Close::Session(_) => "¿Cerrar esta sesión?",
            Close::Server(..) => "¿Detener este servidor?",
            Close::App => "¿Salir de lpac?",
        };
        let mut detail = match count {
            0 => String::new(),
            1 => "Hay 1 programa en ejecución y se va a detener. ".to_owned(),
            n => format!("Hay {n} programas en ejecución y se van a detener. "),
        };
        if let Some(s) = &server {
            let place = short_path(&s.cwd);
            detail = format!("{} en el puerto {}, de {place}. Se levantó fuera de lpac.", s.program, s.port);
        }
        if what == Close::App && count > 0 {
            detail += "Al reabrir se retoma lo que se pueda. ";
        }
        match written {
            0 => {},
            1 => detail += "Sale de la app, pero su texto queda en la carpeta “notas/cerradas”. ",
            n => detail += &format!("Sus {n} notas salen de la app, pero el texto queda en la carpeta “notas/cerradas”. "),
        }
        match unsaved {
            0 => {},
            1 => detail += "Hay 1 archivo sin guardar y se perderán sus cambios.",
            n => detail += &format!("Hay {n} archivos sin guardar y se perderán sus cambios."),
        }
        let mut answer = None;
        let frame = Frame::popup(&ctx.global_style()).inner_margin(20).corner_radius(10);
        let modal = Modal::new(UiId::new("confirm")).frame(frame).show(ctx, |ui| {
            ui.set_width(300.0);
            ui.label(egui::RichText::new(title).font(theme::ui_medium(15.0)));
            ui.add_space(4.0);
            ui.label(egui::RichText::new(detail).color(TEXT_MID));
            ui.add_space(14.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().button_padding = vec2(12.0, 5.0);
                if ui.button(if server.is_some() { "Detener" } else { "Cerrar" }).clicked() {
                    answer = Some(true);
                }
                if ui.button("Cancelar").clicked() {
                    answer = Some(false);
                }
            });
        });
        if ctx.input(|i| i.key_pressed(Key::Enter)) {
            answer = Some(true);
        }
        if modal.should_close() {
            answer = Some(false);
        }
        if let Some(yes) = answer {
            self.confirm = None;
            if yes {
                self.close(what, ctx);
            } else {
                self.updates.relaunch = false;
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }
}

impl App {
    fn draw(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.drain_notices(&ctx);

        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            let tabs = self.affected(Close::App);
            if self.busy(&tabs) + self.unsaved(Close::App) > 0 {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.confirm = Some(Close::App);
            }
        }

        self.servers.set_front(ctx.input(|i| i.focused));
        self.watch_starts(&ctx);
        let mut actions = Vec::new();
        if self.confirm.is_none() && !self.hotkeys && self.picture.is_none() && !self.updates.open {
            self.shortcuts(&ctx, &mut actions);
        }

        if self.state.sidebar {
            let panel = Panel::left("sidebar")
                .frame(Frame::NONE.fill(CHROME))
                .show_separator_line(false)
                .default_size(self.state.sidebar_width)
                .size_range(140.0..=420.0)
                .show(ui, |ui| self.sidebar(ui, &mut actions));
            let width = panel.response.rect.width();
            if (width - self.state.sidebar_width).abs() > 0.5 {
                self.state.sidebar_width = width;
                self.dirty = true;
            }
        }
        let back = ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::WindowFocused(true))));
        if back && !cfg!(test) {
            self.hosts = ssh::hosts();
        }
        if !self.remotes.is_empty() {
            self.remotes.retain(|h, _| self.state.sessions.iter().any(|s| s.ssh.as_deref() == Some(h)));
            let opened: Vec<_> = self.remotes.values_mut().filter_map(Files::poll).collect();
            for (link, file, text) in opened {
                let path = PathBuf::from(format!("{}:{}", link.host, file.display()));
                if self.editors.iter().any(|(p, _)| *p == path) {
                    ctx.send_viewport_cmd_to(editor_id(&path), ViewportCommand::Focus);
                    continue;
                }
                let editor = Editor::remote(link, &file, &path, text);
                self.editors.push((path, Arc::new(Mutex::new(editor))));
            }
        }
        if self.state.files {
            let root = self.state.current().map(|s| s.tabs.get(s.active).map_or(&s.cwd, |t| &t.cwd).clone());
            let host = self.state.current().and_then(|s| s.ssh.clone());
            if back {
                self.files.refresh();
                if let Some(files) = host.as_ref().and_then(|h| self.remotes.get_mut(h)) {
                    files.refresh();
                }
            }
            let panel = Panel::right("files")
                .frame(Frame::NONE.fill(CHROME))
                .show_separator_line(false)
                .default_size(self.state.files_width)
                .size_range(150.0..=600.0)
                .show(ui, |ui| {
                    let Some(host) = host else { return self.files.show(ui, &root?) };
                    let dir = self.current_tab().and_then(|t| self.consoles.get(&t)).and_then(|c| c.terminal.remote_dir());
                    let files = self.remotes.entry(host).or_insert_with_key(|h| Files::remote(Link::new(h), &ctx));
                    files.follow(dir);
                    files.show_remote(ui);
                    None
                });
            actions.extend(panel.inner.map(Action::OpenFile));
            let width = panel.response.rect.width();
            if (width - self.state.files_width).abs() > 0.5 {
                self.state.files_width = width;
                self.dirty = true;
            }
        }
        Panel::top("tabs")
            .frame(Frame::NONE.fill(CHROME))
            .show_separator_line(false)
            .exact_size(BAR)
            .show(ui, |ui| self.tab_bar(ui, &mut actions));
        let corners = CornerRadius { nw: 10 * self.state.sidebar as u8, ..CornerRadius::ZERO };
        ui.painter().rect_filled(ui.available_rect_before_wrap(), 0, CHROME);
        egui::CentralPanel::default()
            .frame(Frame::NONE.fill(SURFACE).corner_radius(corners))
            .show(ui, |ui| self.console(ui, &mut actions));

        let now = self.quitting || ctx.input(|i| !i.focused || i.viewport().close_requested());
        for note in self.notes.values_mut() {
            note.autosave(&ctx, now);
        }
        self.restore_next(&ctx);
        self.poll_consoles(&ctx);
        self.watch_agents(&ctx);
        self.search(&ctx, &mut actions);
        self.ask_dialog(&ctx);
        self.hotkeys = self.hotkeys && hotkeys::show(&ctx);
        self.picture = self.picture.take().filter(|p| images::show(&ctx, p));
        match self.updates.show(&ctx) {
            Some(updates::Choice::Restart) => {
                self.updates.relaunch = true;
                self.ask_close(Close::App, &ctx);
            },
            Some(updates::Choice::Auto(on)) => {
                self.state.updates = on;
                self.dirty = true;
            },
            None => {},
        }
        self.switcher(&ctx);
        self.confirm_dialog(&ctx);
        if !actions.is_empty() {
            ctx.request_repaint();
        }
        for action in actions {
            self.apply(action, &ctx);
        }
        self.dirty |= self.state.note_recent();
        self.editor_windows(&ctx);

        let title = self.state.current().map_or("lpac".to_owned(), |s| s.title());
        if title != self.title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        let viewport = ctx.input(|i| {
            let v = i.viewport();
            (!v.fullscreen.unwrap_or(false) && !v.minimized.unwrap_or(false)).then_some(v.inner_rect).flatten()
        });
        if let Some(size) = viewport.map(|r| [r.width().round(), r.height().round()])
            && size != self.state.window
            && !ctx.input(|i| i.pointer.any_down())
        {
            self.state.window = size;
            self.dirty = true;
        }
        if self.dirty {
            self.dirty = false;
            if let Err(err) = self.state.save(&self.path) {
                eprintln!("no se pudo guardar {}: {err}", self.path.display());
            }
        }
    }
}

fn editor_id(path: &Path) -> ViewportId {
    ViewportId::from_hash_of(("editor", path))
}

fn is_shortcut(key: Key, shift: bool, alt: bool) -> bool {
    use Key::*;
    match key {
        ArrowUp | ArrowDown | ArrowLeft | ArrowRight => alt,
        W | R | B => true,
        D => !alt,
        P => shift,
        N => true,
        T | O | K | Q | M | H | S | I => !shift,
        Plus | Equals | Minus | Num0 => true,
        _ => digit(key).is_some(),
    }
}

fn digit(key: Key) -> Option<usize> {
    let name = key.name().as_bytes();
    (name.len() == 1 && (b'1'..=b'9').contains(&name[0])).then(|| (name[0] - b'0') as usize)
}

fn hide_app() {
    #[cfg(target_os = "macos")]
    if let Some(main) = objc2::MainThreadMarker::new() {
        objc2_app_kit::NSApplication::sharedApplication(main).hide(None);
    }
}

fn drag_window(ui: &Ui, response: &Response) {
    if response.double_clicked() {
        let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    } else if response.drag_started_by(PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

/// Texto de una línea, recortado con "…" y centrado en vertical.
pub fn clipped(ui: &Ui, rect: Rect, text: &str, font: egui::FontId, color: Color32) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width());
    let galley = ui.painter().layout_job(job);
    let y = rect.center().y - galley.size().y / 2.0;
    ui.painter().galley(pos2(rect.left(), y), galley, color);
}

pub fn icon_button(ui: &Ui, rect: Rect, id: impl std::hash::Hash + std::fmt::Debug, tip: &str, draw: fn(&Ui, Pos2, Stroke)) -> bool {
    let response = ui.interact(rect, ui.id().with(id), Sense::click());
    let hovered = response.hovered();
    if hovered {
        ui.painter().rect_filled(rect, 5, SELECTED);
        ui.set_cursor_icon(CursorIcon::Default);
    }
    draw(ui, rect.center(), Stroke::new(1.2, if hovered { TEXT } else { TEXT_DIM }));
    response.on_hover_text(tip).clicked()
}

fn plus_icon(ui: &Ui, c: Pos2, stroke: Stroke) {
    ui.painter().hline(c.x - 5.0..=c.x + 5.0, c.y, stroke);
    ui.painter().vline(c.x, c.y - 5.0..=c.y + 5.0, stroke);
}

fn cross_icon(ui: &Ui, c: Pos2, stroke: Stroke) {
    let d = 3.5;
    ui.painter().line_segment([c + vec2(-d, -d), c + vec2(d, d)], stroke);
    ui.painter().line_segment([c + vec2(-d, d), c + vec2(d, -d)], stroke);
}

fn sidebar_icon(ui: &Ui, c: Pos2, stroke: Stroke) {
    let rect = Rect::from_center_size(c, vec2(14.0, 12.0));
    ui.painter().rect_stroke(rect, 2, stroke, egui::StrokeKind::Middle);
    ui.painter().vline(rect.left() + 4.5, rect.y_range(), stroke);
}

fn files_icon(ui: &Ui, c: Pos2, stroke: Stroke) {
    let rect = Rect::from_center_size(c, vec2(14.0, 12.0));
    ui.painter().rect_stroke(rect, 2, stroke, egui::StrokeKind::Middle);
    ui.painter().vline(rect.right() - 4.5, rect.y_range(), stroke);
}

fn pin_icon(ui: &Ui, c: Pos2, stroke: Stroke) {
    let p = |x: f32, y: f32| c + vec2(x, y);
    ui.painter().line_segment([p(-2.5, -4.5), p(2.5, -4.5)], stroke);
    let body = vec![p(-1.7, -4.5), p(-1.7, -1.0), p(-3.5, 1.0), p(3.5, 1.0), p(1.7, -1.0), p(1.7, -4.5)];
    ui.painter().add(egui::Shape::line(body, stroke));
    ui.painter().line_segment([p(0.0, 1.0), p(0.0, 5.0)], stroke);
}

/// Un arco que gira si el agente trabaja; un punto si espera respuesta.
fn agent_icon(ui: &Ui, c: Pos2, agent: Agent, id: impl std::hash::Hash + std::fmt::Debug) {
    let tip = match agent {
        Agent::Waiting => {
            ui.painter().circle_filled(c, 3.5, theme::WAITING);
            ui.painter().circle_stroke(c, 5.5, Stroke::new(1.0, theme::WAITING.gamma_multiply(0.45)));
            "Espera tu respuesta"
        },
        Agent::Working => {
            // Gira a saltos, y solo con la ventana al frente, para gastar poco.
            const STEP: f64 = 0.15;
            let (time, focused) = ui.input(|i| (i.time, i.focused));
            let turn = if focused { (time / STEP) as i64 % 8 } else { 0 };
            if focused {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(STEP));
            }
            let start = turn as f32 * std::f32::consts::TAU / 8.0;
            let arc = (0..=12).map(|i| c + 4.0 * egui::Vec2::angled(start + i as f32 * 0.38)).collect();
            ui.painter().add(egui::Shape::line(arc, Stroke::new(1.5, ACCENT)));
            "Trabajando"
        },
    };
    let area = Rect::from_center_size(c, vec2(14.0, 14.0));
    ui.interact(area, ui.id().with(id), Sense::hover()).on_hover_text(tip);
}

fn play_icon(ui: &Ui, c: Pos2, stroke: Stroke) {
    let p = |x: f32, y: f32| c + vec2(x, y);
    let points = vec![p(-2.5, -4.0), p(4.0, 0.0), p(-2.5, 4.0)];
    ui.painter().add(egui::Shape::convex_polygon(points, stroke.color, Stroke::NONE));
}

fn stop_icon(ui: &Ui, c: Pos2, stroke: Stroke) {
    ui.painter().rect_stroke(Rect::from_center_size(c, vec2(8.0, 8.0)), 1, stroke, egui::StrokeKind::Middle);
}

/// Flecha que sale de un recuadro.
fn browse_icon(ui: &Ui, c: Pos2, stroke: Stroke) {
    let p = |x: f32, y: f32| c + vec2(x, y);
    ui.painter().line_segment([p(-3.5, 3.5), p(3.5, -3.5)], stroke);
    ui.painter().add(egui::Shape::line(vec![p(-1.5, -3.5), p(3.5, -3.5), p(3.5, 1.5)], stroke));
}

/// El cuadro de una sesión; las de un servidor llevan dos equipos apilados.
fn session_dot(ui: &Ui, c: Pos2, session: &Session, color: Color32) {
    if session.ssh.is_none() {
        ui.painter().rect_filled(Rect::from_center_size(c, vec2(7.0, 7.0)), 2, color);
        return;
    }
    for y in [-2.75, 2.75] {
        let unit = Rect::from_center_size(c + vec2(0.0, y), vec2(11.0, 4.5));
        ui.painter().rect_filled(unit, 1, color);
        ui.painter().circle_filled(unit.left_center() + vec2(2.5, 0.0), 0.9, CHROME);
    }
}

fn split_icon(ui: &Ui, c: Pos2, stroke: Stroke) {
    let frame = Rect::from_center_size(c, vec2(11.0, 9.0));
    ui.painter().rect_stroke(frame, 1.5, stroke, egui::StrokeKind::Middle);
    ui.painter().vline(c.x, frame.y_range(), stroke);
}

fn note_icon(ui: &Ui, c: Pos2, stroke: Stroke) {
    for (y, width) in [(-4.0, 12.0), (0.0, 12.0), (4.0, 7.0)] {
        ui.painter().hline(c.x - 6.0..=c.x - 6.0 + width, c.y + y, stroke);
    }
}

fn folder_icon(ui: &Ui, c: Pos2, stroke: Stroke) {
    let p = |x: f32, y: f32| c + vec2(x, y);
    let points = vec![p(-6.5, 5.0), p(-6.5, -4.5), p(-2.0, -4.5), p(-0.5, -2.5), p(6.5, -2.5), p(6.5, 5.0)];
    ui.painter().add(egui::Shape::closed_line(points, stroke));
}

/// Dos puntas que se acercan.
pub fn collapse_icon(ui: &Ui, c: Pos2, stroke: Stroke) {
    points(ui, c, stroke, 1.5, 4.5);
}

/// Dos puntas que se alejan.
pub fn expand_icon(ui: &Ui, c: Pos2, stroke: Stroke) {
    points(ui, c, stroke, 5.0, 2.0);
}

/// Puntas arriba y abajo: `tip` y `ends` son su distancia al centro.
fn points(ui: &Ui, c: Pos2, stroke: Stroke, tip: f32, ends: f32) {
    for side in [-1.0, 1.0] {
        let line = vec![c + vec2(-3.0, side * ends), c + vec2(0.0, side * tip), c + vec2(3.0, side * ends)];
        ui.painter().add(egui::Shape::line(line, stroke));
    }
}

pub fn chevron_icon(ui: &Ui, c: Pos2, collapsed: bool) {
    let points = if collapsed {
        vec![c + vec2(-1.5, -3.5), c + vec2(2.0, 0.0), c + vec2(-1.5, 3.5)]
    } else {
        vec![c + vec2(-3.5, -1.5), c + vec2(0.0, 2.0), c + vec2(3.5, -1.5)]
    };
    ui.painter().add(egui::Shape::line(points, Stroke::new(1.3, TEXT_DIM)));
}

/// La app completa sin ventana: eventos de egui por un lado, shells reales por otro.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::Status;
    use alacritty_terminal::grid::Dimensions;
    use alacritty_terminal::index::{Column, Line, Point};
    use eframe::egui::{ImeEvent, Modifiers, RawInput};
    use std::time::{Duration, Instant};

    struct Rig {
        ctx: egui::Context,
        app: App,
        start: Instant,
        path: PathBuf,
        copied: Vec<String>,
        /// Textos del último cuadro y dónde están.
        labels: Vec<(String, Pos2)>,
    }

    impl Rig {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("elepe-{name}-{}/state.json", std::process::id()));
            let ctx = egui::Context::default();
            let app = App::new(&ctx, State::default(), path.clone());
            let mut rig = Self { ctx, app, start: Instant::now(), path, copied: vec![], labels: vec![] };
            rig.frame(vec![]);
            rig.frame(vec![]);
            rig
        }

        fn frame_with(&mut self, events: Vec<Event>, modifiers: Modifiers) {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 760.0))),
                time: Some(self.start.elapsed().as_secs_f64()),
                focused: true,
                modifiers,
                events,
                ..Default::default()
            };
            let output = self.ctx.run_ui(input, |ui| self.app.draw(ui));
            self.labels = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.visual_bounding_rect().center())),
                    _ => None,
                })
                .collect();
            for command in output.platform_output.commands {
                if let egui::OutputCommand::CopyText(text) = command {
                    self.copied.push(text);
                }
            }
        }

        fn frame(&mut self, events: Vec<Event>) {
            self.frame_with(events, Modifiers::NONE);
        }

        fn key(&mut self, key: Key, modifiers: Modifiers) {
            for pressed in [true, false] {
                let event = Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
                self.frame_with(vec![event], modifiers);
            }
            self.frame(vec![]);
        }

        fn find(&self, label: &str) -> Pos2 {
            self.labels.iter().find(|l| l.0 == label).expect(label).1
        }
        fn text(&mut self, text: &str) {
            self.frame(vec![Event::Text(text.into())]);
        }

        fn button(&mut self, pos: Pos2, button: PointerButton, pressed: bool) {
            let modifiers = Modifiers::NONE;
            self.frame(vec![Event::PointerMoved(pos), Event::PointerButton { pos, button, pressed, modifiers }]);
        }

        fn click(&mut self, pos: Pos2) {
            self.frame(vec![Event::PointerMoved(pos)]);
            self.button(pos, PointerButton::Primary, true);
            self.button(pos, PointerButton::Primary, false);
        }

        fn drag(&mut self, from: Pos2, to: Pos2) {
            self.frame(vec![Event::PointerMoved(from)]);
            self.button(from, PointerButton::Primary, true);
            for i in 1..=6 {
                self.frame(vec![Event::PointerMoved(from + (to - from) * (i as f32 / 6.0))]);
            }
            self.button(to, PointerButton::Primary, false);
            self.frame(vec![]);
        }

        fn screen(&self) -> String {
            let Some(c) = self.app.current_tab().and_then(|t| self.app.consoles.get(&t)) else {
                return String::new();
            };
            let term = c.terminal.term.lock();
            let end = Point::new(Line(term.screen_lines() as i32 - 1), Column(term.columns() - 1));
            term.bounds_to_string(Point::new(Line(0), Column(0)), end)
        }

        fn wait(&mut self, what: &str, ok: impl Fn(&Self) -> bool) {
            let start = Instant::now();
            while !ok(self) {
                assert!(start.elapsed() < Duration::from_secs(15), "tiempo agotado: {what}\n{}", self.screen());
                std::thread::sleep(Duration::from_millis(20));
                self.frame(vec![]);
            }
        }

        fn ready(&mut self) {
            self.wait("prompt", |r| !r.screen().trim().is_empty());
        }

        fn tabs(&self) -> usize {
            self.app.state.current().map_or(0, |s| s.tabs.len())
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.path.parent().unwrap());
        }
    }

    /// Fila `n` de la barra lateral.
    fn row(n: usize) -> Pos2 {
        pos2(90.0, BAR + HEAD + 3.0 + (ROW + 1.0) * n as f32 + ROW / 2.0)
    }

    const TERMINAL: Pos2 = pos2(600.0, 500.0);

    #[test]
    fn typing_dead_keys_and_paste_reach_the_shell() {
        let mut r = Rig::new("typing");
        r.ready();
        r.text("echo [");
        r.frame(vec![Event::Ime(ImeEvent::Preedit { text: "´".into(), active_range_chars: None })]);
        r.frame(vec![Event::Ime(ImeEvent::Commit("á".into()))]);
        r.frame(vec![Event::Paste("ñ]$((40+2))".into())]);
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("eco", |r| r.screen().contains("[áñ]42"));
        r.text("cat");
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("cat", |r| r.app.busy(&r.app.session_tabs(r.app.state.active.unwrap())) == 1);
        r.key(Key::C, Modifiers::CTRL);
        r.wait("ctrl-c", |r| r.app.busy(&r.app.session_tabs(r.app.state.active.unwrap())) == 0);
    }

    #[test]
    fn tabs_are_reordered_by_dragging() {
        let mut r = Rig::new("tab-drag");
        r.key(Key::T, Modifiers::COMMAND);
        r.key(Key::T, Modifiers::COMMAND);
        r.frame(vec![]);
        let order = |r: &Rig| r.app.state.current().unwrap().tabs.iter().map(|t| t.id).collect::<Vec<_>>();
        let ids = order(&r);
        assert_eq!(ids.len(), 3);
        let tab = |n: f32| pos2(190.0 + 10.0 + 150.0 * n, BAR / 2.0 + 3.0);
        r.drag(tab(0.4), tab(2.8));
        assert_eq!(order(&r), [ids[1], ids[2], ids[0]]);
        r.drag(tab(2.4), tab(0.2));
        assert_eq!(order(&r), ids);
    }

    #[test]
    fn copied_pictures_are_pasted_as_a_path() {
        let mut r = Rig::new("picture");
        r.ready();
        r.text("echo [");
        r.app.notices.0.send((0, Notice::Picture(b"png de prueba".to_vec()))).unwrap();
        r.frame(vec![]);
        r.text("] | tr -d '\\n' | wc -l; cat ");
        // Con un cuadro abierto no se escribe nada en la consola, ni al cerrarlo.
        r.key(Key::P, Modifiers::COMMAND | Modifiers::SHIFT);
        r.frame(vec![]);
        r.app.notices.0.send((0, Notice::Picture(b"otra".to_vec()))).unwrap();
        r.frame(vec![]);
        r.key(Key::Escape, Modifiers::NONE);
        r.frame(vec![]);
        r.frame(vec![]);
        r.wait("ruta", |r| r.screen().replace('\n', "").contains("; cat"));
        let line = r.screen().replace('\n', "");
        assert_eq!(line.matches("lpac-imagen-").count(), 1, "{line}");
        let path = line.split_once("echo [").unwrap().1.split_once(".png]").unwrap().0.to_owned() + ".png";
        assert_eq!(std::fs::read(&path).unwrap(), b"png de prueba");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn selecting_and_copying() {
        let mut r = Rig::new("copy");
        r.ready();
        r.text("clear; echo; echo uno dos tres");
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("eco", |r| r.screen().contains("\nuno dos tres"));
        let top = pos2(190.0 + 10.0, BAR + 6.0);
        r.drag(top + vec2(1.0, 24.0), top + vec2(400.0, 24.0));
        r.frame(vec![Event::Copy]);
        assert_eq!(r.copied.last().map(|s| s.trim()), Some("uno dos tres"));
    }

    #[test]
    fn tabs_open_close_and_exit() {
        let mut r = Rig::new("tabs");
        r.ready();
        r.key(Key::T, Modifiers::COMMAND);
        r.ready();
        assert_eq!((r.tabs(), r.app.consoles.len()), (2, 2));
        r.key(Key::Num1, Modifiers::COMMAND);
        assert_eq!(r.app.state.current().unwrap().active, 0);
        r.key(Key::Tab, Modifiers::CTRL);
        assert_eq!(r.app.state.current().unwrap().active, 1);
        r.key(Key::W, Modifiers::COMMAND);
        assert_eq!((r.tabs(), r.app.consoles.len()), (1, 1));
        // Al salir del shell la sesión se conserva, vacía.
        r.text("exit");
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("exit", |r| r.tabs() == 0);
        assert_eq!(r.app.state.sessions.len(), 1);
        r.key(Key::T, Modifiers::COMMAND);
        r.ready();
        assert_eq!(r.tabs(), 1);
    }

    #[test]
    fn closing_a_busy_tab_asks_first() {
        let mut r = Rig::new("busy");
        r.ready();
        r.text("sleep 60");
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("sleep", |r| r.app.busy(&r.app.session_tabs(r.app.state.active.unwrap())) == 1);
        r.key(Key::W, Modifiers::COMMAND);
        assert!(r.app.confirm.is_some() && r.tabs() == 1);
        r.key(Key::Escape, Modifiers::NONE);
        assert!(r.app.confirm.is_none() && r.tabs() == 1);
        // «Salir» del menú también pregunta.
        r.app.notices.0.send((0, Notice::Quit)).unwrap();
        r.frame(vec![]);
        assert!(r.app.confirm == Some(Close::App) && !r.app.quitting);
        r.key(Key::Escape, Modifiers::NONE);
        r.key(Key::W, Modifiers::COMMAND);
        r.key(Key::Enter, Modifiers::NONE);
        assert!(r.app.confirm.is_none() && r.tabs() == 0);
    }

    #[test]
    fn rename_group_and_drag_sessions() {
        let mut r = Rig::new("groups");
        r.key(Key::N, Modifiers::COMMAND);
        r.key(Key::N, Modifiers::COMMAND);
        let ids = r.app.state.visual_order();
        assert_eq!(ids.len(), 3);

        // Doble clic renombra; el texto no llega a la consola.
        r.click(row(0));
        assert_eq!(r.app.state.active, Some(ids[0]));
        r.click(row(0));
        assert!(r.app.rename.is_some(), "doble clic abre el campo");
        r.frame(vec![]);
        r.text("Hotbagels");
        r.key(Key::Enter, Modifiers::NONE);
        assert_eq!(r.app.state.session(ids[0]).unwrap().title(), "Hotbagels");
        assert!(!r.screen().contains("Hotbagels"));

        // Grupo nuevo a partir de la última sesión, con nombre.
        let ctx = r.ctx.clone();
        r.app.apply(Action::ToNewGroup(ids[2]), &ctx);
        r.frame(vec![]);
        r.frame(vec![]);
        r.text("Clientes");
        r.key(Key::Enter, Modifiers::NONE);
        assert_eq!(r.app.state.groups[0].name, "Clientes");
        let group = r.app.state.groups[0].id;

        // Filas: 0 y 1 sueltas, 2 el grupo, 3 su sesión.
        r.drag(row(0), row(2));
        assert_eq!(r.app.state.session(ids[0]).unwrap().group, Some(group));
        assert_eq!(r.app.state.visual_order(), [ids[1], ids[2], ids[0]]);
        // Y de vuelta a la zona vacía.
        r.drag(row(3), pos2(90.0, 600.0));
        assert_eq!(r.app.state.session(ids[0]).unwrap().group, None);

        r.frame(vec![Event::PointerMoved(TERMINAL)]);
        assert_eq!(State::load(&r.path), r.app.state, "todo quedó guardado");
    }

    #[test]
    fn drag_groups_among_loose_sessions() {
        let mut r = Rig::new("order");
        r.key(Key::N, Modifiers::COMMAND);
        r.key(Key::N, Modifiers::COMMAND);
        let [a, b, c] = r.app.state.visual_order()[..] else { panic!() };
        let g = r.app.state.add_group("Lab".into(), c);
        r.frame(vec![]);
        let (up, down) = (vec2(0.0, -9.0), vec2(0.0, 9.0));

        // Filas: a, b, Lab, c. El grupo sube al principio, con lo suyo.
        r.drag(row(2), row(0) + up);
        assert_eq!(r.app.state.top(), [g, a, b]);
        assert_eq!(r.app.state.visual_order(), [c, a, b]);
        // Filas: Lab, c, a, b. Queda entre las dos sueltas.
        r.drag(row(0), row(2) + down);
        assert_eq!(r.app.state.top(), [a, g, b]);
        // Filas: a, Lab, c, b. Al borde de arriba del grupo: antes, sin entrar.
        r.drag(row(3), row(1) + up);
        assert_eq!(r.app.state.top(), [a, b, g]);
        // Filas: a, b, Lab, c. A la zona vacía el grupo va al final.
        r.drag(row(0), pos2(90.0, 600.0));
        assert_eq!(r.app.state.top(), [b, g, a]);
        r.drag(row(1), pos2(90.0, 600.0));
        assert_eq!(r.app.state.top(), [b, a, g]);
        assert_eq!(State::load(&r.path).top(), [b, a, g], "se conserva al reabrir");
    }

    #[test]
    fn notes_have_blocks_and_survive_reopening() {
        let mut r = Rig::new("notes");
        r.key(Key::N, Modifiers::COMMAND | Modifiers::SHIFT);
        r.frame(vec![]);
        let texts = |r: &Rig| -> Vec<String> {
            r.app.notes[&r.app.current_tab().unwrap()].texts().iter().map(|t| t.to_string()).collect()
        };
        assert!(r.app.state.current().unwrap().notes);
        assert!(r.app.consoles.len() <= 1, "una nota no abre shell");
        r.text("# Pendientes");
        r.key(Key::Enter, Modifiers::NONE);
        r.text("uno");
        r.key(Key::Enter, Modifiers::COMMAND);
        r.text("dós");
        assert_eq!(texts(&r), ["# Pendientes\nuno", "dós"]);
        assert_eq!(r.app.tab_label(r.app.current_tab().unwrap()), "Pendientes");

        // Las flechas cruzan entre bloques; retroceso borra uno vacío.
        r.key(Key::ArrowUp, Modifiers::NONE);
        r.text("!");
        assert_eq!(texts(&r), ["# Pendientes\nuno!", "dós"]);
        r.key(Key::Enter, Modifiers::ALT | Modifiers::SHIFT);
        r.text("x");
        assert_eq!(texts(&r)[0], "x");
        r.key(Key::Backspace, Modifiers::NONE);
        r.key(Key::Backspace, Modifiers::NONE);
        assert_eq!(texts(&r), ["# Pendientes\nuno!", "dós"]);
        // Dividir por el cursor, que quedó al principio del primero.
        r.key(Key::ArrowDown, Modifiers::NONE);
        r.key(Key::Enter, Modifiers::COMMAND | Modifiers::ALT);
        assert_eq!(texts(&r), ["# Pendientes\n", "uno!", "dós"]);
        r.key(Key::Enter, Modifiers::COMMAND | Modifiers::SHIFT);
        r.text("f");
        r.key(Key::ArrowUp, Modifiers::COMMAND);
        r.click(TERMINAL);
        r.text("in");
        assert_eq!(texts(&r).last().unwrap(), "fin");

        // Se guarda solo, y luego queda en reposo.
        let saved = texts(&r);
        std::thread::sleep(Duration::from_millis(500));
        r.frame(vec![]);
        let tab = r.app.state.current().unwrap().tabs[0].clone();
        let file = r.path.with_file_name("notas").join(tab.note.unwrap());
        assert!(std::fs::read_to_string(&file).unwrap().ends_with("fin\n"));
        r.ctx = egui::Context::default();
        r.app = App::new(&r.ctx, State::load(&r.path), r.path.clone());
        r.start = Instant::now();
        r.frame(vec![]);
        r.frame(vec![]);
        assert_eq!(texts(&r), saved);

        // Otra nota, vacía: se cierra sin preguntar y sin dejar archivo.
        r.key(Key::T, Modifiers::COMMAND);
        assert_eq!(r.app.notes.len(), 2);
        r.key(Key::W, Modifiers::COMMAND);
        assert_eq!((r.app.notes.len(), r.tabs()), (1, 1));
        // Con texto pregunta; el Enter del diálogo no se escribe en la nota.
        r.key(Key::W, Modifiers::COMMAND);
        assert!(r.app.confirm.is_some());
        r.key(Key::Escape, Modifiers::NONE);
        assert_eq!(texts(&r), saved);
        r.key(Key::W, Modifiers::COMMAND);
        r.key(Key::Enter, Modifiers::NONE);
        assert_eq!((r.app.notes.len(), r.tabs()), (0, 0));
        assert!(!file.exists());
        let closed = std::fs::read_dir(notes::closed_dir(file.parent().unwrap())).unwrap();
        let closed: Vec<_> = closed.map(|f| f.unwrap().path()).collect();
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].file_name().unwrap().to_str(), Some("Pendientes.txt"));
        let closed = std::fs::read_to_string(&closed[0]).unwrap();
        assert!(closed.contains("uno!") && closed.ends_with("fin\n"));
    }

    #[test]
    fn agents_show_while_they_work() {
        let mut r = Rig::new("agent");
        r.ready();
        let tab = r.app.current_tab().unwrap();
        let state = |r: &Rig| r.app.agent(&[tab]);
        // Un programa que se anuncia como Codex, y luego pide permiso.
        r.text(r"printf '\e]0;\u280b probe\a'; read x; printf '\e]0;[ ! ] Action Required | probe\a'; cat");
        r.key(Key::Enter, Modifiers::NONE);
        // `read` es del propio shell: todavía no hay programa.
        r.wait("título", |r| r.app.consoles[&tab].terminal.label() != "consola");
        assert_eq!(state(&r), None);
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("espera", |r| state(r) == Some(Agent::Waiting));
        assert_eq!(r.app.tab_label(tab), "probe");
        r.key(Key::C, Modifiers::CTRL);
        r.wait("libre", |r| state(r).is_none());
        r.text(r"printf '\e]0;\u280b otro\a'; cat");
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("trabaja", |r| state(r) == Some(Agent::Working));
        r.key(Key::C, Modifiers::CTRL);
        r.wait("termina", |r| state(r).is_none());
    }

    #[test]
    fn finished_agents_notify_and_the_click_opens_their_tab() {
        let mut r = Rig::new("click");
        r.ready();
        let (session, tab) = (r.app.state.active.unwrap(), r.app.current_tab().unwrap());
        let group = r.app.state.add_group("Lab".into(), session);
        let work = |r: &mut Rig, end: &str| {
            r.text(&format!(r"printf '\e]0;\u280b tarea\a'; (sleep 2; printf '\e]0;{end}tarea\a') & cat"));
            r.key(Key::Enter, Modifiers::NONE);
            r.wait("trabaja", |r| r.app.agent(&[tab]) == Some(Agent::Working));
        };
        // Termina mientras se mira otra sesión.
        work(&mut r, "");
        r.key(Key::N, Modifiers::COMMAND);
        r.wait("aviso", |r| r.app.sent.len() == 1);
        assert_eq!(r.app.sent[0].tab, tab);
        assert!(r.app.sent[0].title.ends_with("terminó"), "{}", r.app.sent[0].title);
        assert_eq!(r.app.sent[0].subtitle, "tarea");
        assert!(r.app.alerts.contains(&tab));

        r.app.state.groups[0].collapsed = true;
        r.app.notices.0.send((tab, Notice::Open)).unwrap();
        r.frame(vec![]);
        r.frame(vec![]);
        assert_eq!((r.app.state.active, r.app.current_tab()), (Some(session), Some(tab)));
        assert!(!r.app.state.groups.iter().any(|g| g.id == group && g.collapsed));
        assert!(r.app.alerts.is_empty() && r.app.notified.is_empty());

        // Si la pestaña está a la vista no hace falta avisar.
        r.key(Key::C, Modifiers::CTRL);
        r.wait("libre", |r| r.app.busy(&[tab]) == 0);
        work(&mut r, "[ ! ] Action Required | ");
        r.wait("espera", |r| r.app.agent(&[tab]) == Some(Agent::Waiting));
        r.wait("asentado", |r| r.app.working.is_empty());
        assert_eq!(r.app.sent.len(), 1);
        // Un clic en la notificación de algo ya cerrado no rompe nada.
        r.app.notices.0.send((999, Notice::Open)).unwrap();
        r.frame(vec![]);
        assert_eq!(r.app.current_tab(), Some(tab));
    }

    #[test]
    fn servers_lead_to_their_console() {
        let mut r = Rig::new("servers");
        r.ready();
        let tab = r.app.current_tab().unwrap();
        let shell = r.app.consoles[&tab].terminal.shell_pid();
        r.key(Key::N, Modifiers::COMMAND);
        r.ready();
        let server = |port, family| Server {
            port,
            family,
            program: "node".into(),
            cwd: "/tmp".into(),
            project: "web".into(),
        };
        r.app.servers.set(vec![server(3000, vec![1, 2]), server(4321, vec![9999999, shell])]);
        r.frame(vec![]);
        r.frame(vec![]);
        assert_eq!(r.app.server_tab(&r.app.servers.list()[0]), None);
        assert_ne!(r.app.current_tab(), Some(tab));
        // La última fila, pegada al borde de abajo.
        r.click(pos2(90.0, 760.0 - 6.0 - SERVER / 2.0));
        assert_eq!(r.app.current_tab(), Some(tab));
        // El título pliega la lista.
        r.click(pos2(90.0, 760.0 - 6.0 - SERVER * 2.0 - HEAD / 2.0));
        assert!(r.app.state.servers_collapsed);
    }

    #[test]
    fn stopping_servers() {
        let free = || std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let find = |port| servers::find().into_iter().find(|s| s.port == port);
        let mut r = Rig::new("stop");
        r.ready();
        let tab = r.app.current_tab().unwrap();
        let bottom = 760.0 - 6.0 - SERVER / 2.0;
        // El panel mide 190: la fila acaba en 182 y «Detener» está a 34.
        let stop = pos2(182.0 - 34.0, bottom);

        // Uno propio se detiene de una vez, junto con quien lo lanzó.
        let port = free();
        r.text(&format!("sh -c 'nc -lk 127.0.0.1 {port}; sleep 50'"));
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("servidor", |_| find(port).is_some());
        r.app.servers.set(vec![find(port).unwrap()]);
        r.frame(vec![]);
        r.click(stop);
        r.frame(vec![]);
        assert!(r.app.confirm.is_none());
        r.wait("detenido", |r| find(port).is_none() && r.app.busy(&[tab]) == 0);

        // Uno de fuera pregunta antes, y cancelar lo deja en paz.
        let port = free();
        let mut child = std::process::Command::new("/usr/bin/nc")
            .args(["-lk", "127.0.0.1", &port.to_string()])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        r.wait("servidor", |_| find(port).is_some());
        r.app.servers.set(vec![find(port).unwrap()]);
        r.frame(vec![]);
        r.click(stop);
        r.frame(vec![]);
        assert!(matches!(r.app.confirm, Some(Close::Server(..))));
        r.key(Key::Escape, Modifiers::NONE);
        assert!(r.app.confirm.is_none() && child.try_wait().unwrap().is_none());
        r.click(stop);
        r.key(Key::Enter, Modifiers::NONE);
        let start = Instant::now();
        while child.try_wait().unwrap().is_none() {
            assert!(start.elapsed() < Duration::from_secs(10), "no se detuvo");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn starting_servers() {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let find = |port| servers::find().into_iter().find(|s| s.port == port);
        let mut r = Rig::new("start");
        r.ready();
        let first = r.app.current_tab().unwrap();
        let dir = r.app.state.current().unwrap().tabs[0].cwd.canonicalize().unwrap();
        let project = |command: String| Project { dir: dir.clone(), name: "web".into(), command };
        let play = pos2(182.0 - 14.0, 760.0 - 6.0 - SERVER / 2.0);

        // Uno que falla lo dice, y el clic lleva a su consola.
        r.app.servers.set_projects(vec![project("false".into())]);
        r.frame(vec![]);
        r.click(play);
        r.frame(vec![]);
        assert_eq!(r.app.current_tab(), Some(first));
        let tab = r.app.starts[0].tab;
        assert!(!r.app.starts[0].failed());
        r.wait("aviso de fallo", |r| r.app.starts[0].failed());
        r.click(play - vec2(80.0, 0.0));
        assert_eq!(r.app.current_tab(), Some(tab));

        // Al reintentar usa la misma pestaña, y al abrir el puerto queda en marcha.
        r.app.servers.set_projects(vec![project(format!("nc -lk 127.0.0.1 {port}"))]);
        r.frame(vec![]);
        r.click(play);
        r.wait("servidor", |_| find(port).is_some());
        assert_eq!(r.app.starts[0].tab, tab);
        assert_eq!(r.app.state.current().unwrap().tabs.len(), 2);
        let server = find(port).unwrap();
        assert_eq!(r.app.server_tab(&server), Some(tab));
        r.app.servers.set(vec![server]);
        r.frame(vec![]);
        assert!(r.app.starts.is_empty() && r.app.servers.idle().is_empty());

        // Al detenerlo vuelve a salir apagado.
        r.frame(vec![]);
        r.click(play - vec2(20.0, 0.0));
        r.wait("detenido", |_| find(port).is_none());
        r.app.servers.set(vec![]);
        assert_eq!(r.app.servers.idle().len(), 1);
    }

    /// Con lazygit de verdad, si está instalado, en repositorios temporales.
    #[test]
    fn lazygit_notifies_only_when_the_commit_is_drafted() {
        let sh = |script: &str| std::process::Command::new("/bin/sh").args(["-c", script]).output().unwrap();
        if !sh("command -v lazygit && command -v git").status.success() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("elepe-lazygit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("cfg")).unwrap();
        std::fs::write(
            dir.join("cfg/config.yml"),
            "disableStartupPopups: true\ngit: {autoFetch: false}\nupdate: {method: never}\ncustomCommands:\n  - {key: 'X', context: global, output: terminal, command: 'git commit --allow-empty -e -m \"$(sleep 3; echo hola)\"'}\n",
        )
        .unwrap();
        let d = dir.display();
        let made = sh(&format!(
            "export GIT_CONFIG_GLOBAL=/dev/null; cd '{d}' && git init -qb main --bare o.git && git init -qb main r && cd r \
             && git config user.name p && git config user.email p@example.invalid && git remote add origin '{d}/o.git' \
             && git commit -q --allow-empty -m uno && git push -qu origin main && git commit -q --allow-empty -m dos \
             && printf '#!/bin/sh\\nsleep 3; exit 1\\n' > .git/hooks/pre-push && chmod +x .git/hooks/pre-push"
        ));
        assert!(made.status.success(), "{made:?}");

        let mut r = Rig::new("lazygit");
        r.ready();
        let tab = r.app.current_tab().unwrap();
        r.text(&format!("cd '{d}/r' && GIT_CONFIG_GLOBAL=/dev/null GIT_EDITOR=vi lazygit --use-config-dir '{d}/cfg'"));
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("lazygit", |r| r.screen().contains("Local branches") && r.screen().contains("dos"));
        r.key(Key::N, Modifiers::COMMAND);
        r.ready();
        let other = r.app.current_tab().unwrap();

        // Un push, aunque falle, no avisa ni enciende el punto.
        r.app.open_tab(tab, &r.ctx.clone());
        r.frame(vec![]);
        r.text("P");
        r.wait("push", |r| r.screen().contains("Pushing"));
        r.app.open_tab(other, &r.ctx.clone());
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            r.frame(vec![]);
            assert_eq!(r.app.agent(&[tab]), None);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(r.app.sent.is_empty() && r.app.alerts.is_empty());
        r.app.open_tab(tab, &r.ctx.clone());
        r.frame(vec![]);
        assert!(r.screen().contains("Error"), "{}", r.screen());
        r.key(Key::Escape, Modifiers::NONE);
        r.wait("error cerrado", |r| !r.screen().contains("─Error─"));

        // Un comando lento que acaba abriendo el editor.
        r.text("X");
        r.wait("comando", |r| r.app.agent(&[tab]) == Some(Agent::Working));
        r.app.open_tab(other, &r.ctx.clone());
        r.wait("aviso del editor", |r| r.app.sent.len() == 1);
        assert!(r.app.sent[0].title.ends_with("lazygit te necesita"), "{}", r.app.sent[0].title);
        assert_eq!((r.app.sent[0].tab, r.app.sent[0].body.as_str()), (tab, "El mensaje del commit está listo para revisar"));
        assert!(r.app.alerts.is_empty());
        // Lazygit y el editor pueden tardar un instante en cerrarse.
        drop(r);
        for _ in 0..20 {
            if std::fs::remove_dir_all(&dir).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    #[test]
    fn all_groups_close_and_open() {
        let mut r = Rig::new("all-groups");
        r.key(Key::N, Modifiers::COMMAND);
        r.ready();
        let ids = r.app.state.visual_order();
        for id in &ids {
            r.app.state.add_group("G".into(), *id);
        }
        r.app.state.groups[0].collapsed = true;
        r.frame(vec![]);
        let button = pos2(190.0 - 20.0 - 72.0, BAR + HEAD / 2.0);
        let closed = |r: &Rig| r.app.state.groups.iter().map(|g| g.collapsed).collect::<Vec<_>>();
        // Con alguno abierto cierra todos; con todos cerrados los abre.
        r.click(button);
        assert_eq!(closed(&r), [true, true]);
        r.click(button);
        assert_eq!(closed(&r), [false, false]);
    }

    #[test]
    fn note_blocks_take_a_language() {
        let mut r = Rig::new("language");
        r.key(Key::N, Modifiers::COMMAND | Modifiers::SHIFT);
        r.frame(vec![]);
        r.text("select 1");
        let tab = r.app.current_tab().unwrap();
        let shown = |r: &mut Rig| {
            r.frame(vec![]);
            egui::Popup::is_any_open(&r.ctx)
        };
        assert!(!shown(&mut r));
        r.key(Key::L, Modifiers::COMMAND);
        assert!(shown(&mut r));
        r.key(Key::Escape, Modifiers::NONE);
        assert!(!shown(&mut r));
        // Tras elegir se sigue escribiendo en el mismo sitio.
        r.key(Key::L, Modifiers::COMMAND);
        r.frame(vec![]);
        let at = r.find("SQL");
        r.click(at);
        assert!(!shown(&mut r));
        r.text("2");
        r.app.notes.get_mut(&tab).unwrap().flush();
        let name = r.app.state.current().unwrap().tabs[0].note.clone().unwrap();
        let file = std::fs::read_to_string(r.path.with_file_name("notas").join(name)).unwrap();
        assert_eq!(file, "∞∞∞sql\nselect 12\n");
    }

    #[test]
    fn a_comment_suggests_commands() {
        let mut r = Rig::new("ask");
        r.ready();
        // Un `claude` de mentira, que además anota lo que le piden.
        let dir = r.path.parent().unwrap().to_path_buf();
        let fake = dir.join("claude");
        let script = "#!/bin/sh\nfor a; do last=$a; done\necho \"$last\" > \"$(dirname \"$0\")/asked\"\n\
            case $last in *lento*) sleep 30;; *chiste*) echo '## No es un comando.'; exit;; esac\n\
            printf 'echo uno ## Primera\\nrm -rf X ## Ojo: borra\\necho \"a ## b\" ## Tercera\\nsobra\\n'\n";
        std::fs::write(&fake, script).unwrap();
        std::fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        r.text(&format!("hash claude='{}'; clear", fake.display()));
        r.key(Key::Enter, Modifiers::NONE);
        std::thread::sleep(Duration::from_millis(300));

        r.text("# listar directorio");
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("opciones", |r| r.screen().contains("› 1  echo uno   Primera"));
        assert!(r.screen().contains("  2  rm -rf X   Ojo: borra") && !r.screen().contains("sobra"));
        assert!(std::fs::read_to_string(dir.join("asked")).unwrap().starts_with("Pedido: listar directorio\n"));
        r.key(Key::ArrowDown, Modifiers::NONE);
        r.wait("bajar", |r| r.screen().contains("› 2  rm"));
        r.key(Key::ArrowUp, Modifiers::NONE);
        r.wait("subir", |r| r.screen().contains("› 1  echo"));
        // Elegir la escribe; hace falta otro Enter para ejecutarla.
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("escrita", |r| r.screen().contains("echo uno") && !r.screen().contains("Primera"));
        assert!(!r.screen().lines().any(|l| l.trim() == "uno"));
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("ejecutada", |r| r.screen().lines().any(|l| l.trim() == "uno"));

        // Cancelar mientras busca deja lo escrito.
        r.text("# lento");
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("busca", |r| r.screen().contains("Buscando comandos"));
        r.key(Key::Escape, Modifiers::NONE);
        r.wait("cancela", |r| !r.screen().contains("Buscando") && r.screen().contains("# lento"));
        r.key(Key::U, Modifiers::CTRL);
        r.text("# chiste");
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("motivo", |r| r.screen().contains("No es un comando."));
    }

    #[test]
    fn saved_servers_open_as_sessions() {
        let mut r = Rig::new("ssh");
        r.ready();
        r.app.hosts = vec![Host { alias: "web-prueba".into(), about: "root@10.0.0.1".into() }];
        // Un `ssh` de mentira en cada consola: nunca sale a la red.
        let dir = r.path.parent().unwrap().to_path_buf();
        let fake = dir.join("ssh");
        std::fs::write(&fake, "#!/bin/sh\necho dentro de $1; read x; echo fuera\n").unwrap();
        std::fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        r.frame(vec![]);
        r.frame(vec![]);
        let command = format!("{} web-prueba", fake.display());
        let before = r.app.state.sessions.len();
        let at = r.find("web-prueba");
        r.frame(vec![Event::PointerMoved(at)]);
        r.button(at, PointerButton::Primary, true);
        // Se cambia el comando antes de que se lance la consola.
        r.app.apply(Action::Connect("web-prueba".into()), &r.ctx.clone());
        let tab = r.app.current_tab().unwrap();
        assert_eq!(r.app.commands.insert(tab, command.clone()).as_deref(), Some("ssh web-prueba"));
        let s = r.app.state.current().unwrap();
        assert_eq!((s.title().as_str(), s.ssh.as_deref()), ("web-prueba", Some("web-prueba")));
        r.wait("entra", |r| r.screen().contains("dentro de web-prueba"));
        r.wait("conectado", |r| r.app.connected(r.app.state.current().unwrap()) == Some(tab));

        // Volver a pedirlo desde otra sesión lleva a la misma.
        let first = r.app.state.sessions[0].id;
        r.app.apply(Action::Select(first), &r.ctx.clone());
        r.app.apply(Action::Connect("web-prueba".into()), &r.ctx.clone());
        assert_eq!((r.app.current_tab(), r.app.state.sessions.len()), (Some(tab), before + 1));

        // Otra consola de la sesión también entra al servidor.
        r.app.apply(Action::NewTab, &r.ctx.clone());
        let second = r.app.current_tab().unwrap();
        assert_eq!(r.app.commands.insert(second, "true".into()).as_deref(), Some("ssh web-prueba"));
        // Un nombre raro no llega a la línea de comandos.
        r.app.apply(Action::Connect("x; rm".into()), &r.ctx.clone());
        assert_eq!(r.app.state.sessions.len(), before + 1);
        // En el buscador no se repite: ya tiene sesión.
        r.key(Key::P, Modifiers::COMMAND | Modifiers::SHIFT);
        r.text("web-prueba");
        r.key(Key::Enter, Modifiers::NONE);
        assert_eq!(r.app.state.current().unwrap().ssh.as_deref(), Some("web-prueba"));
    }

    #[test]
    fn shows_the_files_of_a_server() {
        let mut r = Rig::new("remote-files");
        r.ready();
        let home = r.path.parent().unwrap().join("casa");
        let link = ssh::fake(&home);
        std::fs::create_dir_all(home.join("sitio/dentro")).unwrap();
        std::fs::write(home.join("sitio/app.conf"), "puerto 80").unwrap();
        // Un título como el que pone Ubuntu.
        // La conexión es un `sleep`: nada sale a la red.
        let go = |dir: &str| format!("printf '\\e]0;root@web: {dir}\\a'; ssh -F none -o ProxyCommand='sleep 60' web");
        let session = r.app.state.active.unwrap();
        r.app.state.session_mut(session).unwrap().ssh = Some("web".into());
        r.app.remotes.insert("web".into(), Files::remote(link, &r.ctx));
        r.app.state.files = true;
        let has = |r: &Rig, name: &str| r.labels.iter().any(|l| l.0 == name);
        r.wait("casa", |r| has(r, "sitio") && has(r, "web:casa"));
        r.text(&go("~/sitio"));
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("sigue el cd", |r| has(r, "web:sitio") && has(r, "app.conf") && !has(r, "sitio"));

        let at = r.find("app.conf");
        r.click(at);
        r.click(at);
        r.wait("abre", |r| r.app.editors.len() == 1);
        assert!(r.app.editors[0].0.to_str().unwrap().ends_with("casa/sitio/app.conf"));
        assert!(r.app.editors[0].0.to_str().unwrap().starts_with("web:/"));
        // Una carpeta se pide al abrirla, y al actualizar llega lo nuevo.
        std::fs::write(home.join("sitio/dentro/hondo.txt"), "").unwrap();
        let at = r.find("dentro");
        r.click(at);
        r.wait("carpeta", |r| has(r, "hondo.txt"));
        std::fs::write(home.join("sitio/nuevo.txt"), "").unwrap();
        r.app.remotes.get_mut("web").unwrap().refresh();
        r.wait("actualiza", |r| has(r, "nuevo.txt") && has(r, "hondo.txt"));
        // Al cerrar la sesión se olvida.
        r.app.state.session_mut(session).unwrap().ssh = None;
        r.frame(vec![]);
        assert!(r.app.remotes.is_empty());
    }

    #[test]
    fn images_open_on_click() {
        let mut r = Rig::new("images");
        r.ready();
        // Como Claude: activa el ratón, manda la imagen y pinta 6×3 celdas.
        let script = r#"
import sys
D=[0x305,0x30d,0x30e,0x310,0x312,0x33d]
o="\x1b[?1000h\x1b[?1006h\x1b[2J\x1b[H\x1b_Ga=T,U=1,q=2,i=66051,f=24,s=2,v=1,c=6,r=3,p=1;/wAAAAD/\x1b\\\x1b[38;2;1;2;3m"
for y in range(3): o+="\x1b[%d;3H"%(y+5)+"".join(chr(0x10eeee)+chr(D[y])+chr(D[x]) for x in range(6))
sys.stdout.write(o+"\x1b[m\x1b[12;1Hlis"+"to\n"); sys.stdout.flush()
sys.stdin.readline()
"#;
        let file = r.path.with_file_name("imagen.py");
        std::fs::write(&file, script).unwrap();
        r.text(&format!("python3 -I {}", file.display()));
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("imagen", |r| r.screen().contains("listo"));
        r.frame(vec![]);
        let find = |r: &Rig| {
            let id = r.app.current_tab().unwrap();
            let (cols, lines) = r.app.consoles[&id].terminal.dimensions();
            let inner = r.app.area.shrink2(vec2(10.0, 6.0));
            let cell = vec2((inner.width() / cols as f32).floor(), (inner.height() / lines as f32).floor());
            inner.min + vec2(4.5 * cell.x, 5.5 * cell.y)
        };
        let at = find(&r);
        r.click(at + vec2(300.0, 0.0));
        assert!(r.app.picture.is_none());
        r.click(at);
        r.frame(vec![]);
        assert_eq!(r.app.picture.as_ref().unwrap().size, vec2(2.0, 1.0));
        // Mientras se ve en grande, el teclado no llega a la consola.
        r.key(Key::Escape, Modifiers::NONE);
        r.frame(vec![]);
        assert!(r.app.picture.is_none());
    }

    #[test]
    fn panes_share_a_tab() {
        let mut r = Rig::new("panes");
        r.ready();
        let tab = |r: &Rig| r.app.current_tab().unwrap();
        let units = |r: &Rig| r.app.state.current().unwrap().units();
        let left = tab(&r);
        r.key(Key::D, Modifiers::COMMAND);
        r.ready();
        let right = tab(&r);
        assert_eq!(units(&r), [vec![left, right]]);
        // Se escribe solo en el panel en uso, y los dos siguen a la vista.
        r.text("echo der''echa");
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("derecha", |r| r.screen().contains("\nderecha"));
        assert!(r.app.consoles[&left].terminal.dimensions().0 < 90);
        r.click(TERMINAL - vec2(300.0, 0.0));
        assert_eq!(tab(&r), left);
        r.text("echo izq''uierda");
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("izquierda", |r| r.screen().contains("\nizquierda"));
        assert!(!r.screen().contains("derecha"));
        // ⌥⌘→ y ⌘[ pasan de uno a otro; ⇧⌘D divide hacia abajo.
        let option = Modifiers { alt: true, ..Modifiers::COMMAND };
        r.key(Key::ArrowRight, option);
        assert_eq!(tab(&r), right);
        r.key(Key::OpenBracket, Modifiers::COMMAND);
        assert_eq!(tab(&r), left);
        r.key(Key::D, Modifiers::COMMAND | Modifiers::SHIFT);
        r.ready();
        let below = tab(&r);
        assert_eq!(units(&r), [vec![left, below, right]]);
        // Ampliar muestra uno; moverse los vuelve a mostrar.
        r.key(Key::Enter, Modifiers::COMMAND | Modifiers::SHIFT);
        assert_eq!(r.app.visible(), [below]);
        r.key(Key::ArrowUp, option);
        assert_eq!((tab(&r), r.app.visible().len()), (left, 3));
        // La línea se arrastra.
        let before = r.app.consoles[&right].terminal.dimensions().0;
        let middle = r.app.area.center().x;
        r.drag(pos2(middle, 600.0), pos2(middle - 200.0, 600.0));
        r.frame(vec![]);
        assert!(r.app.consoles[&right].terminal.dimensions().0 > before + 15);
        // Otra pestaña, y volver: sigue en el mismo panel.
        r.key(Key::T, Modifiers::COMMAND);
        r.ready();
        assert_eq!(units(&r).len(), 2);
        r.key(Key::Num1, Modifiers::COMMAND);
        assert_eq!(tab(&r), left);
        // Al reabrir quedan igual.
        let saved = State::load(&r.path);
        assert_eq!(saved.current().unwrap().units(), units(&r));
        // ⌘W cierra solo el panel; al salir su programa, también.
        r.key(Key::W, Modifiers::COMMAND);
        assert_eq!((tab(&r), units(&r)[0].clone()), (below, vec![below, right]));
        r.text("exit");
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("exit", |r| units(r)[0] == [right]);
        assert!(tab(&r) == right && r.app.state.current().unwrap().splits.is_empty());
    }

    #[test]
    fn notes_side_by_side() {
        let mut r = Rig::new("panes-notes");
        r.key(Key::N, Modifiers::COMMAND | Modifiers::SHIFT);
        r.frame(vec![]);
        r.text("una");
        let first = r.app.current_tab().unwrap();
        r.key(Key::D, Modifiers::COMMAND);
        r.frame(vec![]);
        let second = r.app.current_tab().unwrap();
        r.text("dos");
        r.click(TERMINAL - vec2(300.0, 0.0));
        r.frame(vec![]);
        r.text(" más");
        assert_eq!(r.app.current_tab(), Some(first));
        assert_eq!((r.app.notes[&first].texts(), r.app.notes[&second].texts()), (vec!["una más"], vec!["dos"]));
    }

    #[test]
    fn a_ready_update_waits_for_permission() {
        let mut r = Rig::new("updates");
        r.ready();
        let has = |r: &Rig, text: &str| r.labels.iter().find(|l| l.0 == text).map(|l| l.1);
        r.app.updates.set(Status::Ready("9.8.7".into()));
        r.frame(vec![]);
        r.frame(vec![]);
        let row = has(&r, "lpac 9.8.7 está lista").unwrap();
        r.text("sleep 60");
        r.key(Key::Enter, Modifiers::NONE);
        let tab = r.app.current_tab().unwrap();
        r.wait("sleep", |r| r.app.busy(&[tab]) == 1);
        r.click(row);
        r.frame(vec![]);
        r.frame(vec![]);
        assert!(r.app.updates.open && !r.app.quitting);
        // Reiniciar pregunta por lo que corre; cancelar lo deja como estaba.
        let restart = has(&r, "Reiniciar ahora").unwrap();
        r.click(restart);
        r.frame(vec![]);
        r.frame(vec![]);
        assert!(r.app.confirm == Some(Close::App) && r.app.updates.relaunch && !r.app.quitting);
        r.key(Key::Escape, Modifiers::NONE);
        r.frame(vec![]);
        assert!(r.app.confirm.is_none() && !r.app.updates.relaunch && !r.app.quitting);
    }

    #[test]
    fn asks_for_commands_in_any_console() {
        let mut r = Rig::new("ask-box");
        r.ready();
        let dir = r.path.parent().unwrap().to_path_buf();
        let fake = dir.join("claude");
        let script = "#!/bin/sh\nfor a; do case $a in Conviertes*) echo \"$a\" > \"$(dirname \"$0\")/rules\";; esac; last=$a; done\n\
            echo \"$last\" > \"$(dirname \"$0\")/asked\"\nprintf 'echo uno ## Primera\\necho dos ## Ojo: segunda\\n'\n";
        std::fs::write(&fake, script).unwrap();
        std::fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        r.app.claude = Some(fake);
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
        let has = |r: &Rig, name: &str| r.labels.iter().any(|l| l.0 == name);

        r.key(Key::I, Modifiers::COMMAND);
        r.frame(vec![]);
        r.text("ver algo");
        assert!(!r.screen().contains("ver algo"));
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("opciones", |r| has(r, "echo uno") && has(r, "Ojo: segunda"));
        assert!(read("asked").starts_with("Pedido: ver algo\n") && read("rules").contains("macOS"));
        r.key(Key::ArrowDown, Modifiers::NONE);
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("escrito", |r| r.app.ask.is_none() && r.screen().contains("echo dos"));
        assert!(!r.screen().lines().any(|l| l.trim() == "dos"));
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("ejecutado", |r| r.screen().lines().any(|l| l.trim() == "dos"));

        // Dentro de un ssh pide comandos para ese sistema.
        let session = r.app.state.active.unwrap();
        r.app.state.session_mut(session).unwrap().ssh = Some("web".into());
        r.app.systems.lock().unwrap().insert("web".into(), "Ubuntu 24.04 LTS".into());
        r.text("ssh -F none -o ProxyCommand='sleep 60' web");
        r.key(Key::Enter, Modifiers::NONE);
        let tab = r.app.current_tab().unwrap();
        r.wait("ssh", |r| r.app.consoles[&tab].terminal.is_remote());
        r.key(Key::I, Modifiers::COMMAND);
        r.frame(vec![]);
        r.text("otra cosa");
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("opciones", |r| has(r, "echo uno"));
        assert!(read("rules").contains("servidor con Ubuntu 24.04 LTS") && !read("rules").contains("macOS"));
        assert_eq!(read("asked"), "Pedido: otra cosa\n");
        r.key(Key::Escape, Modifiers::NONE);
        r.frame(vec![]);
        assert!(r.app.ask.is_none());

        // La lista de atajos se abre desde el menú y Esc la cierra.
        r.app.notices.0.send((0, Notice::Hotkeys)).unwrap();
        r.frame(vec![]);
        r.frame(vec![]);
        assert!(r.app.hotkeys && has(&r, "⌘I"));
        r.key(Key::Escape, Modifiers::NONE);
        r.frame(vec![]);
        assert!(!r.app.hotkeys);
    }

    #[test]
    fn notes_export_as_text() {
        let mut r = Rig::new("export");
        r.key(Key::N, Modifiers::COMMAND | Modifiers::SHIFT);
        r.frame(vec![]);
        let (session, first) = (r.app.state.active.unwrap(), r.app.current_tab().unwrap());
        assert!(r.app.exported(Item::Tab(first)).is_none() && r.app.exported(Item::Session(session)).is_none());
        r.text("Compras");
        r.key(Key::Enter, Modifiers::COMMAND);
        r.text("pan");
        r.key(Key::T, Modifiers::COMMAND);
        r.text("Ideas");
        let one = "Compras\n\n----------\n\npan\n";
        assert_eq!(r.app.exported(Item::Tab(first)), Some(("Compras.txt".into(), one.into())));
        r.app.state.session_mut(session).unwrap().name = Some("Casa".into());
        let all = format!("Compras\n=======\n\n{one}\n\nIdeas\n=====\n\nIdeas\n");
        assert_eq!(r.app.exported(Item::Session(session)), Some(("Casa.txt".into(), all)));
    }

    #[test]
    fn idle_app_does_not_repaint() {
        let mut r = Rig::new("idle");
        r.ready();
        let settle = Instant::now();
        while settle.elapsed() < Duration::from_secs(2) {
            r.frame(vec![]);
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!r.ctx.has_requested_repaint(), "{:?}", r.ctx.repaint_causes());
    }

    #[test]
    fn palette_finds_sessions_and_does_not_type_in_the_shell() {
        let mut r = Rig::new("palette");
        r.key(Key::N, Modifiers::COMMAND);
        let ids = r.app.state.visual_order();
        r.app.state.session_mut(ids[0]).unwrap().name = Some("Diseño".into());
        r.app.state.session_mut(ids[1]).unwrap().name = Some("Otra".into());
        r.ready();
        r.key(Key::P, Modifiers::COMMAND | Modifiers::SHIFT);
        assert!(r.app.palette.is_some());
        r.text("diseno");
        r.key(Key::Enter, Modifiers::NONE);
        assert!(r.app.palette.is_none());
        assert_eq!(r.app.state.active, Some(ids[0]));
        r.key(Key::P, Modifiers::COMMAND | Modifiers::SHIFT);
        r.key(Key::Escape, Modifiers::NONE);
        assert!(r.app.palette.is_none());
        r.app.state.active = Some(ids[1]);
        r.frame(vec![]);
        assert!(!r.screen().contains("diseno"));
        // La P mayúscula se sigue pudiendo escribir.
        r.key(Key::P, Modifiers::SHIFT);
        r.text("P-ok");
        r.wait("P", |r| r.app.palette.is_none() && r.screen().contains("P-ok"));
    }

    #[test]
    fn quick_switch_between_sessions() {
        let mut r = Rig::new("switch");
        r.key(Key::N, Modifiers::COMMAND);
        r.key(Key::N, Modifiers::COMMAND);
        r.ready();
        let ids = r.app.state.visual_order();
        assert_eq!(r.app.state.active, Some(ids[2]));
        let press = |r: &mut Rig, key, modifiers: Modifiers| {
            for pressed in [true, false] {
                let event = Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
                r.frame_with(vec![event], modifiers);
            }
        };
        // Un toque va y vuelve entre las dos últimas.
        for expected in [1, 2, 1, 2] {
            r.key(Key::Q, Modifiers::CTRL);
            assert_eq!(r.app.state.active, Some(ids[expected]));
        }
        // Sostenido avanza por las recientes, y solo cambia al soltar.
        press(&mut r, Key::Q, Modifiers::CTRL);
        press(&mut r, Key::Q, Modifiers::CTRL);
        assert_eq!(r.app.state.active, Some(ids[2]));
        r.frame(vec![]);
        assert_eq!(r.app.state.active, Some(ids[0]));
        assert_eq!(r.app.state.recents(), [ids[0], ids[2], ids[1]]);
        // Escape lo cancela.
        press(&mut r, Key::Q, Modifiers::CTRL);
        press(&mut r, Key::Escape, Modifiers::CTRL);
        r.frame(vec![]);
        assert_eq!(r.app.state.active, Some(ids[0]));
        // Directo por número; uno que no existe no hace nada.
        r.key(Key::Num2, Modifiers::CTRL);
        assert_eq!(r.app.state.active, Some(ids[1]));
        r.key(Key::Num9, Modifiers::CTRL);
        assert_eq!(r.app.state.active, Some(ids[1]));
        // Una sesión cerrada sale de las recientes.
        r.app.state.remove_session(ids[0]);
        r.key(Key::Q, Modifiers::CTRL);
        assert_eq!(r.app.state.active, Some(ids[2]));
        // Los números cuentan solo lo que se ve.
        let group = r.app.state.add_group("G".into(), ids[1]);
        r.app.state.groups.iter_mut().find(|g| g.id == group).unwrap().collapsed = true;
        assert_eq!(r.app.state.visible_order(), [ids[2]]);
    }

    #[test]
    fn palette_finds_text_inside_notes() {
        let mut r = Rig::new("find-notes");
        r.key(Key::N, Modifiers::COMMAND | Modifiers::SHIFT);
        r.frame(vec![]);
        let note = r.app.current_tab().unwrap();
        r.text("Lista");
        r.key(Key::Enter, Modifiers::COMMAND);
        for i in 0..80 {
            r.text(&format!("relleno {i}"));
            r.key(Key::Enter, Modifiers::NONE);
        }
        r.text("la contraseña del módem");
        r.key(Key::Enter, Modifiers::COMMAND);
        r.text("fin");
        r.key(Key::N, Modifiers::COMMAND);
        r.ready();
        assert_ne!(r.app.current_tab(), Some(note));
        r.key(Key::P, Modifiers::COMMAND | Modifiers::SHIFT);
        r.text("modem");
        r.key(Key::Enter, Modifiers::NONE);
        r.frame(vec![]);
        r.frame(vec![]);
        assert_eq!(r.app.current_tab(), Some(note));
        // Queda seleccionado: lo que se escriba lo reemplaza.
        r.text("router");
        let texts = r.app.notes[&note].texts();
        assert!(texts[1].ends_with("la contraseña del router"), "{texts:?}");
        assert_eq!((texts[0], texts[2]), ("Lista", "fin"));
    }

    #[test]
    fn explorer_follows_the_shell_and_opens_the_editor() {
        let mut r = Rig::new("files");
        r.ready();
        let dir = std::fs::canonicalize(r.path.parent().unwrap()).unwrap().join("proyecto");
        std::fs::create_dir_all(dir.join("carpeta")).unwrap();
        std::fs::write(dir.join("carpeta/dentro.txt"), "hola\n").unwrap();
        r.key(Key::B, Modifiers::COMMAND | Modifiers::SHIFT);
        assert!(r.app.state.files);
        r.text(&format!("cd {}", dir.display()));
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("cd", |r| r.app.state.current().unwrap().tabs[0].cwd == dir);

        // Un clic despliega la carpeta; doble clic abre el archivo.
        let file_row = |n: f32| pos2(1200.0 - 100.0, 34.0 + 3.0 + 22.0 * n + 11.0);
        r.click(file_row(0.0));
        r.frame(vec![]);
        std::thread::sleep(Duration::from_millis(700));
        r.click(file_row(1.0));
        assert!(r.app.editors.is_empty(), "un solo clic no abre");
        r.click(file_row(1.0));
        r.frame(vec![]);
        assert_eq!(r.app.editors.len(), 1);
        assert_eq!(r.app.editors[0].0, dir.join("carpeta/dentro.txt"));
    }

    #[test]
    fn reopening_brings_running_programs_back() {
        let mut r = Rig::new("reopen");
        r.ready();
        // `tail -f` se relanza solo; `sleep` queda escrito; ambos en su carpeta.
        r.text("cd /usr/lib");
        r.key(Key::Enter, Modifiers::NONE);
        r.text("tail -f /dev/null");
        r.key(Key::Enter, Modifiers::NONE);
        let line = |r: &Rig, i: usize| {
            r.app.state.current().and_then(|s| s.tabs.get(i)?.run.clone()).map(|run| run.line)
        };
        r.wait("tail", |r| line(r, 0).as_deref() == Some("tail -f /dev/null"));
        r.key(Key::T, Modifiers::COMMAND);
        r.ready();
        r.text("sleep 77");
        r.key(Key::Enter, Modifiers::NONE);
        r.wait("sleep", |r| line(r, 1).as_deref() == Some("sleep 77"));

        // Cerrar y volver a abrir leyendo el archivo guardado.
        let saved = State::load(&r.path);
        r.ctx = egui::Context::default();
        r.app = App::new(&r.ctx, saved, r.path.clone());
        r.start = Instant::now();
        r.wait("escrito", |r| r.screen().contains("sleep 77"));
        // La pestaña del tail no se ha visto y aun así ya está corriendo.
        let first = r.app.state.current().unwrap().tabs[0].id;
        r.wait("tail otra vez", |r| r.app.busy(&[first]) == 1);
        let second = r.app.current_tab().unwrap();
        assert_eq!(r.app.busy(&[second]), 0, "lo dudoso no se ejecuta solo");
        r.wait("nota", |r| r.app.state.current().unwrap().tabs[0].cwd == Path::new("/usr/lib"));
        assert_eq!(line(&r, 1).as_deref(), Some("sleep 77"));
    }
}
