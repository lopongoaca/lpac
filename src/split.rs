//! Paneles: varias consolas (o notas) a la vista en una misma pestaña.

use eframe::egui::{Key, Rect, pos2, vec2};
use serde::{Deserialize, Serialize};

use crate::model::Id;

/// Lo que ocupa la línea entre dos paneles.
const GAP: f32 = 1.0;
const LIMITS: std::ops::RangeInclusive<f32> = 0.1..=0.9;

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum Node {
    Pane(Id),
    /// `down`: uno sobre otro, en vez de lado a lado.
    Row { down: bool, ratio: f32, a: Box<Node>, b: Box<Node> },
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Split {
    pub root: Node,
    /// El último panel usado, para volver a él.
    pub focus: Id,
    /// Un solo panel ocupa toda la pestaña por ahora.
    #[serde(skip)]
    pub zoom: bool,
}

/// Línea que separa dos paneles y se puede arrastrar.
pub struct Bar {
    /// Cuál de las divisiones es, para `Node::ratio`.
    pub index: usize,
    pub line: Rect,
    /// El espacio que se reparten los dos lados.
    pub whole: Rect,
    pub down: bool,
}

impl Node {
    pub fn panes(&self) -> Vec<Id> {
        match self {
            Self::Pane(id) => vec![*id],
            Self::Row { a, b, .. } => [a.panes(), b.panes()].concat(),
        }
    }

    /// Pone `new` junto a `at`, a mitades.
    pub fn divide(&mut self, at: Id, new: Id, down: bool) {
        match self {
            Self::Pane(id) if *id == at => {
                *self = Self::Row { down, ratio: 0.5, a: Self::Pane(at).into(), b: Self::Pane(new).into() };
            },
            Self::Pane(_) => {},
            Self::Row { a, b, .. } => {
                a.divide(at, new, down);
                b.divide(at, new, down);
            },
        }
    }

    /// Quita un panel; el espacio queda para el de al lado, que se devuelve.
    pub fn remove(&mut self, id: Id) -> Option<Id> {
        let Self::Row { a, b, .. } = self else { return None };
        let rest = if **a == Self::Pane(id) {
            b
        } else if **b == Self::Pane(id) {
            a
        } else {
            return a.remove(id).or_else(|| b.remove(id));
        };
        let rest = (**rest).clone();
        let beside = rest.panes()[0];
        *self = rest;
        Some(beside)
    }

    pub fn place(&self, area: Rect) -> (Vec<(Id, Rect)>, Vec<Bar>) {
        let (mut panes, mut bars) = (vec![], vec![]);
        self.put(area, &mut 0, &mut panes, &mut bars);
        (panes, bars)
    }

    fn put(&self, area: Rect, count: &mut usize, panes: &mut Vec<(Id, Rect)>, bars: &mut Vec<Bar>) {
        let (down, ratio, a, b) = match self {
            Self::Pane(id) => return panes.push((*id, area)),
            Self::Row { down, ratio, a, b } => (*down, *ratio, a, b),
        };
        let line = if down {
            let y = (area.top() + area.height() * ratio).round();
            Rect::from_min_size(pos2(area.left(), y), vec2(area.width(), GAP))
        } else {
            let x = (area.left() + area.width() * ratio).round();
            Rect::from_min_size(pos2(x, area.top()), vec2(GAP, area.height()))
        };
        let (first, second) = if down {
            (Rect::from_min_max(area.min, line.right_top()), Rect::from_min_max(line.left_bottom(), area.max))
        } else {
            (Rect::from_min_max(area.min, line.left_bottom()), Rect::from_min_max(line.right_top(), area.max))
        };
        bars.push(Bar { index: *count, line, whole: area, down });
        *count += 1;
        a.put(first, count, panes, bars);
        b.put(second, count, panes, bars);
    }

    /// Cambia cómo se reparte la división `index`, contadas como en `place`.
    pub fn set_ratio(&mut self, index: usize, new: f32) {
        self.each(&mut 0, &mut |i, ratio| {
            if i == index {
                *ratio = new.clamp(*LIMITS.start(), *LIMITS.end());
            }
        });
    }

    fn each(&mut self, count: &mut usize, act: &mut impl FnMut(usize, &mut f32)) {
        if let Self::Row { ratio, a, b, .. } = self {
            act(*count, ratio);
            *count += 1;
            a.each(count, act);
            b.each(count, act);
        }
    }

    /// Mueve hacia esa flecha la línea más cercana al panel.
    pub fn push(&mut self, id: Id, arrow: Key) -> bool {
        let Self::Row { down, ratio, a, b } = self else { return false };
        if a.push(id, arrow) || b.push(id, arrow) {
            return true;
        }
        let vertical = matches!(arrow, Key::ArrowUp | Key::ArrowDown);
        if *down != vertical || !(a.panes().contains(&id) || b.panes().contains(&id)) {
            return false;
        }
        let step = if matches!(arrow, Key::ArrowRight | Key::ArrowDown) { 0.05 } else { -0.05 };
        *ratio = (*ratio + step).clamp(*LIMITS.start(), *LIMITS.end());
        true
    }

    /// El panel que está hacia esa flecha.
    pub fn neighbor(&self, id: Id, arrow: Key) -> Option<Id> {
        // Un espacio cualquiera: solo importan las posiciones.
        let (panes, _) = self.place(Rect::from_min_size(pos2(0.0, 0.0), vec2(10_000.0, 10_000.0)));
        let from = panes.iter().find(|p| p.0 == id)?.1;
        let near = panes.iter().filter_map(|&(other, r)| {
            let (gap, overlap, off) = match arrow {
                Key::ArrowLeft => (from.left() - r.right(), from.y_range().intersection(r.y_range()).span(), from.center().y - r.center().y),
                Key::ArrowRight => (r.left() - from.right(), from.y_range().intersection(r.y_range()).span(), from.center().y - r.center().y),
                Key::ArrowUp => (from.top() - r.bottom(), from.x_range().intersection(r.x_range()).span(), from.center().x - r.center().x),
                Key::ArrowDown => (r.top() - from.bottom(), from.x_range().intersection(r.x_range()).span(), from.center().x - r.center().x),
                _ => return None,
            };
            (other != id && gap >= 0.0 && overlap > 0.0).then_some((other, gap, off.abs()))
        });
        near.min_by(|a, b| (a.1, a.2).partial_cmp(&(b.1, b.2)).unwrap_or(std::cmp::Ordering::Equal)).map(|n| n.0)
    }

    /// Si se leyó de un archivo tocado a mano, que tenga sentido.
    pub fn repair(&mut self) {
        self.each(&mut 0, &mut |_, ratio| {
            *ratio = if ratio.is_finite() { ratio.clamp(*LIMITS.start(), *LIMITS.end()) } else { 0.5 };
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1 a la izquierda; a la derecha, 2 sobre 3.
    fn three() -> Node {
        let mut n = Node::Pane(1);
        n.divide(1, 2, false);
        n.divide(2, 3, true);
        n
    }

    #[test]
    fn divides_places_and_removes() {
        let mut n = three();
        assert_eq!(n.panes(), [1, 2, 3]);
        let area = Rect::from_min_size(pos2(10.0, 20.0), vec2(801.0, 401.0));
        let (panes, bars) = n.place(area);
        assert_eq!(bars.iter().map(|b| (b.index, b.down)).collect::<Vec<_>>(), [(0, false), (1, true)]);
        // Entre los paneles y las líneas cubren todo, sin pisarse.
        let covered: f32 = panes.iter().map(|p| p.1.area()).chain(bars.iter().map(|b| b.line.area())).sum();
        assert!((covered - area.area()).abs() < 1.0);
        n.set_ratio(1, 0.99);
        assert_eq!(n.place(area).0[2].1.height().round(), 39.0);
        assert_eq!(n.remove(1), Some(2));
        assert_eq!(n.remove(9), None);
        assert_eq!(n.remove(3), Some(2));
        assert_eq!(n, Node::Pane(2));
    }

    #[test]
    fn arrows_follow_what_is_seen() {
        let mut n = three();
        assert_eq!(n.neighbor(2, Key::ArrowLeft), Some(1));
        assert_eq!(n.neighbor(3, Key::ArrowLeft), Some(1));
        assert_eq!(n.neighbor(2, Key::ArrowDown), Some(3));
        assert_eq!(n.neighbor(3, Key::ArrowUp), Some(2));
        assert!(n.neighbor(1, Key::ArrowRight).is_some_and(|p| p != 1));
        assert_eq!(n.neighbor(1, Key::ArrowLeft), None);
        assert_eq!(n.neighbor(1, Key::ArrowDown), None);
        let width = |n: &Node| n.place(Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 100.0))).0[0].1.width();
        assert!(n.push(3, Key::ArrowRight) && width(&n) == 55.0);
        assert!(!n.push(1, Key::ArrowUp));
    }
}
