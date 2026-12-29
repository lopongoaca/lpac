//! Bloques y líneas de caja dibujados a mano para que unan sin huecos.

use eframe::egui::epaint::CubicBezierShape;
use eframe::egui::{Color32, Painter, Rect, Stroke, pos2};

pub fn is_drawn(c: char) -> bool {
    matches!(c, '\u{2580}'..='\u{259f}') || arms(c).is_some() || matches!(c, '╭' | '╮' | '╯' | '╰')
}

/// Grosor de cada brazo (arriba, derecha, abajo, izquierda): 1 fino, 2 grueso.
fn arms(c: char) -> Option<[u8; 4]> {
    Some(match c {
        '─' => [0, 1, 0, 1],
        '━' => [0, 2, 0, 2],
        '│' => [1, 0, 1, 0],
        '┃' => [2, 0, 2, 0],
        '┌' => [0, 1, 1, 0],
        '┐' => [0, 0, 1, 1],
        '└' => [1, 1, 0, 0],
        '┘' => [1, 0, 0, 1],
        '├' => [1, 1, 1, 0],
        '┤' => [1, 0, 1, 1],
        '┬' => [0, 1, 1, 1],
        '┴' => [1, 1, 0, 1],
        '┼' => [1, 1, 1, 1],
        '┏' => [0, 2, 2, 0],
        '┓' => [0, 0, 2, 2],
        '┗' => [2, 2, 0, 0],
        '┛' => [2, 0, 0, 2],
        '┣' => [2, 2, 2, 0],
        '┫' => [2, 0, 2, 2],
        '┳' => [0, 2, 2, 2],
        '┻' => [2, 2, 0, 2],
        '╋' => [2, 2, 2, 2],
        '╴' => [0, 0, 0, 1],
        '╵' => [1, 0, 0, 0],
        '╶' => [0, 1, 0, 0],
        '╷' => [0, 0, 1, 0],
        '╸' => [0, 0, 0, 2],
        '╹' => [2, 0, 0, 0],
        '╺' => [0, 2, 0, 0],
        '╻' => [0, 0, 2, 0],
        _ => return None,
    })
}

/// Dibuja `c` si es un bloque o línea conocida. `px` es un píxel físico.
pub fn draw(p: &Painter, r: Rect, c: char, color: Color32, px: f32) -> bool {
    let snap = |v: f32| (v / px).round() * px;
    // Rectángulo en fracciones de la celda.
    let part = |x0: f32, y0: f32, x1: f32, y1: f32, color: Color32| {
        let min = pos2(snap(r.left() + r.width() * x0), snap(r.top() + r.height() * y0));
        let max = pos2(snap(r.left() + r.width() * x1), snap(r.top() + r.height() * y1));
        p.rect_filled(Rect::from_min_max(min, max), 0, color);
    };
    let light = (snap(r.width() / 8.0)).max(px);

    if let Some([up, right, down, left]) = arms(c) {
        let width = |a: u8| if a == 2 { light * 2.0 } else { light };
        let thick = width(up.max(right).max(down).max(left));
        let x = snap(r.center().x - thick / 2.0);
        let y = snap(r.center().y - thick / 2.0);
        let bar = |x0, y0, x1, y1| p.rect_filled(Rect::from_min_max(pos2(x0, y0), pos2(x1, y1)), 0, color);
        if left > 0 || right > 0 {
            let x0 = if left > 0 { r.left() } else { x };
            let x1 = if right > 0 { r.right() } else { x + thick };
            bar(x0, y, x1, y + thick);
        }
        if up > 0 || down > 0 {
            let y0 = if up > 0 { r.top() } else { y };
            let y1 = if down > 0 { r.bottom() } else { y + thick };
            bar(x, y0, x + thick, y1);
        }
        return true;
    }

    let eighth = |base: char| (c as u32 - base as u32) as f32 / 8.0;
    match c {
        '▀' => part(0.0, 0.0, 1.0, 0.5, color),
        '▁'..='█' => part(0.0, 1.0 - eighth('▀'), 1.0, 1.0, color),
        '▉'..='▏' => part(0.0, 0.0, 1.0 - eighth('█'), 1.0, color),
        '▐' => part(0.5, 0.0, 1.0, 1.0, color),
        '░' => part(0.0, 0.0, 1.0, 1.0, color.gamma_multiply(0.25)),
        '▒' => part(0.0, 0.0, 1.0, 1.0, color.gamma_multiply(0.5)),
        '▓' => part(0.0, 0.0, 1.0, 1.0, color.gamma_multiply(0.75)),
        '▔' => part(0.0, 0.0, 1.0, 0.125, color),
        '▕' => part(0.875, 0.0, 1.0, 1.0, color),
        '▖'..='▟' => {
            // Bits: 1 sup-izq, 2 sup-der, 4 inf-izq, 8 inf-der.
            let quads = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14][(c as u32 - '▖' as u32) as usize];
            for (bit, x, y) in [(1, 0.0, 0.0), (2, 0.5, 0.0), (4, 0.0, 0.5), (8, 0.5, 0.5)] {
                if quads & bit != 0 {
                    part(x, y, x + 0.5, y + 0.5, color);
                }
            }
        },
        '╭' | '╮' | '╯' | '╰' => {
            // Mismo centro de línea que ─ y │ para que empaten.
            let cx = snap(r.center().x - light / 2.0) + light / 2.0;
            let cy = snap(r.center().y - light / 2.0) + light / 2.0;
            let x = if matches!(c, '╭' | '╰') { r.right() } else { r.left() };
            let y = if matches!(c, '╭' | '╮') { r.bottom() } else { r.top() };
            let rad = r.width() / 2.0;
            let bend = pos2(cx, cy + rad * (y - cy).signum());
            let k = 0.45;
            let mid = |a: f32, b: f32| a + (b - a) * k;
            let points = [bend, pos2(cx, mid(cy, bend.y)), pos2(mid(cx, x), cy), pos2(x, cy)];
            let stroke = Stroke::new(light, color);
            p.add(CubicBezierShape::from_points_stroke(points, false, Color32::TRANSPARENT, stroke));
            let (y0, y1) = (bend.y.min(y), bend.y.max(y));
            let min = pos2(cx - light / 2.0, y0);
            p.rect_filled(Rect::from_min_max(min, pos2(cx + light / 2.0, y1)), 0, color);
        },
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_the_shapes_claude_code_uses() {
        for c in "─│╭╮╰╯▐▛███▜▌▝▜▛▘█▀▄".chars() {
            assert!(is_drawn(c), "{c}");
        }
        assert!(!is_drawn('a') && !is_drawn('═'));
    }
}
