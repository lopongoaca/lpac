//! Explorador de archivos de la carpeta actual.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use eframe::egui::{Align2, ScrollArea, Sense, Ui, pos2, vec2};

use crate::app::{chevron_icon, clipped};
use crate::model::folder_name;
use crate::theme::{self, HOVER, TEXT, TEXT_DIM, TEXT_MID};

const ROW: f32 = 22.0;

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
}

impl Files {
    /// Vuelve a leer el disco en el próximo cuadro.
    pub fn refresh(&mut self) {
        self.stale = true;
    }

    fn sync(&mut self, root: &Path) {
        if self.root == root && !self.stale {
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

    /// Devuelve el archivo sobre el que se hizo doble clic.
    pub fn show(&mut self, ui: &mut Ui, root: &Path) -> Option<PathBuf> {
        self.sync(root);
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
        clipped(ui, head.shrink2(vec2(12.0, 0.0)), &folder_name(root), theme::ui_medium(11.5), TEXT_MID);

        let message = match &self.error {
            Some(error) => Some(format!("No se pudo leer: {error}")),
            None => self.rows.is_empty().then(|| "Carpeta vacía".to_owned()),
        };
        if let Some(message) = message {
            let at = pos2(head.left() + 12.0, head.bottom() + 12.0);
            ui.painter().text(at, Align2::LEFT_CENTER, message, theme::ui(11.5), TEXT_DIM);
            return None;
        }

        let (mut toggle, mut chosen) = (None, None);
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
                    if ui.button("Mostrar en Finder").clicked() {
                        reveal(&row.path);
                    }
                    if ui.button("Copiar ruta").clicked() {
                        ui.ctx().copy_text(row.path.to_string_lossy().into_owned());
                    }
                });
            }
        });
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
