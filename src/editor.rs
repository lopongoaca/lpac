//! Editor de texto sencillo, cada archivo en su propia ventana.

use std::path::{Path, PathBuf};
use std::{fs, io};

use eframe::egui::{
    Align, Align2, CentralPanel, Event, Frame, Id, Key, Layout, Margin, Modal, Modifiers, Panel, RichText,
    ScrollArea, TextBuffer, TextEdit, Ui, ViewportCommand, pos2, vec2,
};

use crate::model::{folder_name, short_path};
use crate::syntax::{self, Lang, Painter};
use crate::theme::{self, CHROME, SURFACE, TEXT_DIM, TEXT_MID};

const MAX_BYTES: u64 = 2_000_000;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Ask {
    /// Se pidió cerrar con cambios sin guardar.
    Close,
    /// El archivo cambió en disco desde que se abrió.
    Conflict,
}

pub struct Editor {
    path: PathBuf,
    text: String,
    /// Contenido conocido en disco.
    saved: String,
    lang: Lang,
    painter: Painter,
    error: Option<String>,
    ask: Option<Ask>,
    closing: bool,
    started: bool,
    pub closed: bool,
    pub quit: bool,
}

impl Editor {
    /// Falla con `InvalidData` si no es texto UTF-8 o es demasiado grande.
    pub fn open(path: &Path) -> io::Result<Self> {
        let meta = fs::metadata(path)?;
        if !meta.is_file() || meta.len() > MAX_BYTES {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let text = fs::read_to_string(path)?;
        if text.contains('\0') {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Self {
            path: path.to_path_buf(),
            lang: syntax::detect(path, &text),
            painter: Painter::default(),
            saved: text.clone(),
            text,
            error: None,
            ask: None,
            closing: false,
            started: false,
            closed: false,
            quit: false,
        })
    }

    pub fn dirty(&self) -> bool {
        self.text != self.saved
    }

    pub fn title(&self) -> String {
        format!("{}{}", if self.dirty() { "● " } else { "" }, folder_name(&self.path))
    }

    /// Guarda, salvo que otro programa haya cambiado el archivo y no se fuerce.
    fn save(&mut self, force: bool) {
        self.error = None;
        if !force {
            match fs::read(&self.path) {
                Ok(disk) if disk != self.saved.as_bytes() => {
                    self.ask = Some(Ask::Conflict);
                    return;
                },
                Err(err) if err.kind() != io::ErrorKind::NotFound => {
                    self.error = Some(err.to_string());
                    return;
                },
                _ => {},
            }
        }
        // Se escribe en el mismo archivo: conserva permisos y enlaces.
        match fs::write(&self.path, &self.text) {
            Ok(()) => {
                self.saved.clone_from(&self.text);
                self.closed = self.closing;
            },
            Err(err) => {
                self.closing = false;
                self.error = Some(err.to_string());
            },
        }
    }

    fn reload(&mut self) {
        match fs::read_to_string(&self.path) {
            Ok(text) => {
                self.saved.clone_from(&text);
                self.text = text;
                self.error = None;
            },
            Err(err) => self.error = Some(err.to_string()),
        }
    }

    fn try_close(&mut self) {
        if self.dirty() {
            self.ask = Some(Ask::Close);
        } else {
            self.closed = true;
        }
    }

    pub fn draw(&mut self, ui: &mut Ui, font_size: f32) {
        let ctx = ui.ctx().clone();
        if !self.started {
            ctx.send_viewport_cmd(ViewportCommand::SetTheme(eframe::egui::SystemTheme::Dark));
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            self.try_close();
            if !self.closed {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            }
        }
        // Al volver a la ventana se recoge lo que otro programa haya cambiado.
        let returned = ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::WindowFocused(true))));
        if returned && !self.dirty() && fs::read(&self.path).is_ok_and(|d| d != self.saved.as_bytes()) {
            self.reload();
        }
        let pressed = |key| ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, key));
        if self.ask.is_none() {
            if pressed(Key::S) {
                self.save(false);
            }
            if pressed(Key::W) {
                self.try_close();
            }
        }
        if pressed(Key::Q) {
            self.quit = true;
        }

        Panel::bottom("status")
            .frame(Frame::NONE.fill(CHROME).inner_margin(Margin::symmetric(12, 5)))
            .show_separator_line(false)
            .show(ui, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let state = match &self.error {
                        Some(error) => RichText::new(format!("Error: {error}")).color(theme::SESSION_COLORS[5].1),
                        None if self.dirty() => RichText::new("Sin guardar · ⌘S").color(TEXT_MID),
                        None => RichText::new("Guardado").color(TEXT_DIM),
                    };
                    ui.label(state.font(theme::ui(11.0)));
                    ui.add_space(8.0);
                    let name = RichText::new(self.lang.name).font(theme::ui(11.0)).color(TEXT_MID);
                    let button = ui.add(eframe::egui::Button::new(name).frame(false)).on_hover_text("Cambiar lenguaje");
                    if let Some(lang) = syntax::menu(&button, self.lang) {
                        self.lang = lang;
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let path = RichText::new(short_path(&self.path)).font(theme::ui(11.0)).color(TEXT_DIM);
                        ui.add(eframe::egui::Label::new(path).truncate());
                    });
                });
            });
        CentralPanel::default().frame(Frame::NONE.fill(SURFACE)).show(ui, |ui| self.body(ui, font_size));
        self.dialog(ui);
    }

    fn body(&mut self, ui: &mut Ui, font_size: f32) {
        let font = theme::mono(font_size, false, false);
        let digit = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
        let lines = self.text.bytes().filter(|b| *b == b'\n').count() + 1;
        let gutter = digit * (lines.to_string().len().max(3) as f32 + 2.0);
        let view = ui.available_size();
        let id = Id::new(("editor", &self.path));
        let (painter, lang) = (&mut self.painter, self.lang);
        let mut layouter = |ui: &Ui, text: &dyn TextBuffer, _wrap: f32| {
            // Sin ajuste de línea: cada fila es una línea del archivo.
            let job = painter.job(text.as_str(), lang, font_size, f32::INFINITY);
            ui.fonts_mut(|f| f.layout_job(job))
        };
        ScrollArea::both().auto_shrink(false).show(ui, |ui| {
            let left = ui.max_rect().left();
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(gutter);
                let output = TextEdit::multiline(&mut self.text)
                    .id(id)
                    .code_editor()
                    .frame(Frame::NONE)
                    .margin(Margin::symmetric(4, 8))
                    .desired_width((view.x - gutter - 8.0).max(50.0))
                    .min_size(vec2(0.0, view.y - 4.0))
                    .layouter(&mut layouter)
                    .show(ui);
                if !self.started {
                    self.started = true;
                    ui.memory_mut(|m| m.request_focus(id));
                }
                let clip = ui.clip_rect();
                for (i, row) in output.galley.rows.iter().enumerate() {
                    let y = output.galley_pos.y + row.pos.y;
                    if y > clip.bottom() {
                        break;
                    }
                    if y + row.size.y >= clip.top() {
                        let at = pos2(left + gutter - digit, y);
                        ui.painter().text(at, Align2::RIGHT_TOP, (i + 1).to_string(), font.clone(), TEXT_DIM);
                    }
                }
            });
        });
    }

    fn dialog(&mut self, ui: &Ui) {
        let Some(ask) = self.ask else { return };
        let (title, detail, options) = match ask {
            Ask::Close => ("¿Guardar los cambios?", "Si no los guardas se pierden.", ["Guardar", "No guardar"]),
            Ask::Conflict => (
                "El archivo cambió en disco",
                "Otro programa lo modificó mientras lo editabas.",
                ["Usar mi versión", "Cargar la del disco"],
            ),
        };
        let mut answer = None;
        let frame = Frame::popup(ui.style()).inner_margin(18).corner_radius(10);
        let modal = Modal::new(Id::new(("ask", &self.path))).frame(frame).show(ui.ctx(), |ui| {
            ui.set_width(330.0);
            ui.label(RichText::new(title).font(theme::ui_medium(14.0)));
            ui.add_space(4.0);
            ui.label(RichText::new(detail).color(TEXT_MID));
            ui.add_space(12.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().button_padding = vec2(10.0, 4.0);
                for (i, option) in options.iter().enumerate() {
                    if ui.button(*option).clicked() {
                        answer = Some(i);
                    }
                }
                if ui.button("Cancelar").clicked() {
                    answer = Some(2);
                }
            });
        });
        if modal.should_close() {
            answer = Some(2);
        }
        let Some(answer) = answer else { return };
        self.ask = None;
        match (ask, answer) {
            (Ask::Close, 0) => {
                self.closing = true;
                self.save(false);
            },
            (Ask::Close, 1) => self.closed = true,
            (Ask::Conflict, 0) => self.save(true),
            (Ask::Conflict, 1) => {
                self.closing = false;
                self.reload();
            },
            _ => self.closing = false,
        }
        ui.ctx().request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_never_overwrites_silently() {
        let path = std::env::temp_dir().join(format!("elepe-edit-{}.txt", std::process::id()));
        fs::write(&path, "uno\n").unwrap();
        let mut e = Editor::open(&path).unwrap();
        assert!(!e.dirty());
        e.text.push_str("dós\n");
        assert!(e.dirty());
        e.save(false);
        assert!(!e.dirty());
        assert_eq!(fs::read_to_string(&path).unwrap(), "uno\ndós\n");

        fs::write(&path, "de otro\n").unwrap();
        e.text.push('x');
        e.try_close();
        assert!(!e.closed && e.ask == Some(Ask::Close));
        e.closing = true;
        e.save(false);
        assert_eq!(e.ask, Some(Ask::Conflict));
        assert!(!e.closed);
        assert_eq!(fs::read_to_string(&path).unwrap(), "de otro\n");
        e.save(true);
        assert!(e.closed);
        assert_eq!(fs::read_to_string(&path).unwrap(), "uno\ndós\nx");
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn refuses_binaries() {
        assert!(Editor::open(Path::new("/bin/ls")).is_err());
        assert!(Editor::open(Path::new("/tmp")).is_err());
    }
}
