//! Una consola: proceso en un PTY + emulador de Alacritty.

use std::cell::Cell;
use std::collections::HashMap;
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use std::{io, mem};

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::Rgb;
use eframe::egui;

use crate::agent::{self, Agent};
use crate::lazygit::{self, Look};
use crate::model::Id;
use crate::restore::{self, Hooks, Resume, Running};
use crate::theme;

const SCROLLBACK: usize = 5_000;
const POLL_DELAY: Duration = Duration::from_millis(300);
/// Cada cuánto se revisa si un agente que trabaja ya terminó.
const AGENT_DELAY: Duration = Duration::from_secs(1);
/// Cuánto lleva escribiendo sin parar un agente callado para darlo por ocupado.
const STREAK: Duration = Duration::from_millis(1500);

/// Avisos de una consola que la interfaz debe atender.
pub enum Notice {
    Title(Option<String>, Option<Agent>),
    Bell,
    Copy(String),
    /// Clic en la notificación de esta pestaña.
    Open,
    /// «Salir» en el menú de la app; no depende de la consola.
    Quit,
    Exit,
}

struct Shared {
    id: Id,
    ctx: egui::Context,
    notices: Sender<(Id, Notice)>,
    /// Solo la consola en pantalla provoca repintados.
    visible: AtomicBool,
    /// Hubo salida desde la última consulta de proceso y carpeta.
    active: AtomicBool,
    size: Mutex<WindowSize>,
    pty: OnceLock<EventLoopSender>,
    /// Último título avisado, para no repintar con cada paso de su animación.
    title: Mutex<(Option<String>, Option<Agent>)>,
}

#[derive(Clone)]
pub struct Listener(Arc<Shared>);

impl Listener {
    fn reply(&self, text: String) {
        if let Some(pty) = self.0.pty.get() {
            let _ = pty.send(Msg::Input(text.into_bytes().into()));
        }
    }

    fn title(&self, title: Option<&str>) {
        let (agent, text) = agent::split_title(title.unwrap_or(""));
        let new = (Some(text.to_owned()).filter(|t| !t.is_empty()), agent);
        let mut last = self.0.title.lock().unwrap();
        if *last != new {
            last.clone_from(&new);
            self.notice(Notice::Title(new.0, new.1));
        }
    }

    fn notice(&self, notice: Notice) {
        let _ = self.0.notices.send((self.0.id, notice));
        self.0.ctx.request_repaint();
    }
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        match event {
            Event::Wakeup => {
                self.0.active.store(true, Ordering::Relaxed);
                if self.0.visible.load(Ordering::Relaxed) {
                    self.0.ctx.request_repaint();
                }
            },
            Event::PtyWrite(text) => self.reply(text),
            Event::ColorRequest(index, format) => {
                let c = theme::indexed(index);
                self.reply(format(Rgb { r: c.r(), g: c.g(), b: c.b() }));
            },
            Event::TextAreaSizeRequest(format) => {
                let size = *self.0.size.lock().unwrap();
                self.reply(format(size));
            },
            Event::Title(title) => self.title(Some(&title)),
            Event::ResetTitle => self.title(None),
            Event::ClipboardStore(_, text) => self.notice(Notice::Copy(text)),
            Event::Bell => self.notice(Notice::Bell),
            Event::Exit => self.notice(Notice::Exit),
            _ => {},
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Size {
    cols: usize,
    lines: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.lines
    }

    fn screen_lines(&self) -> usize {
        self.lines
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

pub struct Terminal {
    pub term: Arc<FairMutex<Term<Listener>>>,
    shared: Arc<Shared>,
    pty: EventLoopSender,
    master: OwnedFd,
    shell_pid: i32,
    shell_name: String,
    size: Size,
    title: Option<String>,
    program: Option<String>,
    /// Estado del agente según su título.
    title_agent: Option<Agent>,
    /// Estado que registra Claude Code; `None` si no es Claude.
    claude: Option<Option<Agent>>,
    /// Lo mismo para lazygit; `None` si no es lazygit.
    lazygit: Option<Lazygit>,
    /// Desde cuándo escribe sin pausa, y si eso cuenta como trabajar.
    streak: Option<Instant>,
    chatty: bool,
    typed: Cell<Option<Instant>>,
    /// La próxima consulta se debe a que hubo salida.
    burst: bool,
    /// Próxima consulta pendiente; `None` si no ha habido actividad.
    poll_at: Option<Instant>,
    /// Archivo donde el shell anota el comando en curso.
    note: PathBuf,
}

struct Lazygit {
    pid: i32,
    /// Ya mostró su interfaz: antes de eso solo está arrancando.
    started: bool,
    working: bool,
    /// Hay algo por responder, aunque lo haya abierto la persona.
    open: bool,
    /// Lo que pide, si apareció sin que la persona lo abriera.
    need: Option<String>,
}

/// Lo que se averigua en cada consulta.
pub struct Status {
    pub cwd: Option<PathBuf>,
    /// `None` si el shell aún no ha dicho nada; `Some(None)` si está libre.
    pub run: Option<Option<Running>>,
}

impl Terminal {
    pub fn spawn(
        id: Id,
        cwd: &Path,
        ctx: &egui::Context,
        notices: Sender<(Id, Notice)>,
        hooks: &Hooks,
        resume: Option<Resume>,
        (cols, lines): (usize, usize),
    ) -> io::Result<Self> {
        let size = Size { cols, lines };
        let window =
            WindowSize { num_lines: lines as u16, num_cols: cols as u16, cell_width: 8, cell_height: 16 };

        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        let shell_name = shell.rsplit('/').next().unwrap_or("sh").to_owned();
        let mut env = HashMap::from([
            ("TERM".to_owned(), "xterm-256color".to_owned()),
            ("COLORTERM".to_owned(), "truecolor".to_owned()),
            ("TERM_PROGRAM".to_owned(), "lpac".to_owned()),
            ("TERM_PROGRAM_VERSION".to_owned(), env!("CARGO_PKG_VERSION").to_owned()),
        ]);
        if hooks.quiet {
            env.insert("CLAUDE_NOTIFIER_TEST_SUPPRESS_NOTIFY".into(), "1".into());
        }
        // Abierta desde Finder no hay locale y se romperían los acentos.
        if ["LC_ALL", "LC_CTYPE", "LANG"].iter().all(|v| std::env::var_os(v).is_none()) {
            env.insert("LANG".into(), "en_US.UTF-8".into());
        }
        let note = hooks.note(id);
        let _ = std::fs::remove_file(&note);
        if shell_name == "zsh" {
            if let Some(original) = std::env::var_os("ZDOTDIR") {
                env.insert("ELEPE_ZDOTDIR".into(), original.to_string_lossy().into_owned());
            }
            env.insert("ZDOTDIR".into(), hooks.zdotdir.to_string_lossy().into_owned());
            env.insert("ELEPE_RUN".into(), note.to_string_lossy().into_owned());
            if let Some(resume) = resume {
                env.insert("ELEPE_LINE".into(), resume.line);
                if resume.go {
                    env.insert("ELEPE_GO".into(), "1".into());
                }
            }
        }
        let cwd = if cwd.is_dir() { Some(cwd.to_path_buf()) } else { dirs::home_dir() };
        let options = tty::Options {
            shell: Some(tty::Shell::new(shell, vec!["-l".into()])),
            working_directory: cwd,
            drain_on_exit: true,
            env,
        };
        let pty = tty::new(&options, window, id)?;
        let shell_pid = pty.child().id() as i32;
        // Copia propia del extremo maestro, para consultar qué está corriendo.
        let master = pty.file().try_clone()?.into();

        let shared = Arc::new(Shared {
            id,
            ctx: ctx.clone(),
            notices,
            visible: AtomicBool::new(true),
            active: AtomicBool::new(true),
            size: Mutex::new(window),
            pty: OnceLock::new(),
            title: Mutex::default(),
        });
        let listener = Listener(shared.clone());
        let config = Config { scrolling_history: SCROLLBACK, ..Config::default() };
        let term = Arc::new(FairMutex::new(Term::new(config, &size, listener.clone())));
        let events = EventLoop::new(term.clone(), listener, pty, true, false)?;
        let sender = events.channel();
        let _ = shared.pty.set(sender.clone());
        events.spawn();

        Ok(Self {
            term,
            shared,
            pty: sender,
            master,
            shell_pid,
            shell_name,
            size,
            title: None,
            program: None,
            title_agent: None,
            claude: None,
            lazygit: None,
            streak: None,
            chatty: false,
            typed: Cell::new(None),
            burst: false,
            poll_at: None,
            note,
        })
    }

    pub fn write(&self, bytes: impl Into<Vec<u8>>) {
        let bytes = bytes.into();
        if !bytes.is_empty() {
            self.typed.set(Some(Instant::now()));
            let _ = self.pty.send(Msg::Input(bytes.into()));
        }
    }

    pub fn set_visible(&self, visible: bool) {
        self.shared.visible.store(visible, Ordering::Relaxed);
    }

    pub fn resize(&mut self, cols: usize, lines: usize, cell_width: u16, cell_height: u16) {
        let size = Size { cols: cols.max(2), lines: lines.max(1) };
        if size == self.size {
            return;
        }
        self.size = size;
        let window = WindowSize {
            num_lines: size.lines as u16,
            num_cols: size.cols as u16,
            cell_width,
            cell_height,
        };
        *self.shared.size.lock().unwrap() = window;
        self.term.lock().resize(size);
        let _ = self.pty.send(Msg::Resize(window));
    }

    pub fn dimensions(&self) -> (usize, usize) {
        (self.size.cols, self.size.lines)
    }

    pub fn set_title(&mut self, title: Option<String>, agent: Option<Agent>) {
        self.title = title;
        self.title_agent = agent;
    }

    /// Qué hace el agente de IA de esta consola, si hay uno activo.
    pub fn agent(&self) -> Option<Agent> {
        self.program.as_ref()?;
        if let Some(l) = &self.lazygit {
            return if l.need.is_some() { Some(Agent::Waiting) } else { l.working.then_some(Agent::Working) };
        }
        self.claude.unwrap_or(self.title_agent.or(self.chatty.then_some(Agent::Working)))
    }

    /// Nombre del agente, o del programa en curso; `None` si no corre nada.
    pub fn is_lazygit(&self) -> bool {
        self.lazygit.is_some()
    }

    /// Lo que pide lazygit.
    pub fn need(&self) -> Option<&str> {
        self.lazygit.as_ref()?.need.as_deref()
    }

    pub fn agent_name(&self) -> Option<&str> {
        let program = self.program.as_deref()?;
        Some(match program {
            _ if self.claude.is_some() => "Claude",
            "codex" => "Codex",
            "opencode" => "opencode",
            other => other,
        })
    }

    /// Texto automático de la pestaña.
    pub fn label(&self) -> &str {
        match &self.program {
            Some(program) => self.title.as_deref().unwrap_or(program),
            None => &self.shell_name,
        }
    }

    /// Un momento después de cada ráfaga de salida consulta qué corre y en qué
    /// carpeta está el shell. Sin actividad no hace nada, ni despierta la app.
    pub fn poll(&mut self) -> Option<Status> {
        let soon = Instant::now() + POLL_DELAY;
        if self.shared.active.swap(false, Ordering::Relaxed) && !self.burst {
            self.burst = true;
            self.poll_at = Some(self.poll_at.map_or(soon, |at| at.min(soon)));
            self.shared.ctx.request_repaint_after(POLL_DELAY);
        }
        let wait = self.poll_at?.saturating_duration_since(Instant::now());
        if !wait.is_zero() {
            self.shared.ctx.request_repaint_after(wait);
            return None;
        }
        self.poll_at = None;
        let burst = mem::take(&mut self.burst);
        let status = self.refresh();
        self.track_output(burst);
        // El fin del trabajo puede no traer más salida: se vuelve a mirar.
        let watched = self.claude.is_some() || self.lazygit.is_some() || self.program.as_deref().is_some_and(agent::is_silent);
        if watched && (burst || self.agent() == Some(Agent::Working)) {
            self.poll_at = Some(Instant::now() + AGENT_DELAY);
            self.shared.ctx.request_repaint_after(AGENT_DELAY);
        }
        Some(status)
    }

    /// Un agente callado trabaja si lleva un rato escribiendo sin pausa y no es
    /// el eco de lo que hace la persona.
    fn look_at_lazygit(&mut self, pid: Option<i32>) {
        /// Una ventana que sale tanto después de la última tecla salió sola.
        const ALONE: Duration = Duration::from_secs(2);
        let Some(pid) = pid.filter(|_| self.program.as_deref() == Some("lazygit")) else {
            self.lazygit = None;
            return;
        };
        let before = self.lazygit.take().filter(|l| l.pid == pid);
        let (lines, tui) = {
            let term = self.term.lock();
            let grid = term.grid();
            let row = |y: usize| (0..grid.columns()).map(|x| grid[Line(y as i32)][Column(x)].c).collect::<String>();
            ((0..grid.screen_lines()).map(row).collect::<Vec<_>>(), term.mode().contains(TermMode::ALT_SCREEN))
        };
        let started = tui || before.as_ref().is_some_and(|l| l.started);
        let look = if started { lazygit::look(&lines, tui, &descendants(pid)) } else { Look::Idle };
        let need = match (&look, before) {
            (Look::Needs(text), Some(b)) => {
                let alone = !self.shared.visible.load(Ordering::Relaxed)
                    || self.typed.get().is_none_or(|t| t.elapsed() >= ALONE);
                (b.need.is_some() || b.working || (!b.open && alone)).then(|| text.clone())
            },
            _ => None,
        };
        let (working, open) = (look == Look::Working, matches!(look, Look::Needs(_)));
        self.lazygit = Some(Lazygit { pid, started, working, open, need });
    }

    fn track_output(&mut self, burst: bool) {
        if !burst || !self.program.as_deref().is_some_and(agent::is_silent) {
            self.streak = None;
            self.chatty = false;
            return;
        }
        if self.typed.get().is_some_and(|t| t.elapsed() < STREAK) {
            self.streak = None;
        } else if self.streak.get_or_insert_with(Instant::now).elapsed() >= STREAK {
            self.chatty = true;
        }
    }

    fn refresh(&mut self) -> Status {
        let pid = self.foreground();
        self.program = pid.map(|pid| process_name(pid).unwrap_or_else(|| "…".into()));
        self.claude = pid.and_then(agent::claude);
        self.look_at_lazygit(pid);
        if pid.is_none() {
            self.title_agent = None;
        }
        let run = std::fs::read_to_string(&self.note).ok().map(|note| {
            Running::parse(&note, pid.and_then(restore::claude_session))
        });
        Status { cwd: process_cwd(self.shell_pid), run }
    }

    /// Proceso en primer plano distinto del shell, si lo hay.
    fn foreground(&self) -> Option<i32> {
        let pid = unsafe { libc::tcgetpgrp(self.master.as_raw_fd()) };
        (pid > 0 && pid != self.shell_pid).then_some(pid)
    }

    /// Grupo en primer plano, si `pid` es parte de él. Si ahí hay un agente de IA
    /// no se devuelve: interrumpirlo sería detener al agente.
    pub fn foreground_group(&self, pid: i32) -> Option<i32> {
        let group = self.foreground().filter(|group| unsafe { libc::getpgid(pid) } == *group)?;
        (!process_path(group).is_some_and(|path| crate::servers::is_agent(&path))).then_some(group)
    }

    pub fn shell_pid(&self) -> i32 {
        self.shell_pid
    }

    pub fn is_busy(&self) -> bool {
        self.foreground().is_some()
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.pty.send(Msg::Shutdown);
        let _ = std::fs::remove_file(&self.note);
    }
}

#[cfg(target_os = "macos")]
pub fn process_cwd(pid: i32) -> Option<PathBuf> {
    use std::ffi::{CStr, OsStr};
    use std::os::unix::ffi::OsStrExt;
    unsafe {
        let mut info: libc::proc_vnodepathinfo = mem::zeroed();
        let size = mem::size_of_val(&info) as i32;
        let read =
            libc::proc_pidinfo(pid, libc::PROC_PIDVNODEPATHINFO, 0, (&raw mut info).cast(), size);
        if read != size {
            return None;
        }
        let path = CStr::from_ptr((&raw const info.pvi_cdir.vip_path).cast());
        (!path.is_empty()).then(|| PathBuf::from(OsStr::from_bytes(path.to_bytes())))
    }
}

/// Nombres de los programas que lanzó un proceso, y los que lanzaron ellos.
#[cfg(target_os = "macos")]
fn descendants(pid: i32) -> Vec<String> {
    let mut pids = vec![pid];
    let mut at = 0;
    while at < pids.len() && pids.len() < 200 {
        let mut buf = [0i32; 64];
        let size = mem::size_of_val(&buf) as i32;
        let count = unsafe { libc::proc_listchildpids(pids[at], buf.as_mut_ptr().cast(), size) };
        let found = buf.iter().take(count.max(0) as usize).copied().filter(|p| *p > 0);
        pids.extend(found.filter(|p| !pids.contains(p)).collect::<Vec<_>>());
        at += 1;
    }
    pids[1..].iter().filter_map(|p| process_name(*p)).collect()
}

#[cfg(not(target_os = "macos"))]
fn descendants(_pid: i32) -> Vec<String> {
    vec![]
}

#[cfg(target_os = "macos")]
pub fn process_path(pid: i32) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let mut buf = vec![0u8; 4096];
    let len = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    buf.truncate(usize::try_from(len).ok().filter(|len| *len > 0)?);
    Some(PathBuf::from(std::ffi::OsString::from_vec(buf)))
}

#[cfg(target_os = "macos")]
pub fn parent_pid(pid: i32) -> Option<i32> {
    unsafe {
        let mut info: libc::proc_bsdshortinfo = mem::zeroed();
        let size = mem::size_of_val(&info) as i32;
        let read = libc::proc_pidinfo(pid, libc::PROC_PIDT_SHORTBSDINFO, 0, (&raw mut info).cast(), size);
        (read == size).then_some(info.pbsi_ppid as i32)
    }
}

#[cfg(target_os = "macos")]
fn process_name(pid: i32) -> Option<String> {
    let mut buf = [0u8; 256];
    let len = unsafe { libc::proc_name(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    (len > 0).then(|| String::from_utf8_lossy(&buf[..len as usize]).into_owned())
}

#[cfg(not(target_os = "macos"))]
pub fn process_cwd(pid: i32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

#[cfg(not(target_os = "macos"))]
pub fn process_path(pid: i32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/exe")).ok()
}

#[cfg(not(target_os = "macos"))]
pub fn parent_pid(pid: i32) -> Option<i32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit(')').next()?.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(not(target_os = "macos"))]
fn process_name(pid: i32) -> Option<String> {
    std::fs::read_to_string(format!("/proc/{pid}/comm")).ok().map(|s| s.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::index::{Column, Line, Point};
    use std::sync::mpsc;

    fn spawn(name: &str, id: Id, cwd: &str, resume: Option<Resume>) -> (Terminal, mpsc::Receiver<(Id, Notice)>) {
        let (tx, rx) = mpsc::channel();
        let dir = std::env::temp_dir().join(format!("elepe-term-{name}-{}", std::process::id()));
        let hooks = Hooks::install(&dir).unwrap();
        let ctx = egui::Context::default();
        (Terminal::spawn(id, Path::new(cwd), &ctx, tx, &hooks, resume, (80, 24)).unwrap(), rx)
    }

    fn wait(what: &str, mut ok: impl FnMut() -> bool) {
        let start = Instant::now();
        while !ok() {
            assert!(start.elapsed() < Duration::from_secs(15), "tiempo agotado: {what}");
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    fn screen(t: &Terminal) -> String {
        let term = t.term.lock();
        let end = Point::new(Line(term.screen_lines() as i32 - 1), Column(term.columns() - 1));
        term.bounds_to_string(Point::new(Line(0), Column(0)), end)
    }

    #[test]
    fn runs_a_shell_end_to_end() {
        let (mut t, rx) = spawn("shell", 7, "/private/tmp", None);
        t.resize(100, 30, 8, 16);

        t.write("echo sum-$((20+22)) $(tput cols) ñandú\r");
        wait("salida", || screen(&t).contains("sum-42 100 ñandú"));

        t.write("cd /usr/lib && sleep 30\r");
        wait("proceso", || t.is_busy());
        let status = t.refresh();
        assert_eq!(status.cwd.as_deref(), Some(Path::new("/usr/lib")));
        assert_eq!(status.run.flatten().unwrap().line, "cd /usr/lib && sleep 30");
        assert_eq!(t.label(), "sleep");

        t.write("\x03");
        wait("ctrl-c", || !t.is_busy());
        wait("libre", || matches!(t.refresh().run, Some(None)));
        t.write("echo zd=[$ZDOTDIR][$ELEPE_RUN]\r");
        wait("entorno limpio", || screen(&t).contains("zd=[][]"));
        t.write("exit\r");
        wait("salir", || rx.try_iter().any(|(id, n)| id == 7 && matches!(n, Notice::Exit)));
    }

    #[test]
    fn resumes_or_leaves_the_command_typed() {
        let resume = |line: &str, go| Some(Resume { line: line.into(), go });
        let (mut t, _rx) = spawn("go", 1, "/", resume("echo 'á b' $((6*7)); sleep 30", true));
        wait("relanzado", || t.is_busy() && screen(&t).contains("á b 42"));
        assert_eq!(t.refresh().run.flatten().unwrap().line, "echo 'á b' $((6*7)); sleep 30");

        let (mut t, _rx) = spawn("typed", 2, "/", resume("echo $((6*7))", false));
        wait("escrito", || screen(&t).contains("echo $((6*7))"));
        std::thread::sleep(Duration::from_millis(300));
        assert!(!screen(&t).contains("42"));
        // Sin decidir todavía, el comando pendiente no se olvida.
        assert!(t.refresh().run.is_none());
        t.write("\r");
        wait("enter", || screen(&t).contains("42"));
    }

    #[test]
    fn dropping_kills_the_shell() {
        let (t, _rx) = spawn("drop", 1, "/", None);
        let pid = t.shell_pid;
        wait("arranque", || !screen(&t).trim().is_empty());
        drop(t);
        wait("cierre", || unsafe { libc::kill(pid, 0) } != 0);
    }
}
