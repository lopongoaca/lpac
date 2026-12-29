//! Buscador de sesiones (⇧⌘P).

use eframe::egui::{
    Align2, Area, Color32, Context, Frame, Id as UiId, Key, Modifiers, Order, Rect, ScrollArea, Sense, Stroke,
    TextEdit, vec2,
};

use crate::app::clipped;
use crate::model::Id;
use crate::theme::{self, SELECTED, TEXT, TEXT_DIM, TEXT_MID};

const ROW: f32 = 28.0;

/// Una sesión, o una de sus consolas cuando coincide por nombre.
pub struct Entry {
    pub session: Id,
    pub tab: Option<usize>,
    pub title: String,
    pub detail: String,
    pub color: Color32,
}

#[derive(Default)]
pub struct Palette {
    query: String,
    index: usize,
}

pub enum Outcome {
    Open,
    Close,
    Pick(Id, Option<usize>),
}

/// Minúsculas y sin tildes, para que "sesion" encuentre "Sesión".
fn fold(text: &str) -> String {
    text.to_lowercase()
        .chars()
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

impl Palette {
    pub fn show(&mut self, ctx: &Context, entries: &[Entry]) -> Outcome {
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
                        .hint_text("Buscar sesión…")
                        .frame(Frame::NONE.inner_margin(6))
                        .desired_width(width);
                    let response = ui.add(edit);
                    if !response.has_focus() {
                        response.request_focus();
                    }
                    if response.changed() {
                        self.index = 0;
                    }
                    let found = search(entries, &self.query);
                    let last = found.len().saturating_sub(1);
                    self.index = match (up, down) {
                        (true, _) if self.index == 0 => last,
                        (true, _) => self.index - 1,
                        (_, true) if self.index >= last => 0,
                        (_, true) => self.index + 1,
                        _ => self.index.min(last),
                    };
                    if enter && let Some(e) = found.get(self.index) {
                        outcome = Outcome::Pick(e.session, e.tab);
                    }
                    ui.painter().hline(
                        ui.max_rect().x_range(),
                        ui.cursor().top(),
                        Stroke::new(1.0, ui.visuals().window_stroke.color),
                    );
                    ui.add_space(4.0);
                    if found.is_empty() {
                        let (rect, _) = ui.allocate_exact_size(vec2(width, ROW), Sense::hover());
                        clipped(ui, rect.shrink2(vec2(8.0, 0.0)), "Sin resultados", theme::ui(12.0), TEXT_DIM);
                    }
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ScrollArea::vertical().max_height(ROW * 9.0).show(ui, |ui| {
                        for (i, e) in found.iter().enumerate() {
                            let (rect, response) = ui.allocate_exact_size(vec2(width, ROW), Sense::click());
                            let selected = i == self.index;
                            if selected && (up || down) {
                                response.scroll_to_me(None);
                            }
                            if selected || response.hovered() {
                                let fill = if selected { SELECTED } else { theme::HOVER };
                                ui.painter().rect_filled(rect, 6, fill);
                            }
                            let dot = rect.left_center() + vec2(12.0, 0.0);
                            ui.painter().rect_filled(Rect::from_center_size(dot, vec2(7.0, 7.0)), 2, e.color);
                            let middle = rect.left() + rect.width() * 0.5;
                            let mut title = rect;
                            title.min.x += 24.0;
                            title.max.x = middle;
                            clipped(ui, title, &e.title, theme::ui(12.5), if selected { TEXT } else { TEXT_MID });
                            let mut detail = rect;
                            detail.min.x = middle + 8.0;
                            detail.max.x -= 8.0;
                            clipped(ui, detail, &e.detail, theme::ui(11.0), TEXT_DIM);
                            if response.clicked() {
                                outcome = Outcome::Pick(e.session, e.tab);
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
