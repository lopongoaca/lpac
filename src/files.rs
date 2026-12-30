//! Explorador de archivos de la carpeta actual.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use eframe::egui::{Align2, Context, Frame, Pos2, Rect, ScrollArea, Sense, Stroke, TextEdit, Ui, pos2, vec2};

use crate::app::{chevron_icon, clipped, collapse_icon, expand_icon, icon_button};
use crate::editor::MAX_BYTES;
use crate::model::folder_name;
use crate::ssh::{Link, Listing};
use crate::theme::{self, HOVER, TEXT, TEXT_DIM, TEXT_MID};

const ROW: f32 = 22.0;
/// Al abrir todo se dejan cerradas las que se generan solas: son enormes.
const GENERATED: [&str; 10] =
    ["node_modules", "bower_components", "target", "dist", "build", "out", "vendor", "venv", "__pycache__", "coverage"];
/// Tope de carpetas al abrir todo, para no congelar la ventana.
const MOST: usize = 500;

struct Row {
    path: PathBuf,
    name: String,
    dir: bool,
    depth: usize,
}

#[derive(Default)]
pub struct Files {
    root: PathBuf,
    open: HashSet<PathBuf>,
    rows: Vec<Row>,
    error: Option<String>,
    stale: bool,
    /// Muestra los archivos de un servidor en vez de los de este equipo.
    remote: Option<Remote>,
}

enum Reply {
    /// Carpeta pedida por escrito, para mostrarla como raíz.
    Root(String, Result<(PathBuf, Listing), String>),
    Dirs(Vec<(PathBuf, Result<Listing, String>)>),
    Text(PathBuf, Result<String, String>),
    Saved(Result<String, String>),
}

/// Lo que se sabe de un servidor. Se pide en otro hilo y llega por `replies`.
struct Remote {
    link: Link,
    ctx: Context,
    replies: (Sender<Reply>, Receiver<Reply>),
    dirs: HashMap<PathBuf, Result<Listing, String>>,
    loading: HashSet<PathBuf>,
    /// Raíz pedida que aún no llega.
    going: Option<String>,
    /// Última carpeta de la consola que se siguió.
    followed: Option<String>,
    /// Ruta que se está escribiendo en el encabezado.
    typing: Option<String>,
    /// Qué se está haciendo, o qué falló.
    note: Option<String>,
    opened: Option<(PathBuf, String)>,
}

impl Remote {
    fn ask(&self, work: impl FnOnce(&Link) -> Reply + Send + 'static) {
        let (link, send, ctx) = (self.link.clone(), self.replies.0.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let _ = send.send(work(&link));
            ctx.request_repaint();
        });
    }

    fn go(&mut self, dir: String) {
        self.going = Some(dir.clone());
        self.ask(move |link| {
            let found = link.list(&[&dir]).and_then(|mut l| l.remove(0));
            Reply::Root(dir, found)
        });
    }

    fn load(&mut self, dirs: Vec<PathBuf>) {
        let dirs: Vec<_> = dirs.into_iter().filter(|d| self.loading.insert(d.clone())).collect();
        // Un solo pedido para todas; el tope evita una línea de comandos enorme.
        for dirs in dirs.chunks(100).map(<[_]>::to_vec) {
            self.ask(move |link| {
                let names: Vec<_> = dirs.iter().map(|d| d.to_string_lossy().into_owned()).collect();
                let found = link.list(&names.iter().map(String::as_str).collect::<Vec<_>>());
                let each = |(i, d): (usize, &PathBuf)| {
                    let list = found.as_ref().map_err(Clone::clone).and_then(|f| f[i].clone());
                    (d.clone(), list.map(|l| l.1))
                };
                Reply::Dirs(dirs.iter().enumerate().map(each).collect())
            });
        }
    }

    fn open(&mut self, path: PathBuf) {
        self.note = Some(format!("Abriendo {}…", folder_name(&path)));
        self.ask(move |link| {
            let text = link.read(&path.to_string_lossy(), MAX_BYTES);
            Reply::Text(path, text)
        });
    }

    fn download(&mut self, path: &Path) {
        let Some(to) = rfd::FileDialog::new().set_file_name(folder_name(path)).save_file() else { return };
        self.note = Some(format!("Descargando {}…", folder_name(path)));
        let path = path.to_string_lossy().into_owned();
        self.ask(move |link| {
            let done = link.download(&path, &to).map(|()| format!("Descargado: {}", folder_name(&to)));
            Reply::Saved(done)
        });
    }
}

impl Files {
    pub fn remote(link: Link, ctx: &Context) -> Self {
        let remote = Remote {
            link,
            ctx: ctx.clone(),
            replies: channel(),
            dirs: HashMap::new(),
            loading: HashSet::new(),
            going: None,
            followed: None,
            typing: None,
            note: None,
            opened: None,
        };
        Self { remote: Some(remote), ..Self::default() }
    }

    /// Vuelve a leer el disco en el próximo cuadro.
    pub fn refresh(&mut self) {
        self.stale = true;
        let Some(remote) = &mut self.remote else { return };
        if self.root.as_os_str().is_empty() {
            // La primera vez no llegó: se intenta de nuevo.
            if remote.going.is_none() && self.error.is_some() {
                let dir = remote.followed.clone().unwrap_or_default();
                remote.go(dir);
            }
            return;
        }
        // Lo que se ve sigue ahí hasta que llegue lo nuevo; lo cerrado se olvida.
        let seen: HashSet<_> =
            self.rows.iter().filter(|r| r.dir && self.open.contains(&r.path)).map(|r| r.path.clone()).collect();
        let root = self.root.clone();
        remote.dirs.retain(|d, _| *d == root || seen.contains(d));
        remote.load(seen.into_iter().chain([root]).collect());
    }

    /// Va a la carpeta de la consola cuando cambia. Sin saberla, a la del usuario.
    pub fn follow(&mut self, dir: Option<&str>) {
        let Some(remote) = &mut self.remote else { return };
        let first = self.root.as_os_str().is_empty() && remote.going.is_none() && self.error.is_none();
        let moved = dir.is_some() && remote.followed.as_deref() != dir;
        if moved {
            remote.followed = dir.map(str::to_owned);
        }
        if first || moved {
            remote.go(dir.unwrap_or_default().to_owned());
        }
    }

    /// Recoge lo que haya respondido el servidor. Devuelve un archivo por abrir.
    pub fn poll(&mut self) -> Option<(Link, PathBuf, String)> {
        let remote = self.remote.as_mut()?;
        while let Ok(reply) = remote.replies.1.try_recv() {
            match reply {
                // Solo cuenta la última que se pidió.
                Reply::Root(asked, found) if remote.going.as_ref() == Some(&asked) => {
                    remote.going = None;
                    match found {
                        Ok((path, list)) => {
                            remote.dirs.insert(path.clone(), Ok(list));
                            remote.note = None;
                            self.root = path;
                            self.error = None;
                        },
                        Err(err) if self.root.as_os_str().is_empty() => self.error = Some(err),
                        Err(err) => remote.note = Some(err),
                    }
                },
                Reply::Root(..) => {},
                Reply::Dirs(found) => {
                    for (dir, list) in found {
                        remote.loading.remove(&dir);
                        // Un corte no borra lo que ya se veía.
                        if let (Err(err), Some(Ok(_))) = (&list, remote.dirs.get(&dir)) {
                            remote.note = Some(err.clone());
                        } else {
                            remote.dirs.insert(dir, list);
                        }
                    }
                },
                Reply::Text(path, Ok(text)) => {
                    remote.note = None;
                    remote.opened = Some((path, text));
                },
                Reply::Text(_, Err(err)) | Reply::Saved(Err(err) | Ok(err)) => remote.note = Some(err),
            }
            self.stale = true;
        }
        let (path, text) = remote.opened.take()?;
        Some((remote.link.clone(), path, text))
    }

    fn sync(&mut self, root: &Path) {
        if self.root == root && !self.stale {
            return;
        }
        if self.remote.is_some() {
            self.stale = false;
            self.rows.clear();
            let mut missing = vec![];
            self.arrange(&self.root.clone(), 0, &mut missing);
            if let Some(remote) = &mut self.remote {
                remote.load(missing);
            }
            return;
        }
        self.root = root.to_path_buf();
        self.stale = false;
        self.rows.clear();
        self.error = self.read(root, 0).err().map(|e| e.to_string());
    }

    fn read(&mut self, dir: &Path, depth: usize) -> std::io::Result<()> {
        let mut entries: Vec<Row> = fs::read_dir(dir)?
            .flatten()
            .map(|e| {
                let path = e.path();
                let dir = e.file_type().is_ok_and(|t| t.is_dir() || (t.is_symlink() && path.is_dir()));
                Row { name: e.file_name().to_string_lossy().into_owned(), path, dir, depth }
            })
            .filter(|r| r.name != ".DS_Store" && r.name != ".git")
            .collect();
        entries.sort_by_cached_key(|r| (!r.dir, r.name.to_lowercase()));
        for row in entries {
            let inner = (row.dir && self.open.contains(&row.path)).then(|| row.path.clone());
            self.rows.push(row);
            if let Some(inner) = inner {
                // Una subcarpeta sin permiso simplemente se ve vacía.
                let _ = self.read(&inner, depth + 1);
            }
        }
        Ok(())
    }

    /// Como `read`, con lo que ya se sabe del servidor. Anota lo que falta pedir.
    fn arrange(&mut self, dir: &Path, depth: usize, missing: &mut Vec<PathBuf>) {
        let Some(remote) = &self.remote else { return };
        let list = match remote.dirs.get(dir) {
            Some(Ok(list)) => list,
            Some(Err(_)) => return,
            None => {
                if !dir.as_os_str().is_empty() {
                    missing.push(dir.to_path_buf());
                }
                return;
            },
        };
        let mut entries: Vec<Row> = list
            .iter()
            .filter(|(name, _)| name != ".git")
            .map(|(name, is_dir)| Row { path: dir.join(name), name: name.clone(), dir: *is_dir, depth })
            .collect();
        entries.sort_by_cached_key(|r| (!r.dir, r.name.to_lowercase()));
        for row in entries {
            let inner = (row.dir && self.open.contains(&row.path)).then(|| row.path.clone());
            self.rows.push(row);
            if let Some(inner) = inner {
                self.arrange(&inner, depth + 1, missing);
            }
        }
    }

    /// Encabezado de un servidor: la ruta, que se puede escribir, y sus botones.
    fn remote_head(&mut self, ui: &mut Ui, head: Rect) {
        let button = |n: f32| {
            Rect::from_center_size(pos2(head.right() - 20.0 - 24.0 * n, head.center().y), vec2(22.0, 22.0))
        };
        if icon_button(ui, button(0.0), "collapse-files", "Cerrar todas las carpetas", collapse_icon) {
            self.collapse_all();
        }
        if icon_button(ui, button(1.0), "refresh-files", "Actualizar", refresh_icon) {
            self.refresh();
        }
        let up = icon_button(ui, button(2.0), "up-files", "Carpeta de arriba", up_icon);
        let mut title = head.shrink2(vec2(12.0, 0.0));
        title.max.x = button(2.0).left() - 6.0;
        let root = self.root.clone();
        let Some(remote) = &mut self.remote else { return };
        if let Some(parent) = root.parent().filter(|_| up) {
            remote.go(parent.to_string_lossy().into_owned());
        }
        if let Some(text) = &mut remote.typing {
            let id = ui.id().with("remote-path");
            let edit = TextEdit::singleline(text).id(id).font(theme::ui(11.5)).frame(Frame::NONE);
            let response = ui.put(title, edit);
            if response.lost_focus() {
                let go = ui.input(|i| i.key_pressed(eframe::egui::Key::Enter));
                let dir = remote.typing.take().unwrap_or_default();
                if go {
                    remote.go(dir.trim().to_owned());
                }
            } else if !response.has_focus() {
                response.request_focus();
            }
            return;
        }
        let place = match root.as_os_str().is_empty() {
            true => remote.link.host.clone(),
            false => format!("{}:{}", remote.link.host, folder_name(&root)),
        };
        clipped(ui, title, &place, theme::ui_medium(11.5), TEXT_MID);
        let about = format!("{}\nClic para ir a otra carpeta", root.display());
        if ui.interact(title, ui.id().with("remote-title"), Sense::click()).on_hover_text(about).clicked() {
            remote.typing = Some(root.to_string_lossy().into_owned());
        }
    }

    /// En un servidor la raíz la pone él; ver `follow`.
    pub fn show_remote(&mut self, ui: &mut Ui) {
        let root = self.root.clone();
        let chosen = self.show(ui, &root);
        if let (Some(path), Some(remote)) = (chosen, &mut self.remote) {
            remote.open(path);
        }
    }

    fn collapse_all(&mut self) {
        self.open.clear();
        self.stale = true;
    }

    /// Por niveles, para que el tope corte lo más profundo. Lo oculto, los
    /// enlaces y lo generado siguen como estaban.
    fn expand_all(&mut self) {
        let mut level = vec![self.root.clone()];
        let mut left = MOST;
        while !level.is_empty() {
            let mut next = vec![];
            for dir in &level {
                for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    let real = entry.file_type().is_ok_and(|t| t.is_dir());
                    if real && !name.starts_with('.') && !GENERATED.contains(&name.as_str()) {
                        if left == 0 {
                            self.stale = true;
                            return;
                        }
                        left -= 1;
                        self.open.insert(entry.path());
                        next.push(entry.path());
                    }
                }
            }
            level = next;
        }
        self.stale = true;
    }

    /// Devuelve el archivo sobre el que se hizo doble clic.
    pub fn show(&mut self, ui: &mut Ui, root: &Path) -> Option<PathBuf> {
        self.sync(root);
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
        let mut title = head.shrink2(vec2(12.0, 0.0));
        if self.remote.is_some() {
            self.remote_head(ui, head);
        } else if self.rows.iter().any(|r| r.dir) {
            let collapse = Rect::from_center_size(pos2(head.right() - 20.0, head.center().y), vec2(22.0, 22.0));
            let expand = collapse.translate(vec2(-24.0, 0.0));
            title.max.x = expand.left() - 6.0;
            let close = icon_button(ui, collapse, "collapse-files", "Cerrar todas las carpetas", collapse_icon);
            let open = icon_button(ui, expand, "expand-files", "Abrir todas las carpetas", expand_icon);
            if close {
                self.collapse_all();
            } else if open {
                self.expand_all();
            }
            if close || open {
                ui.ctx().request_repaint();
            }
        }
        if self.remote.is_none() {
            clipped(ui, title, &folder_name(root), theme::ui_medium(11.5), TEXT_MID);
        }
        if let Some(note) = self.remote.as_ref().and_then(|r| r.note.clone()) {
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
            clipped(ui, rect.shrink2(vec2(12.0, 0.0)), &note, theme::ui(11.0), theme::WAITING);
            if response.on_hover_text(note).clicked()
                && let Some(remote) = &mut self.remote
            {
                remote.note = None;
            }
        }

        let trouble = self.remote.as_ref().and_then(|r| r.dirs.get(root)?.as_ref().err());
        let busy = self.remote.as_ref().is_some_and(|r| r.going.is_some() || r.loading.contains(root));
        let message = match self.error.as_ref().or(trouble) {
            _ if busy && self.rows.is_empty() => Some("Cargando…".to_owned()),
            Some(error) if self.remote.is_some() => Some(error.clone()),
            Some(error) => Some(format!("No se pudo leer: {error}")),
            None => self.rows.is_empty().then(|| "Carpeta vacía".to_owned()),
        };
        if let Some(message) = message {
            if self.remote.is_some() {
                // Los avisos del servidor son largos: van en varias líneas.
                let wrap = head.width() - 24.0;
                let galley = ui.painter().layout(message, theme::ui(11.5), TEXT_DIM, wrap);
                ui.painter().galley(pos2(head.left() + 12.0, ui.cursor().top() + 4.0), galley, TEXT_DIM);
                return None;
            }
            let at = pos2(head.left() + 12.0, head.bottom() + 12.0);
            ui.painter().text(at, Align2::LEFT_CENTER, message, theme::ui(11.5), TEXT_DIM);
            return None;
        }

        let far = self.remote.is_some();
        let (mut toggle, mut chosen, mut enter, mut fetch) = (None, None, None, None);
        ui.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::vertical().auto_shrink(false).show_rows(ui, ROW, self.rows.len(), |ui, range| {
            for row in &self.rows[range] {
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
                let response = ui.interact(rect, ui.id().with(&row.path), Sense::click());
                if response.hovered() {
                    ui.painter().rect_filled(rect.shrink2(vec2(6.0, 0.0)), 5, HOVER);
                }
                let x = rect.left() + 16.0 + row.depth as f32 * 12.0;
                if row.dir {
                    chevron_icon(ui, pos2(x, rect.center().y), !self.open.contains(&row.path));
                }
                let mut label = rect.shrink2(vec2(12.0, 0.0));
                label.min.x = x + 10.0;
                let ink = match (row.name.starts_with('.'), row.dir) {
                    (true, _) => TEXT_DIM,
                    (false, true) => TEXT,
                    (false, false) => TEXT_MID,
                };
                clipped(ui, label, &row.name, theme::ui(12.0), ink);

                if row.dir && response.clicked() {
                    toggle = Some(row.path.clone());
                } else if !row.dir && response.double_clicked() {
                    chosen = Some(row.path.clone());
                }
                response.context_menu(|ui| {
                    if !row.dir && ui.button("Editar").clicked() {
                        chosen = Some(row.path.clone());
                    }
                    if far && row.dir && ui.button("Ir a esta carpeta").clicked() {
                        enter = Some(row.path.clone());
                    }
                    if far && !row.dir && ui.button("Descargar…").clicked() {
                        fetch = Some(row.path.clone());
                    }
                    if !far && ui.button("Mostrar en Finder").clicked() {
                        reveal(&row.path);
                    }
                    if ui.button("Copiar ruta").clicked() {
                        ui.ctx().copy_text(row.path.to_string_lossy().into_owned());
                    }
                });
            }
        });
        if let Some(remote) = &mut self.remote {
            if let Some(path) = enter {
                remote.go(path.to_string_lossy().into_owned());
            }
            if let Some(path) = fetch {
                remote.download(&path);
            }
        }
        if let Some(path) = toggle {
            if !self.open.remove(&path) {
                self.open.insert(path);
            }
            self.stale = true;
            ui.ctx().request_repaint();
        }
        chosen
    }
}

fn refresh_icon(ui: &Ui, c: Pos2, stroke: Stroke) {
    let at = |a: f32| c + vec2(a.cos(), a.sin()) * 4.5;
    let points: Vec<_> = (0..=14).map(|i| at(-0.4 + i as f32 * 0.36)).collect();
    let tip = points[0];
    ui.painter().line(points, stroke);
    ui.painter().line_segment([tip, tip + vec2(0.6, -3.6)], stroke);
    ui.painter().line_segment([tip, tip + vec2(-3.6, -0.4)], stroke);
}

fn up_icon(ui: &Ui, c: Pos2, stroke: Stroke) {
    ui.painter().line_segment([c + vec2(0.0, 5.0), c + vec2(0.0, -5.0)], stroke);
    ui.painter().line(vec![c + vec2(-4.0, -1.0), c + vec2(0.0, -5.0), c + vec2(4.0, -1.0)], stroke);
}

pub fn run_open(args: &[&std::ffi::OsStr]) {
    if let Ok(mut child) = std::process::Command::new("/usr/bin/open").args(args).spawn() {
        std::thread::spawn(move || child.wait());
    }
}

pub fn reveal(path: &Path) {
    run_open(&["-R".as_ref(), path.as_ref()]);
}

/// Para lo que no es texto: imágenes, PDF, etc. se ven en su app. Lo demás solo
/// se señala en Finder, para no ejecutar un binario por hacerle doble clic.
pub fn open_outside(path: &Path) {
    const VIEWABLE: [&str; 14] = [
        "png", "jpg", "jpeg", "gif", "webp", "heic", "tiff", "ico", "icns", "pdf", "mp4", "mov", "mp3", "wav",
    ];
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if VIEWABLE.contains(&ext.as_str()) {
        run_open(&[path.as_ref()]);
    } else {
        reveal(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_and_closes_everything() {
        let root = std::env::temp_dir().join(format!("elepe-files-all-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for dir in ["src/a/b", "node_modules/x", ".oculta/y"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::os::unix::fs::symlink(&root, root.join("src/vuelta")).unwrap();
        fs::write(root.join("src/a/b/f.txt"), "").unwrap();
        let mut files = Files::default();
        files.sync(&root);
        let names = |f: &Files| f.rows.iter().map(|r| r.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&files), [".oculta", "node_modules", "src"]);
        files.expand_all();
        files.sync(&root);
        assert_eq!(names(&files), [".oculta", "node_modules", "src", "a", "b", "f.txt", "vuelta"]);
        files.collapse_all();
        files.sync(&root);
        assert_eq!(names(&files), [".oculta", "node_modules", "src"]);
        fs::remove_dir_all(root).unwrap();
    }
}
