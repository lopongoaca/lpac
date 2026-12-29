//! Servidores que escuchan en este Mac: en qué puerto y de qué proyecto son.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui::Context;

use crate::model::folder_name;
use crate::terminal::{parent_pid, process_cwd, process_path};

/// Cada cuánto se revisa, con la ventana al frente y sin ella.
const FRONT: Duration = Duration::from_secs(4);
const BACK: Duration = Duration::from_secs(10);
/// De aquí en adelante los puertos los reparte el sistema: suelen ser internos.
const EPHEMERAL: u16 = 49152;

#[derive(Clone, PartialEq, Debug)]
pub struct Server {
    pub port: u16,
    /// El proceso y sus antecesores; entre ellos está el shell de su consola.
    pub family: Vec<i32>,
    pub program: String,
    pub cwd: PathBuf,
    pub project: String,
}

impl Server {
    pub fn pid(&self) -> i32 {
        self.family[0]
    }
}

/// Lista al día, mantenida por un hilo aparte. Solo repinta si algo cambia.
#[derive(Default)]
pub struct Servers {
    list: Arc<Mutex<Vec<Server>>>,
    /// Proceso y puerto de los que se están deteniendo.
    stopping: Arc<Mutex<HashSet<(i32, u16)>>>,
    front: Arc<AtomicBool>,
    poke: Option<Sender<()>>,
}

impl Servers {
    pub fn watch(ctx: &Context) -> Self {
        let (tx, rx) = channel();
        let servers = Self { poke: Some(tx), ..Self::default() };
        let (list, front, ctx) = (servers.list.clone(), servers.front.clone(), ctx.clone());
        std::thread::spawn(move || {
            loop {
                let new = scan();
                let changed = {
                    let mut list = list.lock().unwrap();
                    let changed = *list != new;
                    *list = new;
                    changed
                };
                if changed {
                    ctx.request_repaint();
                }
                let pause = if front.load(Ordering::Relaxed) { FRONT } else { BACK };
                if let Err(std::sync::mpsc::RecvTimeoutError::Disconnected) = rx.recv_timeout(pause) {
                    return;
                }
            }
        });
        servers
    }

    /// Al volver a la ventana se revisa de inmediato.
    pub fn set_front(&self, front: bool) {
        if front && !self.front.swap(front, Ordering::Relaxed) {
            if let Some(poke) = &self.poke {
                let _ = poke.send(());
            }
        } else {
            self.front.store(front, Ordering::Relaxed);
        }
    }

    pub fn is_stopping(&self, server: &Server) -> bool {
        self.stopping.lock().unwrap().contains(&(server.pid(), server.port))
    }

    /// Detiene un servidor, en otro hilo. `group` es el grupo de su consola: se
    /// interrumpe entero, como con ⌃C, para que también termine quien lo lanzó.
    /// Nunca se fuerza: algo como una base de datos necesita cerrar bien.
    pub fn stop(&self, server: &Server, group: Option<i32>, ctx: &Context) {
        let (pid, port) = (server.pid(), server.port);
        if pid <= 1 || pid == std::process::id() as i32 || !self.stopping.lock().unwrap().insert((pid, port)) {
            return;
        }
        let (stopping, poke, ctx) = (self.stopping.clone(), self.poke.clone(), ctx.clone());
        std::thread::spawn(move || {
            // La lista puede tener segundos: se confirma que sigue siendo él.
            let listening = || find().iter().any(|s| s.pid() == pid && s.port == port);
            let ended = || {
                (0..30).any(|_| {
                    std::thread::sleep(Duration::from_millis(100));
                    unsafe { libc::kill(pid, 0) != 0 }
                })
            };
            if listening() {
                let interrupted = group.is_some_and(|group| {
                    unsafe { libc::kill(-group, libc::SIGINT) };
                    ended() || !listening()
                });
                if !interrupted {
                    unsafe { libc::kill(pid, libc::SIGTERM) };
                    ended();
                }
            }
            if let Some(poke) = poke {
                let _ = poke.send(());
            }
            stopping.lock().unwrap().remove(&(pid, port));
            ctx.request_repaint();
        });
    }

    pub fn list(&self) -> Vec<Server> {
        self.list.lock().unwrap().clone()
    }

    #[cfg(test)]
    pub fn set(&self, list: Vec<Server>) {
        *self.list.lock().unwrap() = list;
    }
}

pub fn open_browser(port: u16) {
    crate::files::run_open(&[format!("http://localhost:{port}").as_ref()]);
}

/// Salida de `lsof -F pn`: una línea `p<pid>` y luego `n<dirección>:<puerto>`.
fn parse(output: &str) -> Vec<(i32, u16)> {
    let mut pid = 0;
    let mut found = vec![];
    for line in output.lines() {
        if let Some(p) = line.strip_prefix('p') {
            pid = p.parse().unwrap_or(0);
        } else if let Some(port) = line.strip_prefix('n').and_then(|n| n.rsplit(':').next()?.parse().ok())
            && pid > 0
            && !found.contains(&(pid, port))
        {
            found.push((pid, port));
        }
    }
    found
}

fn scan() -> Vec<Server> {
    tidy(find())
}

pub fn find() -> Vec<Server> {
    let user = unsafe { libc::getuid() }.to_string();
    let output = Command::new("/usr/sbin/lsof")
        .args(["-nP", "-w", "-a", "-u", &user, "-iTCP", "-sTCP:LISTEN", "-Fpn"])
        .output();
    let Ok(output) = output else { return vec![] };
    let me = std::process::id() as i32;
    let servers = parse(&String::from_utf8_lossy(&output.stdout)).into_iter().filter_map(|(pid, port)| {
        let path = process_path(pid)?;
        let cwd = process_cwd(pid)?;
        let family = family(pid);
        is_project(&path, &cwd, family.contains(&me)).then(|| Server {
            port,
            family,
            program: folder_name(&path),
            project: project(&cwd),
            cwd,
        })
    });
    servers.collect()
}

fn family(pid: i32) -> Vec<i32> {
    let mut family = vec![pid];
    // El límite evita vueltas si un pid se reutiliza mientras se lee.
    while let Some(parent) = parent_pid(family[family.len() - 1]).filter(|p| *p > 1)
        && family.len() < 40
        && !family.contains(&parent)
    {
        family.push(parent);
    }
    family
}

/// Deja fuera los puertos internos de los agentes de IA, de macOS y de otras apps.
fn is_project(path: &Path, cwd: &Path, ours: bool) -> bool {
    let text = path.to_string_lossy();
    !is_agent(path) && (ours || (cwd != Path::new("/") && !text.contains(".app/Contents/")))
}

pub fn is_agent(path: &Path) -> bool {
    path.to_string_lossy().contains("/claude/versions/")
        || matches!(&*folder_name(path), "claude" | "codex" | "opencode")
}

/// Nombre del repositorio y, si es una de sus carpetas, también esa.
fn project(cwd: &Path) -> String {
    let home = dirs::home_dir();
    let root = cwd.ancestors().take_while(|d| Some(*d) != home.as_deref()).find(|d| d.join(".git").exists());
    match root {
        Some(root) if root != cwd => format!("{}/{}", folder_name(root), folder_name(cwd)),
        _ => folder_name(cwd),
    }
}

/// Un puerto por fila. Los del sistema se omiten si el proyecto ya tiene otro.
fn tidy(mut servers: Vec<Server>) -> Vec<Server> {
    servers.sort_by(|a, b| (a.port, &a.cwd, &a.family).cmp(&(b.port, &b.cwd, &b.family)));
    // Los procesos auxiliares de un servidor comparten su puerto.
    servers.dedup_by(|b, a| a.port == b.port && a.cwd == b.cwd);
    let main: Vec<PathBuf> = servers.iter().filter(|s| s.port < EPHEMERAL).map(|s| s.cwd.clone()).collect();
    servers.retain(|s| s.port < EPHEMERAL || !main.contains(&s.cwd));
    servers
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(port: u16, cwd: &str) -> Server {
        Server { port, family: vec![port as i32], program: "node".into(), cwd: cwd.into(), project: folder_name(Path::new(cwd)) }
    }

    #[test]
    fn reads_lsof_and_filters() {
        assert_eq!(parse("p12\nf3\nn*:5000\nf4\nn[::1]:5000\np13\nn127.0.0.1:80\nnraro\n"), [(12, 5000), (13, 80)]);
        let ok = |path: &str, cwd: &str, ours| is_project(Path::new(path), Path::new(cwd), ours);
        assert!(ok("/opt/homebrew/bin/node", "/u/web", false));
        assert!(!ok("/usr/libexec/rapportd", "/", false));
        assert!(!ok("/Applications/Hex.app/Contents/MacOS/hex", "/u", false));
        assert!(ok("/u/web/node_modules/Electron.app/Contents/MacOS/Electron", "/u/web", true));
        assert!(!ok("/u/.local/share/claude/versions/2.1.358", "/u/web", true));
        let ports = |list: Vec<Server>| tidy(list).iter().map(|s| s.port).collect::<Vec<_>>();
        assert_eq!(ports(vec![server(60000, "/a"), server(3000, "/a"), server(3000, "/a"), server(50000, "/b")]), [3000, 50000]);
    }

    #[test]
    fn finds_a_real_server() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let found = find();
        let server = found.iter().find(|s| s.port == port).expect("no se encontró");
        assert_eq!(server.family[0], std::process::id() as i32);
        assert!(server.family.len() > 1);
        assert_eq!(server.cwd, std::env::current_dir().unwrap());
    }
}
