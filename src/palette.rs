//! Buscador de sesiones y de texto en las notas (⇧⌘P).

use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{
    Align2, Area, Color32, Context, Frame, Id as UiId, Key, Modifiers, Order, Rect, ScrollArea, Sense, Stroke,
    TextEdit, Ui, pos2, vec2,
};

use crate::app::clipped;
use crate::model::Id;
use crate::notes::{Found, Place};
use crate::theme::{self, ACCENT, SELECTED, TEXT, TEXT_DIM, TEXT_MID};

const ROW: f32 = 28.0;

/// Una sesión, o una de sus consolas cuando coincide por nombre.
pub struct Entry {
    pub session: Id,
    pub tab: Option<usize>,
    /// Servidor sin sesión abierta; `session` no cuenta.
    pub host: Option<String>,
    pub title: String,
    pub detail: String,
    pub color: Color32,
}

/// Una línea de una nota que coincide.
pub struct Hit {
    pub session: Id,
    pub tab: usize,
    pub found: Found,
    pub detail: String,
    pub color: Color32,
}

#[derive(Default)]
pub struct Palette {
    query: String,
    /// Notas que coinciden; se buscan solo cuando cambia lo escrito.
    hits: Vec<Hit>,
    index: usize,
}

pub enum Outcome {
    Open,
    Close,
    Pick(Id, Option<usize>, Option<Place>),
    Connect(String),
}

/// Minúsculas y sin tildes, para que "sesion" encuentre "Sesión".
/// Cada carácter da uno solo, así las posiciones sirven para el original.
pub fn fold(text: &str) -> String {
    text.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .map(|c| match c {
            'á' | 'à' | 'ä' => 'a',
            'é' | 'è' | 'ë' => 'e',
            'í' | 'ì' | 'ï' => 'i',
            'ó' | 'ò' | 'ö' => 'o',
            'ú' | 'ù' | 'ü' => 'u',
            'ñ' => 'n',
            c => c,
        })
        .collect()
}

/// Cada palabra debe aparecer. Primero lo que coincide en el título.
fn search<'a>(entries: &'a [Entry], query: &str) -> Vec<&'a Entry> {
    let query = fold(query);
    let words: Vec<&str> = query.split_whitespace().collect();
    let mut found: Vec<(u8, &Entry)> = entries
        .iter()
        .filter(|e| e.tab.is_none() || !words.is_empty())
        .filter_map(|e| {
            let title = fold(&e.title);
            let in_title = words.iter().all(|w| title.contains(w));
            // Las consolas solo salen por su propio nombre; si no, sobran.
            let all = format!("{title} {}", fold(&e.detail));
            let matches = in_title || (e.tab.is_none() && words.iter().all(|w| all.contains(w)));
            let starts = words.first().is_none_or(|w| title.starts_with(w));
            matches.then_some((if in_title && starts { 0 } else if in_title { 1 } else { 2 }, e))
        })
        .collect();
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, e)| e).collect()
}

/// Recorta el principio de una línea larga para que se vea lo que coincide.
fn excerpt(found: &Found) -> [String; 3] {
    const BEFORE: usize = 14;
    let chars: Vec<char> = found.line.chars().map(|c| if c == '\t' { ' ' } else { c }).collect();
    let (start, end) = (found.mark.start, found.mark.end);
    let from = if start > BEFORE + 8 { start - BEFORE } else { 0 };
    let text = |range: &[char]| range.iter().collect::<String>();
    let before = text(&chars[from..start]);
    let before = if from > 0 { format!("…{}", before.trim_start()) } else { before.trim_start().to_owned() };
    // Basta con lo que cabe en la fila.
    [before, text(&chars[start..end]), text(&chars[end..chars.len().min(end + 200)])]
}

fn marked(ui: &Ui, rect: Rect, found: &Found, ink: Color32) {
    let mut job = LayoutJob::default();
    for (text, color) in excerpt(found).iter().zip([ink, ACCENT, ink]) {
        job.append(text, 0.0, TextFormat::simple(theme::ui(12.5), color));
    }
    job.wrap = TextWrapping::truncate_at_width(rect.width());
    let galley = ui.painter().layout_job(job);
    let y = rect.center().y - galley.size().y / 2.0;
    ui.painter().galley(pos2(rect.left(), y), galley, ink);
}

impl Palette {
    /// `find` busca en las notas las palabras escritas.
    pub fn show(&mut self, ctx: &Context, entries: &[Entry], find: impl Fn(&[&str]) -> Vec<Hit>) -> Outcome {
        let key = |k| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        let (up, down) = (key(Key::ArrowUp), key(Key::ArrowDown));
        let (enter, escape) = (key(Key::Enter), key(Key::Escape));
        if escape {
            return Outcome::Close;
        }
        let mut outcome = Outcome::Open;
        let width = (ctx.content_rect().width() - 40.0).min(440.0);
        let area = Area::new(UiId::new("palette"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_TOP, vec2(0.0, 70.0))
            .show(ctx, |ui| {
                Frame::popup(ui.style()).inner_margin(8).corner_radius(10).show(ui, |ui| {
                    ui.set_width(width);
                    let edit = TextEdit::singleline(&mut self.query)
                        .id(UiId::new("palette-query"))
                        .font(theme::ui(13.5))
                        .hint_text("Buscar sesiones, notas y servidores…")
                        .frame(Frame::NONE.inner_margin(6))
                        .desired_width(width);
                    let response = ui.add(edit);
                    if !response.has_focus() {
                        response.request_focus();
                    }
                    if response.changed() {
                        self.index = 0;
                        let query = fold(&self.query);
                        let words: Vec<&str> = query.split_whitespace().collect();
                        // Una sola letra está en casi todas las líneas.
                        let enough = words.iter().any(|w| w.chars().count() > 1);
                        self.hits = if enough { find(&words) } else { vec![] };
                    }
                    let found = search(entries, &self.query);
                    let last = (found.len() + self.hits.len()).saturating_sub(1);
                    self.index = match (up, down) {
                        (true, _) if self.index == 0 => last,
                        (true, _) => self.index - 1,
                        (_, true) if self.index >= last => 0,
                        (_, true) => self.index + 1,
                        _ => self.index.min(last),
                    };
                    let hits = &self.hits;
                    let pick = |i: usize| match found.get(i) {
                        Some(Entry { host: Some(host), .. }) => Some(Outcome::Connect(host.clone())),
                        Some(e) => Some(Outcome::Pick(e.session, e.tab, None)),
                        None => hits
                            .get(i - found.len())
                            .map(|h| Outcome::Pick(h.session, Some(h.tab), Some(h.found.place.clone()))),
                    };
                    if enter && let Some(picked) = pick(self.index) {
                        outcome = picked;
                    }
                    ui.painter().hline(
                        ui.max_rect().x_range(),
                        ui.cursor().top(),
                        Stroke::new(1.0, ui.visuals().window_stroke.color),
                    );
                    ui.add_space(4.0);
                    if found.is_empty() && hits.is_empty() {
                        let (rect, _) = ui.allocate_exact_size(vec2(width, ROW), Sense::hover());
                        clipped(ui, rect.shrink2(vec2(8.0, 0.0)), "Sin resultados", theme::ui(12.0), TEXT_DIM);
                    }
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ScrollArea::vertical().max_height(ROW * 9.0).show(ui, |ui| {
                        for i in 0..found.len() + hits.len() {
                            let (rect, response) = ui.allocate_exact_size(vec2(width, ROW), Sense::click());
                            let selected = i == self.index;
                            if selected && (up || down) {
                                response.scroll_to_me(None);
                            }
                            if selected || response.hovered() {
                                let fill = if selected { SELECTED } else { theme::HOVER };
                                ui.painter().rect_filled(rect, 6, fill);
                            }
                            let entry = found.get(i);
                            let (color, about) = match entry {
                                Some(e) => (e.color, &e.detail),
                                None => (hits[i - found.len()].color, &hits[i - found.len()].detail),
                            };
                            let dot = rect.left_center() + vec2(12.0, 0.0);
                            ui.painter().rect_filled(Rect::from_center_size(dot, vec2(7.0, 7.0)), 2, color);
                            // Las líneas de notas necesitan más espacio que los nombres.
                            let middle = rect.left() + rect.width() * if entry.is_some() { 0.5 } else { 0.68 };
                            let mut title = rect;
                            title.min.x += 24.0;
                            title.max.x = middle;
                            let ink = if selected { TEXT } else { TEXT_MID };
                            match entry {
                                Some(e) => clipped(ui, title, &e.title, theme::ui(12.5), ink),
                                None => marked(ui, title, &hits[i - found.len()].found, ink),
                            }
                            let mut detail = rect;
                            detail.min.x = middle + 8.0;
                            detail.max.x -= 8.0;
                            clipped(ui, detail, about, theme::ui(11.0), TEXT_DIM);
                            if response.clicked()
                                && let Some(picked) = pick(i)
                            {
                                outcome = picked;
                            }
                        }
                    });
                });
            });
        let outside = ctx.input(|i| {
            i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !area.response.rect.contains(p))
        });
        if outside { Outcome::Close } else { outcome }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_and_ignores_accents() {
        let e = |session, tab, title: &str, detail: &str| Entry {
            session,
            tab,
            host: None,
            title: title.into(),
            detail: detail.into(),
            color: Color32::WHITE,
        };
        let all = [
            e(1, None, "Mi Diseño", "Clientes · ~/a"),
            e(1, Some(0), "pnpm", "Mi Diseño"),
            e(2, None, "Diseño web", "~/b"),
            e(3, None, "Otra", "~/diseno"),
        ];
        let ids = |q: &str| search(&all, q).iter().map(|e| (e.session, e.tab)).collect::<Vec<_>>();
        assert_eq!(ids(""), [(1, None), (2, None), (3, None)]);
        assert_eq!(ids("diseno"), [(2, None), (1, None), (3, None)]);
        assert_eq!(ids("PNPM"), [(1, Some(0))]);
        assert_eq!(ids("clientes mi"), [(1, None)]);
        assert!(ids("zzz").is_empty());
    }
}
