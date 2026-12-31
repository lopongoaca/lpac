//! Dibuja una consola y le envía teclado y ratón.

use std::sync::Arc;

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::CursorShape;
use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{
    self, Align2, Color32, CursorIcon, Event, EventFilter, ImeEvent, MouseWheelUnit, Painter,
    PointerButton, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};

use crate::images::{self, Image, Images, Tile};
use crate::terminal::Terminal;
use crate::{glyphs, keys, theme};

/// Estado de la vista que sobrevive entre cuadros.
#[derive(Default)]
pub struct View {
    scroll: f32,
    preedit: String,
    /// Botón que se está reportando al programa y última celda enviada.
    reporting: Option<u8>,
    last_cell: (usize, usize),
    focused: bool,
    /// Imagen en la que se hizo clic, para verla en grande.
    pub zoom: Option<Arc<Image>>,
    /// Imagen copiada que espera a pegarse, en PNG.
    pub paste: Option<Vec<u8>>,
}

struct Metrics {
    cell: Vec2,
    spacing: f32,
    px: f32,
}

impl Metrics {
    fn new(ui: &Ui, size: f32) -> Self {
        let font = theme::mono(size, false, false);
        let ppp = ui.ctx().pixels_per_point();
        let (advance, height) = ui.fonts_mut(|f| (f.glyph_width(&font, 'M'), f.row_height(&font)));
        // Celdas en píxeles enteros: rejilla exacta y texto nítido.
        let width = (advance * ppp).round().max(1.0) / ppp;
        let height = (height * ppp).round().max(1.0) / ppp;
        Self { cell: vec2(width, height), spacing: width - advance, px: 1.0 / ppp }
    }
}

pub fn show(ui: &mut Ui, terminal: &mut Terminal, view: &mut View, font_size: f32, active: bool, wants_focus: bool) {
    let area = ui.available_rect_before_wrap();
    let response = ui.allocate_rect(area, Sense::click_and_drag());
    let m = Metrics::new(ui, font_size);

    let inner = area.shrink2(vec2(10.0, 6.0));
    let cols = (inner.width() / m.cell.x).floor().max(2.0) as usize;
    let lines = (inner.height() / m.cell.y).floor().max(1.0) as usize;
    let ppp = ui.ctx().pixels_per_point();
    terminal.resize(cols, lines, (m.cell.x * ppp) as u16, (m.cell.y * ppp) as u16);
    let snap = |v: f32| (v * ppp).round() / ppp;
    let origin = pos2(snap(inner.left()), snap(inner.top()));

    if wants_focus && !response.has_focus() {
        response.request_focus();
    }
    // Entre paneles solo escribe el que está en uso.
    let typing = active && response.has_focus();
    let focused = typing && ui.input(|i| i.focused);
    if typing {
        let filter = EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };
        ui.memory_mut(|mem| mem.set_focus_lock_filter(response.id, filter));
        keyboard(ui, terminal, view);
    }
    // Por ssh la ruta no existiría al otro lado.
    #[cfg(target_os = "macos")]
    if let Some(png) = view.paste.take().filter(|_| typing && !terminal.is_remote()) {
        match crate::clipboard::save(&png, &std::env::temp_dir()) {
            Ok(path) => {
                let mode = *terminal.term.lock().mode();
                terminal.term.lock().scroll_display(Scroll::Bottom);
                terminal.write(keys::paste(&path.to_string_lossy(), mode));
            },
            Err(err) => eprintln!("no se pudo pegar la imagen: {err}"),
        }
    }
    if focused != view.focused {
        view.focused = focused;
        if terminal.term.lock().mode().contains(TermMode::FOCUS_IN_OUT) {
            terminal.write(if focused { "\x1b[I" } else { "\x1b[O" });
        }
    }
    pointer(ui, &response, terminal, view, origin, m.cell);

    let term = terminal.term.lock();
    let painter = ui.painter_at(area);
    let cursor = paint(&painter, &term, &m, origin, font_size, focused, &view.preedit, &terminal.images);
    if typing {
        // Activa el IME del sistema: teclas muertas (´ + a), emoji, etc.
        ui.output_mut(|o| {
            o.ime = Some(egui::output::IMEOutput {
                rect: cursor,
                cursor_rect: cursor,
                should_interrupt_composition: false,
            });
        });
    }
}

fn keyboard(ui: &Ui, terminal: &Terminal, view: &mut View) {
    let events = ui.input(|i| i.events.clone());
    for event in events {
        let mode = *terminal.term.lock().mode();
        let bytes = match event {
            Event::Text(text) => text.into_bytes(),
            Event::Ime(ImeEvent::Commit(text)) => {
                view.preedit.clear();
                text.into_bytes()
            },
            Event::Ime(ImeEvent::Preedit { text, .. }) => {
                view.preedit = text;
                continue;
            },
            Event::Paste(text) => keys::paste(&text, mode),
            Event::Copy => {
                if let Some(text) = terminal.term.lock().selection_to_string().filter(|t| !t.is_empty()) {
                    ui.ctx().copy_text(text);
                }
                continue;
            },
            Event::Key { key, pressed: true, modifiers, .. } if view.preedit.is_empty() => {
                match keys::encode(key, modifiers, mode) {
                    Some(bytes) => bytes,
                    None => continue,
                }
            },
            _ => continue,
        };
        let mut term = terminal.term.lock();
        term.selection = None;
        term.scroll_display(Scroll::Bottom);
        drop(term);
        terminal.write(bytes);
    }
}

fn pointer(ui: &Ui, response: &Response, terminal: &Terminal, view: &mut View, origin: Pos2, cell: Vec2) {
    let (pos, modifiers) = ui.input(|i| (i.pointer.latest_pos(), i.modifiers));
    let Some(pos) = pos else { return };
    let mut term = terminal.term.lock();
    let mode = *term.mode();
    let (cols, lines) = (term.columns(), term.screen_lines());

    let at = (pos - origin) / cell;
    let col = (at.x.max(0.0) as usize).min(cols - 1);
    let row = (at.y.max(0.0) as usize).min(lines - 1);
    let side = if at.x - col as f32 > 0.5 { Side::Right } else { Side::Left };
    let point = Point::new(Line(row as i32 - term.grid().display_offset() as i32), Column(col));
    let inside = response.contains_pointer();
    // Una imagen se amplía; el programa no se entera del clic.
    let over = inside && at.x >= 0.0 && at.y >= 0.0 && at.x < cols as f32 && at.y < lines as f32;
    let image = tile_at(&term, point).filter(|_| over && !modifiers.shift && view.reporting.is_none());
    if let Some((image, _)) = image.and_then(|t| terminal.images.get(t)) {
        ui.set_cursor_icon(CursorIcon::ZoomIn);
        if response.clicked() {
            view.zoom = Some(image);
        }
        if ui.input(|i| i.pointer.primary_down() || i.pointer.primary_released()) {
            return;
        }
    }
    // Con Shift se selecciona aunque el programa capture el ratón.
    let report = mode.intersects(TermMode::MOUSE_MODE) && !modifiers.shift && !modifiers.command;

    if inside {
        let link = modifiers.command.then(|| link_at(&term, point)).flatten();
        ui.set_cursor_icon(match (&link, report) {
            _ if image.is_some() => CursorIcon::ZoomIn,
            (Some(_), _) => CursorIcon::PointingHand,
            (None, true) => CursorIcon::Default,
            (None, false) => CursorIcon::Text,
        });
        if let Some(url) = link.filter(|_| response.clicked()) {
            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
            return;
        }
    }

    // Rueda / trackpad.
    let mut wheel = 0.0;
    if inside {
        ui.input(|i| {
            for event in &i.events {
                if let Event::MouseWheel { unit, delta, .. } = event {
                    wheel += match unit {
                        MouseWheelUnit::Point => delta.y / cell.y,
                        MouseWheelUnit::Line => delta.y * 3.0,
                        MouseWheelUnit::Page => delta.y * lines as f32,
                    };
                }
            }
        });
    }
    if wheel != 0.0 {
        view.scroll += wheel;
        let steps = view.scroll.trunc();
        view.scroll -= steps;
        let count = steps.abs() as usize;
        if report {
            let button = if steps > 0.0 { 64 } else { 65 };
            let one = keys::mouse(button, col, row, true, modifiers, mode);
            terminal.write(one.repeat(count));
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            let arrow: &[u8] = match (mode.contains(TermMode::APP_CURSOR), steps > 0.0) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1bOB",
                (false, true) => b"\x1b[A",
                (false, false) => b"\x1b[B",
            };
            terminal.write(arrow.repeat(count));
        } else {
            term.scroll_display(Scroll::Delta(steps as i32));
        }
    }

    // Reporte de botones a programas que usan el ratón.
    let buttons = [(PointerButton::Primary, 0), (PointerButton::Middle, 1), (PointerButton::Secondary, 2)];
    for (button, code) in buttons {
        let (pressed, released) = ui.input(|i| (i.pointer.button_pressed(button), i.pointer.button_released(button)));
        if pressed && report && inside {
            term.selection = None;
            view.reporting = Some(code);
            view.last_cell = (col, row);
            terminal.write(keys::mouse(code, col, row, true, modifiers, mode));
        }
        if released && view.reporting == Some(code) {
            view.reporting = None;
            terminal.write(keys::mouse(code, col, row, false, modifiers, mode));
        }
    }
    if (col, row) != view.last_cell {
        let drag = mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION);
        match view.reporting {
            Some(code) if drag => terminal.write(keys::mouse(32 + code, col, row, true, modifiers, mode)),
            None if report && inside && mode.contains(TermMode::MOUSE_MOTION) => {
                terminal.write(keys::mouse(35, col, row, true, modifiers, mode));
            },
            _ => {},
        }
        view.last_cell = (col, row);
    }
    if view.reporting.is_some() || report {
        return;
    }

    // Selección.
    if response.triple_clicked() {
        term.selection = Some(Selection::new(SelectionType::Lines, point, side));
    } else if response.double_clicked() {
        term.selection = Some(Selection::new(SelectionType::Semantic, point, side));
    } else if inside && ui.input(|i| i.pointer.primary_pressed()) {
        let ty = if modifiers.alt { SelectionType::Block } else { SelectionType::Simple };
        term.selection = Some(Selection::new(ty, point, side));
    } else if response.dragged_by(PointerButton::Primary) {
        if let Some(selection) = &mut term.selection {
            selection.update(point, side);
        }
        // Al arrastrar fuera del borde se desplaza el historial.
        let beyond = if at.y < 0.0 { 1 } else if at.y > lines as f32 { -1 } else { 0 };
        if beyond != 0 && !mode.contains(TermMode::ALT_SCREEN) {
            term.scroll_display(Scroll::Delta(beyond));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(30));
        }
    }
}

/// El pedazo de imagen de esa celda, si lo es.
fn tile_at<T>(term: &Term<T>, point: Point) -> Option<Tile> {
    let row = &term.grid()[point.line];
    if row[point.column].c != images::PLACEHOLDER {
        return None;
    }
    // Las celdas pueden depender de la anterior.
    (0..=point.column.0).fold(None, |left, col| Tile::of(&row[Column(col)], left))
}

/// URL bajo el cursor: enlace OSC 8 o texto que empiece por http(s)://.
fn link_at<T>(term: &Term<T>, point: Point) -> Option<String> {
    let safe = |url: &str| ["http://", "https://", "mailto:"].iter().any(|p| url.starts_with(p));
    if let Some(link) = term.grid()[point].hyperlink() {
        return Some(link.uri().to_owned()).filter(|u| safe(u));
    }
    // Une las líneas partidas por el ancho de la ventana.
    let last = Column(term.columns() - 1);
    let wraps = |line: Line| term.grid()[line][last].flags.contains(Flags::WRAPLINE);
    let (mut start, mut end) = (point.line, point.line);
    while start > term.topmost_line() && wraps(start - 1) {
        start -= 1;
    }
    while end < term.bottommost_line() && wraps(end) {
        end += 1;
    }
    let mut text = Vec::new();
    let mut line = start;
    while line <= end {
        text.extend((0..term.columns()).map(|c| term.grid()[line][Column(c)].c));
        line += 1;
    }
    let index = (point.line - start).0 as usize * term.columns() + point.column.0;
    url_around(&text, index).filter(|u| safe(u))
}

fn url_around(text: &[char], index: usize) -> Option<String> {
    let stop = |c: &char| c.is_whitespace() || c.is_control() || "\"'<>`{}|\\^│".contains(*c);
    if stop(text.get(index)?) {
        return None;
    }
    let start = text[..index].iter().rposition(stop).map_or(0, |i| i + 1);
    let end = text[index..].iter().position(stop).map_or(text.len(), |i| index + i);
    let word: String = text[start..end].iter().collect();
    let url = &word[word.find("https://").or_else(|| word.find("http://"))?..];
    let mut url = url.trim_end_matches(['.', ',', ';', ':', '!', '?', '*']);
    while url.ends_with(')') && url.matches(')').count() > url.matches('(').count() {
        url = &url[..url.len() - 1];
    }
    Some(url.to_owned())
}

fn colors(cell: &Cell, palette: &alacritty_terminal::term::color::Colors) -> (Color32, Color32) {
    let mut fg = theme::resolve(cell.fg, palette);
    let mut bg = theme::resolve(cell.bg, palette);
    if cell.flags.contains(Flags::DIM) {
        fg = theme::dim(fg);
    }
    if cell.flags.contains(Flags::INVERSE) {
        std::mem::swap(&mut fg, &mut bg);
    }
    (fg, bg)
}

/// Devuelve el rectángulo del cursor.
fn paint<T: EventListener>(
    painter: &Painter,
    term: &Term<T>,
    m: &Metrics,
    origin: Pos2,
    font_size: f32,
    focused: bool,
    preedit: &str,
    images: &Images,
) -> Rect {
    let content = term.renderable_content();
    let offset = content.display_offset as i32;
    let palette = content.colors;
    let cell_rect = |row: i32, col: usize, span: usize| {
        let min = origin + vec2(col as f32 * m.cell.x, row as f32 * m.cell.y);
        Rect::from_min_size(min, vec2(m.cell.x * span as f32, m.cell.y))
    };

    let cur = content.cursor;
    let cursor_row = cur.point.line.0 + offset;
    let cursor_span = if term.grid()[cur.point].flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
    let cursor_rect = cell_rect(cursor_row, cur.point.column.0, cursor_span);
    let cursor_on = cur.shape != CursorShape::Hidden && cursor_row < term.screen_lines() as i32;
    let solid = cursor_on && focused && cur.shape == CursorShape::Block && preedit.is_empty();
    let cursor_color = palette[258].map_or(theme::indexed(258), |c| Color32::from_rgb(c.r, c.g, c.b));

    let regular = theme::mono(font_size, false, false);
    let mut backgrounds = Vec::new();
    let mut special = Vec::new();
    let mut texts = Vec::new();
    // Cada imagen, dónde empieza y qué parte se ve.
    let mut pictures: Vec<(Tile, Pos2, Rect)> = Vec::new();

    for row in 0..term.screen_lines() as i32 {
        let line = Line(row - offset);
        let cells = &term.grid()[line];
        let mut job = LayoutJob {
            wrap: TextWrapping::no_max_width(),
            break_on_newline: false,
            ..Default::default()
        };
        let mut style: Option<(Color32, Flags)> = None;
        let mut run = String::new();
        let mut blank = true;
        let mut bg_run: Option<(usize, usize, Color32)> = None;
        let mut left = None;

        for col in 0..term.columns() {
            let cell = &cells[Column(col)];
            let point = Point::new(line, Column(col));
            let (mut fg, mut bg) = colors(cell, palette);
            if content.selection.is_some_and(|s| s.contains(point)) {
                bg = theme::SELECTION;
            }
            if solid && point == cur.point {
                (fg, bg) = (theme::SURFACE, cursor_color);
            }

            match &mut bg_run {
                Some((_, end, color)) if *end == col && *color == bg => *end += 1,
                _ => {
                    backgrounds.extend(bg_run.replace((col, col + 1, bg)));
                },
            }

            // Lo que no encaja en la rejilla de la fuente se dibuja aparte y
            // deja un hueco en la línea.
            let flags = cell.flags;
            let hidden = flags.intersects(Flags::HIDDEN | Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER);
            left = Tile::of(cell, left);
            if let Some(tile) = left {
                let rect = cell_rect(row, col, 1);
                let start = rect.min - vec2(tile.col as f32 * m.cell.x, tile.row as f32 * m.cell.y);
                let near = |p: Pos2| (p - start).length() < 0.5;
                match pictures.iter_mut().find(|(t, p, _)| t.same(&tile) && near(*p)) {
                    Some((.., seen)) => *seen = seen.union(rect),
                    None => pictures.push((tile, start, rect)),
                }
            }
            let hidden = hidden || left.is_some();
            let mut c = if hidden || cell.c.is_control() { ' ' } else { cell.c };
            if left.is_none() && (!c.is_ascii() || cell.zerowidth().is_some()) {
                let wide = flags.contains(Flags::WIDE_CHAR);
                let plain = !wide && cell.zerowidth().is_none();
                let fits = plain && !glyphs::is_drawn(c) && {
                    let width = painter.fonts_mut(|f| f.glyph_width(&regular, c));
                    (width + m.spacing - m.cell.x).abs() < 0.02
                };
                if !fits {
                    special.push((cell_rect(row, col, 1 + wide as usize), cell, c, fg));
                    c = ' ';
                }
            }

            let keep = Flags::BOLD | Flags::ITALIC | Flags::ALL_UNDERLINES | Flags::STRIKEOUT;
            let next = (fg, flags & keep);
            // Un espacio sin subrayado no necesita cortar el tramo.
            let invisible = c == ' ' && !flags.intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT);
            let inherits = invisible
                && style.is_some_and(|(_, f)| !f.intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT));
            if style != Some(next) && !inherits {
                if let Some(style) = style {
                    push_run(&mut job, &mut run, style, font_size, m);
                }
                style = Some(next);
            }
            blank &= invisible;
            run.push(c);
        }
        backgrounds.extend(bg_run);
        if let Some(style) = style.filter(|_| !blank) {
            push_run(&mut job, &mut run, style, font_size, m);
            texts.push((cell_rect(row, 0, 1).min, job));
        }
        for (start, end, color) in backgrounds.drain(..) {
            if color != theme::SURFACE {
                painter.rect_filled(cell_rect(row, start, end - start), 0, color);
            }
        }
    }

    for (pos, job) in texts {
        let galley = painter.layout_job(job);
        painter.galley(pos, galley, theme::TEXT);
    }
    for (tile, start, seen) in pictures {
        let Some((image, (cols, rows))) = images.get(tile) else { continue };
        let space = Rect::from_min_size(start, vec2(cols as f32 * m.cell.x, rows as f32 * m.cell.y));
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        let clip = seen.intersect(painter.clip_rect());
        painter.with_clip_rect(clip).image(image.texture.id(), images::fit(image.size, space), uv, Color32::WHITE);
    }
    for (rect, cell, c, fg) in special {
        if glyphs::draw(painter, rect, c, fg, m.px) {
            continue;
        }
        let mut text = String::from(c);
        text.extend(cell.zerowidth().into_iter().flatten().filter(|c| **c != '\u{fe0f}'));
        let bold = cell.flags.contains(Flags::BOLD);
        let italic = cell.flags.contains(Flags::ITALIC);
        let font = theme::mono(font_size, bold, italic);
        let mut galley = painter.layout_no_wrap(text.clone(), font, fg);
        let excess = galley.size().x / rect.width();
        if excess > 1.02 {
            galley = painter.layout_no_wrap(text, theme::mono(font_size / excess, bold, italic), fg);
        }
        let pos = Align2::CENTER_CENTER.anchor_size(rect.center(), galley.size()).min;
        painter.galley(pos, galley, fg);
    }

    if !preedit.is_empty() {
        let galley = painter.layout_no_wrap(preedit.to_owned(), regular, theme::TEXT);
        let rect = Rect::from_min_size(cursor_rect.min, vec2(galley.size().x, m.cell.y));
        painter.rect_filled(rect, 0, theme::SELECTED);
        painter.hline(rect.x_range(), rect.bottom() - m.px, Stroke::new(m.px * 2.0, theme::ACCENT));
        painter.galley(rect.min, galley, theme::TEXT);
    } else if cursor_on && !solid {
        let mut r = cursor_rect;
        match cur.shape {
            CursorShape::Beam if focused => {
                r.set_width(2.0);
                painter.rect_filled(r, 0, cursor_color);
            },
            CursorShape::Underline if focused => {
                r.set_top(r.bottom() - 2.0);
                painter.rect_filled(r, 0, cursor_color);
            },
            _ => {
                painter.rect_stroke(r, 0, Stroke::new(1.0, theme::TEXT_DIM), StrokeKind::Inside);
            },
        }
    }

    // Marca de posición al ver el historial.
    let history = term.history_size();
    if offset > 0 && history > 0 {
        let clip = painter.clip_rect();
        let total = (history + term.screen_lines()) as f32;
        let height = (clip.height() * term.screen_lines() as f32 / total).max(24.0);
        let top = clip.top() + (clip.height() - height) * (1.0 - offset as f32 / history as f32);
        let bar = Rect::from_min_size(pos2(clip.right() - 6.0, top), vec2(4.0, height));
        painter.rect_filled(bar, 2, theme::TEXT_DIM.gamma_multiply(0.6));
    }
    cursor_rect
}

fn push_run(job: &mut LayoutJob, run: &mut String, (color, flags): (Color32, Flags), size: f32, m: &Metrics) {
    let line = |on: bool| if on { Stroke::new(m.px.max(1.0), color) } else { Stroke::NONE };
    let format = TextFormat {
        font_id: theme::mono(size, flags.contains(Flags::BOLD), flags.contains(Flags::ITALIC)),
        extra_letter_spacing: m.spacing,
        line_height: Some(m.cell.y),
        color,
        underline: line(flags.intersects(Flags::ALL_UNDERLINES)),
        strikethrough: line(flags.contains(Flags::STRIKEOUT)),
        ..Default::default()
    };
    job.append(run, 0.0, format);
    run.clear();
}

/// Escapa una ruta para pegarla en el shell.
pub fn quote_path(path: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || "/._-~+,@%=:".contains(c);
    path.chars().flat_map(|c| (!plain(c)).then_some('\\').into_iter().chain([c])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str, index: usize) -> Option<String> {
        url_around(&text.chars().collect::<Vec<_>>(), index)
    }

    #[test]
    fn finds_urls() {
        assert_eq!(url("ver https://a.co/x_(y)). fin", 8).unwrap(), "https://a.co/x_(y)");
        assert_eq!(url("(http://localhost:3000),", 5).unwrap(), "http://localhost:3000");
        assert_eq!(url("nada aquí", 2), None);
        assert_eq!(url("https://a.co fin", 13), None);
    }

    #[test]
    fn quotes_paths() {
        assert_eq!(quote_path("/a b/ñ(1).png"), "/a\\ b/ñ\\(1\\).png");
    }
}
