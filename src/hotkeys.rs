//! Lista de atajos, en el menú de la app.

use eframe::egui::{Align2, Context, Frame, Id, Modal, ScrollArea, Sense, Ui, vec2};

use crate::theme::{self, TEXT, TEXT_DIM, TEXT_MID};

type Section = (&'static str, &'static [(&'static str, &'static str)]);

const LEFT: [Section; 2] = [
    (
        "Sesiones",
        &[
            ("⌃Q", "Volver a la anterior"),
            ("⌃ sostenido + Q", "Elegir entre las recientes"),
            ("⌃1 … 9", "Ir a una de la barra"),
            ("⌥⌘↑ ↓", "Anterior / siguiente"),
            ("⌘N", "Nueva"),
            ("⇧⌘N", "Nueva de notas"),
            ("⌘O", "Abrir una carpeta"),
            ("⇧⌘R", "Renombrar"),
            ("⇧⌘W", "Cerrar"),
        ],
    ),
    (
        "Consolas",
        &[
            ("# pregunta", "Sugerir comandos, en este Mac"),
            ("⌘I", "Sugerir comandos, también por ssh"),
            ("⌘T", "Nueva"),
            ("⌘1 … 9", "Ir a una"),
            ("⌃Tab  ⌥⌘← →", "Siguiente / anterior"),
            ("⌘R", "Renombrar"),
            ("⌘V", "Pegar texto o una imagen copiada"),
            ("⌘K", "Limpiar"),
            ("⌘W", "Cerrar"),
            ("⇧Enter", "Salto de línea en Claude Code"),
        ],
    ),
];
const RIGHT: [Section; 4] = [
    (
        "Paneles",
        &[
            ("⌘D  ⇧⌘D", "Dividir a la derecha / abajo"),
            ("⌥⌘← → ↑ ↓", "Ir al panel de ese lado"),
            ("⌘[  ⌘]", "Anterior / siguiente"),
            ("⌃⌘← → ↑ ↓", "Cambiar el tamaño"),
            ("⇧⌘Enter", "Ampliar uno / ver todos"),
            ("⌘W", "Cerrar el panel"),
        ],
    ),
    (
        "Notas",
        &[
            ("⌘Enter  ⌥Enter", "Bloque después / antes"),
            ("⇧⌘Enter  ⌥⇧Enter", "Bloque al final / al principio"),
            ("⌥⌘Enter", "Dividir el bloque"),
            ("⌘↑ ↓", "Bloque anterior / siguiente"),
            ("⌘L", "Lenguaje del bloque"),
            ("⌘A", "Seleccionar el bloque"),
            ("⌘S", "Exportar como .txt"),
        ],
    ),
    ("Archivo abierto", &[("⌘S", "Guardar"), ("⌘W", "Cerrar")]),
    (
        "General",
        &[
            ("⇧⌘P", "Buscar sesiones, notas y servidores"),
            ("⌘B", "Mostrar u ocultar sesiones"),
            ("⇧⌘B", "Mostrar u ocultar archivos"),
            ("⌘+  ⌘-  ⌘0", "Tamaño de letra"),
            ("⌘M", "Minimizar"),
            ("⌘H", "Ocultar lpac"),
            ("⌘Q", "Salir"),
        ],
    ),
];

fn column(ui: &mut Ui, sections: &[Section]) {
    ui.spacing_mut().item_spacing.y = 0.0;
    let width = ui.available_width();
    for (i, (name, keys)) in sections.iter().enumerate() {
        if i > 0 {
            ui.add_space(14.0);
        }
        let mut row = |left: &str, right: &str, ink, font| {
            let (rect, _) = ui.allocate_exact_size(vec2(width, 21.0), Sense::hover());
            ui.painter().text(rect.left_center(), Align2::LEFT_CENTER, left, font, ink);
            ui.painter().text(rect.right_center(), Align2::RIGHT_CENTER, right, theme::ui(12.0), TEXT);
        };
        row(name, "", TEXT_DIM, theme::ui_medium(11.5));
        for (key, action) in *keys {
            row(action, key, TEXT_MID, theme::ui(12.0));
        }
    }
}

/// Devuelve `false` cuando se cierra.
pub fn show(ctx: &Context) -> bool {
    let screen = ctx.content_rect().size();
    let frame = Frame::popup(&ctx.global_style()).inner_margin(20).corner_radius(10);
    let modal = Modal::new(Id::new("hotkeys")).frame(frame).show(ctx, |ui| {
        // En una ventana angosta va todo en una columna.
        let wide = screen.x > 740.0;
        ui.set_width(if wide { 640.0 } else { (screen.x - 80.0).min(320.0) });
        // Sin el mínimo, el cuadro se queda con menos alto del que cabe.
        let height = (screen.y - 100.0).max(120.0);
        ScrollArea::vertical().max_height(height).min_scrolled_height(height).show(ui, |ui| {
            if wide {
                ui.spacing_mut().item_spacing.x = 40.0;
                ui.columns(2, |sides| {
                    column(&mut sides[0], &LEFT);
                    column(&mut sides[1], &RIGHT);
                });
            } else {
                column(ui, &LEFT);
                ui.add_space(14.0);
                column(ui, &RIGHT);
            }
        });
    });
    !modal.should_close()
}
