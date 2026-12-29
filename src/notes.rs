//! Notas: un texto continuo dividido en bloques, que se guarda solo.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::{fs, io};

use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::text_edit::TextEditState;
use eframe::egui::{Context, Event, Frame, Id, Key, Margin, Modifiers, Rect, ScrollArea, Sense, Shape, TextEdit, Ui, vec2};

use crate::theme::{self, ACCENT, SURFACE};

/// Línea que abre cada bloque en el archivo.
const MARK: &str = "∞∞∞text";
/// Segundos sin escribir antes de guardar, y antes de reintentar si falla.
const PAUSE: f64 = 0.4;
const RETRY: f64 = 3.0;

struct Block {
    id: u64,
    text: String,
}

pub struct Note {
    path: PathBuf,
    blocks: Vec<Block>,
    next: u64,
    current: usize,
    /// El cursor está en la primera o la última fila de su bloque.
    edges: (bool, bool),
    /// Cuándo toca guardar; vacío si no hay cambios.
    due: Option<f64>,
    pub error: Option<String>,
    /// No se pudo leer: ni se edita ni se escribe encima.
    pub unreadable: bool,
}

fn parse(text: &str) -> Vec<String> {
    let mut blocks: Vec<Vec<&str>> = vec![];
    for line in text.strip_suffix('\n').unwrap_or(text).split('\n') {
        if line == MARK {
            blocks.push(vec![]);
        } else if let Some(block) = blocks.last_mut() {
            block.push(line);
        } else {
            blocks.push(vec![line]);
        }
    }
    blocks.into_iter().map(|lines| lines.join("\n")).collect()
}

/// Reserva un archivo que no exista, para no pisar nunca otra nota.
pub fn create(dir: &Path) -> io::Result<String> {
    fs::create_dir_all(dir)?;
    for n in 1.. {
        let name = format!("nota-{n}.txt");
        match fs::File::create_new(dir.join(&name)) {
            Ok(_) => return Ok(name),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {},
            Err(err) => return Err(err),
        }
    }
    unreachable!()
}

impl Note {
    pub fn open(path: PathBuf) -> Self {
        let (text, error) = match fs::read_to_string(&path) {
            Ok(text) => (text, None),
            Err(err) if err.kind() == io::ErrorKind::NotFound => (String::new(), None),
            Err(err) => (String::new(), Some(err.to_string())),
        };
        let blocks: Vec<Block> =
            parse(&text).into_iter().enumerate().map(|(i, text)| Block { id: i as u64, text }).collect();
        Self {
            path,
            next: blocks.len() as u64,
            current: blocks.len() - 1,
            blocks,
            edges: (false, false),
            due: None,
            unreadable: error.is_some(),
            error,
        }
    }

    /// Primera línea escrita, para nombrar la pestaña.
    pub fn title(&self) -> Option<&str> {
        let mut lines = self.blocks.iter().flat_map(|b| b.text.lines());
        lines.find_map(|l| Some(l.trim_start_matches(['#', '-', '*', ' ', '\t']).trim()).filter(|l| !l.is_empty()))
    }

    pub fn is_blank(&self) -> bool {
        !self.unreadable && self.blocks.iter().all(|b| b.text.trim().is_empty())
    }

    /// Guarda lo pendiente. Se escribe aparte y se renombra, para no dejar un
    /// archivo a medias.
    pub fn flush(&mut self) {
        if self.due.is_none() || self.unreadable {
            return;
        }
        let text: String = self.blocks.iter().map(|b| format!("{MARK}\n{}\n", b.text)).collect();
        let tmp = self.path.with_extension("tmp");
        let result = fs::create_dir_all(self.path.parent().unwrap_or(Path::new(".")))
            .and_then(|()| fs::write(&tmp, text))
            .and_then(|()| fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600)))
            .and_then(|()| fs::rename(&tmp, &self.path));
        self.error = result.err().map(|err| err.to_string());
        if self.error.is_none() {
            self.due = None;
        }
    }

    /// Guarda cuando se deja de escribir, o ya mismo si `now`.
    pub fn autosave(&mut self, ctx: &Context, now: bool) {
        let Some(due) = self.due else { return };
        let time = ctx.input(|i| i.time);
        if now || time >= due {
            self.flush();
            if self.error.is_some() {
                self.due = Some(time + RETRY);
            }
        }
        if let Some(due) = self.due {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64((due - time).max(0.01)));
        }
    }

    /// Al cerrarla: vacía se borra; con texto pasa a la carpeta `cerradas`.
    pub fn discard(mut self) -> io::Result<()> {
        if self.is_blank() {
            self.due = None;
            return match fs::remove_file(&self.path) {
                Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
                _ => Ok(()),
            };
        }
        self.flush();
        if let Some(err) = &self.error {
            return Err(io::Error::other(err.clone()));
        }
        let dir = self.path.parent().unwrap_or(Path::new(".")).join("cerradas");
        let name = create(&dir)?;
        fs::rename(&self.path, dir.join(name))
    }

    fn widget(&self, i: usize) -> Id {
        Id::new(("nota", &self.path, self.blocks[i].id))
    }

    /// Lleva el cursor a un bloque.
    fn go(&mut self, ctx: &Context, i: usize, end: bool) {
        self.current = i;
        let at = if end { self.blocks[i].text.chars().count() } else { 0 };
        let id = self.widget(i);
        let mut state = TextEditState::load(ctx, id).unwrap_or_default();
        state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(at))));
        state.store(ctx, id);
        ctx.memory_mut(|m| m.request_focus(id));
    }

    fn insert(&mut self, ctx: &Context, at: usize, text: String) {
        self.blocks.insert(at, Block { id: self.next, text });
        self.next += 1;
        self.go(ctx, at, false);
        self.touch(ctx);
    }

    fn touch(&mut self, ctx: &Context) {
        self.due = Some(ctx.input(|i| i.time) + PAUSE);
    }

    /// Atajos de bloques, los mismos de Heynote. Van antes que el texto.
    fn keys(&mut self, ctx: &Context) {
        let (cmd, alt, shift) = (Modifiers::COMMAND, Modifiers::ALT, Modifiers::SHIFT);
        let pressed = |modifiers: Modifiers, key| ctx.input_mut(|i| i.consume_key(modifiers, key));
        let (i, last) = (self.current, self.blocks.len() - 1);

        // Primero los más específicos: egui ignora Shift y Alt de más.
        if pressed(cmd | alt, Key::Enter) {
            let state = TextEditState::load(ctx, self.widget(i));
            let at = state.and_then(|s| s.cursor.char_range()).map_or(0, |r| r.primary.index.0);
            let text = &mut self.blocks[i].text;
            let byte = text.char_indices().nth(at).map_or(text.len(), |(b, _)| b);
            let rest = text.split_off(byte);
            self.insert(ctx, i + 1, rest);
        } else if pressed(cmd | shift, Key::Enter) {
            self.insert(ctx, last + 1, String::new());
        } else if pressed(alt | shift, Key::Enter) {
            self.insert(ctx, 0, String::new());
        } else if pressed(cmd, Key::Enter) {
            self.insert(ctx, i + 1, String::new());
        } else if pressed(alt, Key::Enter) {
            self.insert(ctx, i, String::new());
        } else if pressed(cmd, Key::ArrowUp) {
            self.go(ctx, i.saturating_sub(1), false);
        } else if pressed(cmd, Key::ArrowDown) {
            self.go(ctx, (i + 1).min(last), i == last);
        } else if ctx.input(|i| i.modifiers.is_none()) {
            // Las flechas cruzan de un bloque a otro.
            if self.edges.0 && i > 0 && pressed(Modifiers::NONE, Key::ArrowUp) {
                self.go(ctx, i - 1, true);
            } else if self.edges.1 && i < last && pressed(Modifiers::NONE, Key::ArrowDown) {
                self.go(ctx, i + 1, false);
            } else if last > 0 && self.blocks[i].text.is_empty() && pressed(Modifiers::NONE, Key::Backspace) {
                self.blocks.remove(i);
                self.go(ctx, i.saturating_sub(1), i > 0);
                self.touch(ctx);
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui, font_size: f32, active: bool) {
        let ctx = ui.ctx().clone();
        if active {
            let focused = ctx.memory(|m| m.focused());
            if focused.is_none() {
                let id = self.widget(self.current);
                ctx.memory_mut(|m| m.request_focus(id));
            }
            let typing = ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::Key { pressed: true, .. })));
            if typing && focused.is_none_or(|f| f == self.widget(self.current)) {
                self.keys(&ctx);
            }
        }
        // Sin parpadeo del cursor: así no se redibuja en reposo.
        ui.visuals_mut().text_cursor.blink = false;
        let odd = SURFACE.lerp_to_gamma(theme::SELECTED, 0.6);
        let view = ui.available_size();
        let was = self.widget(self.current);
        let count = self.blocks.len();
        let mut changed = false;
        ScrollArea::vertical().id_salt(&self.path).auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let top = ui.cursor().top();
            for i in 0..count {
                let id = self.widget(i);
                let start = ui.cursor().top();
                let back = ui.painter().add(Shape::Noop);
                let mut edit = TextEdit::multiline(&mut self.blocks[i].text)
                    .id(id)
                    .font(theme::mono(font_size, false, false))
                    .text_color(theme::indexed(256))
                    .lock_focus(true)
                    .interactive(active)
                    .frame(Frame::NONE.inner_margin(Margin::symmetric(18, 10)))
                    .desired_rows(1)
                    .desired_width(f32::INFINITY);
                if count == 1 {
                    edit = edit.hint_text("Escribe una nota. ⌘Enter abre otro bloque.");
                }
                let output = edit.show(ui);
                changed |= output.response.changed();
                let rect = Rect::from_x_y_ranges(ui.max_rect().x_range(), start..=ui.cursor().top());
                if i % 2 == 1 {
                    ui.painter().set(back, Shape::rect_filled(rect, 0, odd));
                }
                if ui.memory(|m| m.has_focus(id))
                    && let Some(range) = output.cursor_range
                {
                    self.current = i;
                    let galley = &output.galley;
                    let row = galley.layout_from_cursor(range.primary).row;
                    self.edges = (row == 0, row + 1 >= galley.rows.len());
                    if id != was || self.edges != (false, false) && changed {
                        let at = galley.pos_from_cursor(range.primary).translate(output.galley_pos.to_vec2());
                        ui.scroll_to_rect(at.expand(12.0), None);
                    }
                }
                if count > 1 && i == self.current {
                    let mut bar = rect;
                    bar.set_width(2.0);
                    ui.painter().rect_filled(bar, 0, ACCENT);
                }
            }
            // Un clic en el espacio vacío lleva al final de la nota.
            let rest = vec2(ui.available_width(), (view.y - (ui.cursor().top() - top) - 1.0).max(0.0));
            if ui.allocate_response(rest, Sense::click()).clicked() && active {
                self.go(&ctx, count - 1, true);
            }
        });
        if changed {
            self.touch(&ctx);
        }
    }

    #[cfg(test)]
    pub fn texts(&self) -> Vec<&str> {
        self.blocks.iter().map(|b| b.text.as_str()).collect()
    }
}

impl Drop for Note {
    fn drop(&mut self) {
        self.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_round_trip() {
        for texts in [vec![""], vec!["a"], vec!["", ""], vec!["a\n\nb\n", "", "\n", "ñ ∞∞∞text"]] {
            let file: String = texts.iter().map(|t| format!("{MARK}\n{t}\n")).collect();
            assert_eq!(parse(&file), texts);
        }
        assert_eq!(parse(""), [""]);
        assert_eq!(parse("sin marca\n∞∞∞text\notro"), ["sin marca", "otro"]);
    }

    #[test]
    fn never_overwrites_what_it_cannot_read() {
        let dir = std::env::temp_dir().join(format!("elepe-notes-files-{}", std::process::id()));
        let name = create(&dir).unwrap();
        assert_ne!(create(&dir).unwrap(), name);
        fs::write(dir.join(&name), b"\xff\xfe").unwrap();
        let mut note = Note::open(dir.join(&name));
        assert!(note.unreadable && !note.is_blank());
        note.due = Some(0.0);
        assert!(note.discard().is_err());
        assert_eq!(fs::read(dir.join(&name)).unwrap(), b"\xff\xfe");
        fs::remove_dir_all(dir).unwrap();
    }
}
