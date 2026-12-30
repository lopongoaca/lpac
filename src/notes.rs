//! Notas: un texto continuo dividido en bloques, que se guarda solo.

use std::ops::Range;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::{fs, io};

use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::text_edit::TextEditState;
use eframe::egui::{
    Align, Align2, Context, CursorIcon, Event, Frame, Id, Key, Margin, Modifiers, Popup, Rect, ScrollArea, Sense, Shape,
    TextBuffer, TextEdit, Ui, vec2,
};

use crate::palette::fold;
use crate::syntax::{self, Lang, Painter};
use crate::theme::{self, ACCENT, SURFACE, TEXT_DIM, TEXT_MID};

/// Comienzo de la línea que abre cada bloque; sigue su lenguaje.
const MARK: &str = "∞∞∞";
/// Segundos sin escribir antes de guardar, y antes de reintentar si falla.
const PAUSE: f64 = 0.4;
const RETRY: f64 = 3.0;
/// Ancho libre a la derecha, para el nombre del lenguaje.
const LABEL: f32 = 88.0;

struct Block {
    id: u64,
    text: String,
    lang: Lang,
    painter: Painter,
}

impl Block {
    fn new(id: u64, text: String, lang: Lang) -> Self {
        Self { id, text, lang, painter: Painter::default() }
    }
}

/// Sitio de una nota donde aparece lo buscado. Las posiciones son en caracteres.
#[derive(Clone, PartialEq, Debug)]
pub struct Found {
    pub place: Place,
    pub line: String,
    /// Parte de `line` que coincide.
    pub mark: Range<usize>,
    /// Es la línea que da nombre a la nota.
    pub title: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Place {
    block: usize,
    range: Range<usize>,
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
    /// Sitio por mostrar y seleccionar la próxima vez que se dibuje.
    reveal: Option<Place>,
    pub error: Option<String>,
    /// No se pudo leer: ni se edita ni se escribe encima.
    pub unreadable: bool,
}

fn parse(text: &str) -> Vec<(Lang, String)> {
    let mut blocks: Vec<(Lang, Vec<&str>)> = vec![];
    for line in text.strip_suffix('\n').unwrap_or(text).split('\n') {
        if let Some(lang) = line.strip_prefix(MARK).and_then(syntax::by_key) {
            blocks.push((lang, vec![]));
        } else if let Some(block) = blocks.last_mut() {
            block.1.push(line);
        } else {
            blocks.push((syntax::plain(), vec![line]));
        }
    }
    blocks.into_iter().map(|(lang, lines)| (lang, lines.join("\n"))).collect()
}

/// Nombre de archivo a partir de un título.
pub fn file_name(title: &str) -> String {
    let clean: String = title.chars().map(|c| if matches!(c, '/' | ':' | '\\') || c.is_control() { '-' } else { c }).collect();
    let short: String = clean.trim().trim_start_matches('.').chars().take(60).collect();
    format!("{}.txt", if short.trim().is_empty() { "Nota" } else { short.trim() })
}

/// Reserva un archivo que no exista, para no pisar nunca otra nota.
pub fn create(dir: &Path) -> io::Result<String> {
    reserve(dir, |n| format!("nota-{n}.txt"))
}

/// Carpeta con las notas cerradas, dentro de la de notas.
pub fn closed_dir(notes: &Path) -> PathBuf {
    notes.join("cerradas")
}

fn reserve(dir: &Path, name: impl Fn(usize) -> String) -> io::Result<String> {
    fs::create_dir_all(dir)?;
    for n in 1.. {
        let name = name(n);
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
            parse(&text).into_iter().enumerate().map(|(i, (lang, text))| Block::new(i as u64, text, lang)).collect();
        Self {
            path,
            next: blocks.len() as u64,
            current: blocks.len() - 1,
            blocks,
            edges: (false, false),
            due: None,
            reveal: None,
            unreadable: error.is_some(),
            error,
        }
    }

    /// Primera línea escrita, para nombrar la pestaña.
    pub fn title(&self) -> Option<&str> {
        let mut lines = self.blocks.iter().flat_map(|b| b.text.lines());
        lines.find_map(|l| Some(l.trim_start_matches(['#', '-', '*', ' ', '\t']).trim()).filter(|l| !l.is_empty()))
    }

    /// Busca en el texto palabras ya pasadas por `fold`. Un bloque sirve si las
    /// tiene todas; de él salen las líneas que las tienen juntas o, si no hay,
    /// la primera que tiene alguna.
    pub fn find(&self, words: &[&str]) -> Vec<Found> {
        const MOST: usize = 5;
        let mut found = vec![];
        if words.is_empty() {
            return found;
        }
        // La misma línea que elige `title`.
        let names = |l: &str| !l.trim_start_matches(['#', '-', '*', ' ', '\t']).trim().is_empty();
        let mut named = false;
        for (block, b) in self.blocks.iter().enumerate() {
            let first = if named { None } else { b.text.lines().position(names) };
            named |= first.is_some();
            let folded = fold(&b.text);
            if !words.iter().all(|w| folded.contains(w)) {
                continue;
            }
            let mut start = 0;
            let mut lines = vec![];
            for (n, (line, folded)) in b.text.split('\n').zip(folded.split('\n')).enumerate() {
                let count = words.iter().filter(|w| folded.contains(*w)).count();
                if count > 0 {
                    lines.push((count, start, line, folded, first == Some(n)));
                }
                start += line.chars().count() + 1;
            }
            let together = lines.iter().any(|l| l.0 == words.len());
            let some = if together { MOST } else { 1 };
            for (_, start, line, folded, title) in lines.into_iter().filter(|l| !together || l.0 == words.len()).take(some) {
                let hit = words.iter().filter_map(|w| Some((folded.find(w)?, *w))).min();
                let Some((byte, word)) = hit else { continue };
                let at = folded[..byte].chars().count();
                let mark = at..at + word.chars().count();
                let range = start + mark.start..start + mark.end;
                found.push(Found { place: Place { block, range }, line: line.into(), mark, title });
                if found.len() == MOST {
                    return found;
                }
            }
        }
        found
    }

    pub fn reveal(&mut self, place: Place) {
        self.reveal = Some(place);
    }

    /// Texto sin las marcas internas: los bloques van separados por una línea.
    pub fn plain(&self) -> String {
        let blocks = self.blocks.iter().map(|b| b.text.trim_end()).filter(|t| !t.trim().is_empty());
        blocks.collect::<Vec<_>>().join("\n\n----------\n\n") + "\n"
    }

    pub fn is_at(&self, path: &Path) -> bool {
        let real = |p: &Path| p.canonicalize().ok();
        self.path == path || real(&self.path).is_some_and(|p| Some(p) == real(path))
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
        let text: String = self.blocks.iter().map(|b| format!("{MARK}{}\n{}\n", b.lang.key, b.text)).collect();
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
        // Con su título, para reconocerla en la carpeta.
        let dir = closed_dir(self.path.parent().unwrap_or(Path::new(".")));
        let title = file_name(self.title().unwrap_or(""));
        let stem = title.trim_end_matches(".txt");
        let name = reserve(&dir, |n| if n == 1 { title.clone() } else { format!("{stem} {n}.txt") })?;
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

    fn insert(&mut self, ctx: &Context, at: usize, text: String, lang: Lang) {
        self.blocks.insert(at, Block::new(self.next, text, lang));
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
            let lang = self.blocks[i].lang;
            self.insert(ctx, i + 1, rest, lang);
        } else if pressed(cmd | shift, Key::Enter) {
            self.insert(ctx, last + 1, String::new(), syntax::plain());
        } else if pressed(alt | shift, Key::Enter) {
            self.insert(ctx, 0, String::new(), syntax::plain());
        } else if pressed(cmd, Key::Enter) {
            self.insert(ctx, i + 1, String::new(), syntax::plain());
        } else if pressed(alt, Key::Enter) {
            self.insert(ctx, i, String::new(), syntax::plain());
        } else if pressed(cmd, Key::L) {
            Popup::toggle_id(ctx, syntax::menu_id(self.widget(i).with("lang")));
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

    /// Nombre del lenguaje en la esquina del bloque; con un clic se cambia.
    fn language(&mut self, ui: &mut Ui, i: usize, block: Rect, active: bool) -> bool {
        let lang = self.blocks[i].lang;
        let plain = lang == syntax::plain();
        let corner = Rect::from_min_size(block.right_top() + vec2(-LABEL + 4.0, 8.0), vec2(LABEL - 12.0, 20.0));
        let sense = if active { Sense::click() } else { Sense::hover() };
        let button = ui.interact(corner, self.widget(i).with("lang"), sense);
        if !plain || i == self.current || button.hovered() {
            let color = if button.hovered() { TEXT_MID } else { TEXT_DIM };
            ui.painter().text(corner.right_center(), Align2::RIGHT_CENTER, lang.name, theme::ui(11.0), color);
        }
        let button = button.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Lenguaje del bloque (⌘L)");
        let picked = syntax::menu(&button, lang).filter(|l| *l != lang);
        if let Some(lang) = picked {
            self.blocks[i].lang = lang;
            self.current = i;
            let id = self.widget(i);
            ui.memory_mut(|m| m.request_focus(id));
        }
        picked.is_some()
    }

    pub fn show(&mut self, ui: &mut Ui, font_size: f32, active: bool) {
        let ctx = ui.ctx().clone();
        let reveal = if active { self.reveal.take().filter(|p| p.block < self.blocks.len()) } else { None };
        if let Some(Place { block, range }) = &reveal {
            self.go(&ctx, *block, false);
            let id = self.widget(*block);
            let mut state = TextEditState::load(&ctx, id).unwrap_or_default();
            let range = CCursorRange::two(CCursor::new(range.start), CCursor::new(range.end));
            state.cursor.set_char_range(Some(range));
            state.store(&ctx, id);
        }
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
                let Block { text, lang, painter, .. } = &mut self.blocks[i];
                let lang = *lang;
                let mut layouter = |ui: &Ui, text: &dyn TextBuffer, wrap: f32| {
                    let job = painter.job(text.as_str(), lang, font_size, wrap);
                    ui.fonts_mut(|f| f.layout_job(job))
                };
                let mut edit = TextEdit::multiline(text)
                    .layouter(&mut layouter)
                    .id(id)
                    .font(theme::mono(font_size, false, false))
                    .text_color(theme::indexed(256))
                    .lock_focus(true)
                    .interactive(active)
                    .frame(Frame::NONE.inner_margin(Margin { left: 18, right: LABEL as i8, top: 10, bottom: 10 }))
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
                    if reveal.is_some() {
                        let at = galley.pos_from_cursor(range.primary).translate(output.galley_pos.to_vec2());
                        ui.scroll_to_rect(at, Some(Align::Center));
                    } else if id != was || self.edges != (false, false) && changed {
                        let at = galley.pos_from_cursor(range.primary).translate(output.galley_pos.to_vec2());
                        ui.scroll_to_rect(at.expand(12.0), None);
                    }
                }
                changed |= self.language(ui, i, rect, active);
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
            let file: String = texts.iter().map(|t| format!("{MARK}text\n{t}\n")).collect();
            assert_eq!(texts_of(&file), texts);
        }
        assert_eq!(texts_of(""), [""]);
        assert_eq!(texts_of("sin marca\n∞∞∞text\notro"), ["sin marca", "otro"]);
    }

    #[test]
    fn finds_text() {
        let dir = std::env::temp_dir().join(format!("elepe-notes-find-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("n.txt");
        fs::write(&path, format!("{MARK}text\n# Diseño\nİ ñandú: canción web\n{MARK}text\nweb\notra\nCANCION\n")).unwrap();
        let note = Note::open(path);
        let find = |words: &[&str]| -> Vec<(usize, Range<usize>, String)> {
            note.find(words).into_iter().map(|f| (f.place.block, f.place.range, f.line)).collect()
        };
        assert_eq!(find(&["cancion"]), [(0, 18..25, "İ ñandú: canción web".into()), (1, 9..16, "CANCION".into())]);
        // Juntas en una línea, o repartidas en el bloque.
        assert_eq!(find(&["web", "cancion"]), [(0, 18..25, "İ ñandú: canción web".into()), (1, 0..3, "web".into())]);
        let titles = |word| note.find(&[word]).iter().map(|f| f.title).collect::<Vec<_>>();
        assert_eq!(titles("diseno"), [true]);
        assert_eq!(titles("web"), [false, false]);
        assert!(find(&["otra", "nandu"]).is_empty());
        assert!(find(&[]).is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    fn texts_of(file: &str) -> Vec<String> {
        parse(file).into_iter().map(|b| b.1).collect()
    }

    #[test]
    fn keeps_languages_and_names_closed_notes() {
        let dir = std::env::temp_dir().join(format!("elepe-notes-lang-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = "∞∞∞text\n# Plan: a/b\n∞∞∞sql\nselect 1\n∞∞∞loquesea\nfin\n";
        for (i, expected) in ["Plan- a-b.txt", "Plan- a-b 2.txt"].iter().enumerate() {
            let path = dir.join(format!("nota-{i}.txt"));
            fs::write(&path, file).unwrap();
            let mut note = Note::open(path.clone());
            assert_eq!(note.blocks.iter().map(|b| b.lang.key).collect::<Vec<_>>(), ["text", "sql"]);
            note.due = Some(0.0);
            note.flush();
            assert_eq!(fs::read_to_string(&path).unwrap(), file);
            note.discard().unwrap();
            assert_eq!(fs::read_to_string(closed_dir(&dir).join(expected)).unwrap(), file);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn exports_plain_text() {
        let dir = std::env::temp_dir().join(format!("elepe-notes-export-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("n.txt"), format!("{MARK}text\n# Uno\ndos\n{MARK}text\n\n{MARK}text\n  tres\n\n")).unwrap();
        let note = Note::open(dir.join("n.txt"));
        assert_eq!(note.plain(), "# Uno\ndos\n\n----------\n\n  tres\n");
        assert!(note.is_at(&dir.join("n.txt")) && !note.is_at(&dir.join("otra.txt")));
        assert_eq!(file_name("Reunión 3/4: plan"), "Reunión 3-4- plan.txt");
        assert_eq!((file_name(" .. "), file_name("")), ("Nota.txt".into(), "Nota.txt".into()));
        fs::remove_dir_all(dir).unwrap();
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
