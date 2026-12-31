mod agent;
mod app;
mod ask;
#[cfg(target_os = "macos")]
mod clipboard;
mod editor;
mod files;
mod glyphs;
mod hotkeys;
mod images;
mod keys;
#[cfg(target_os = "macos")]
mod lazygit;
mod menu;
mod model;
mod notes;
mod notify;
mod palette;
mod restore;
mod servers;
mod split;
mod ssh;
mod syntax;
mod terminal;
mod theme;
mod updates;
mod view;

use std::path::PathBuf;

use eframe::egui::{ViewportBuilder, vec2};

fn main() -> eframe::Result {
    // Las consolas no deben creer que viven dentro de la app que nos abrió.
    // Aún no hay otros hilos, así que tocar el entorno es seguro.
    for (name, _) in std::env::vars_os() {
        let text = name.to_string_lossy();
        if text == "CLAUDECODE" || text.starts_with("CLAUDE_CODE_") || text.starts_with("HERDR") {
            unsafe { std::env::remove_var(&name) };
        }
    }
    #[cfg(target_os = "macos")]
    repeat_keys();

    // `ELEPE_STATE` permite usar otro archivo (pruebas, perfiles).
    let path = std::env::var_os("ELEPE_STATE").map(PathBuf::from).unwrap_or_else(|| {
        // Conserva el nombre original de la app, para no perder lo guardado.
        dirs::config_dir().unwrap_or_default().join("elepe-console/state.json")
    });
    let state = model::State::load(&path);

    let viewport = ViewportBuilder::default()
        .with_title("lpac")
        .with_app_id("com.lopongoaca.elepe-console")
        .with_inner_size(state.window)
        .with_min_inner_size(vec2(520.0, 320.0))
        .with_fullsize_content_view(true)
        .with_titlebar_shown(false)
        .with_title_shown(false)
        // Vacío: usa el icono del paquete .app en vez del de egui.
        .with_icon(eframe::egui::IconData::default());
    let options = eframe::NativeOptions {
        viewport,
        // El menú de winit cierra con ⌘Q sin preguntar; el nuestro está en `menu.rs`.
        #[cfg(target_os = "macos")]
        event_loop_builder: Some(Box::new(|builder| {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            builder.with_default_menu(false);
        })),
        ..Default::default()
    };
    eframe::run_native("lpac", options, Box::new(|cc| Ok(Box::new(app::App::new(&cc.egui_ctx, state, path)))))
}

/// Mantener una tecla la repite, en vez de abrir el menú de acentos.
#[cfg(target_os = "macos")]
fn repeat_keys() {
    use objc2_foundation::{NSDictionary, NSNumber, NSUserDefaults, ns_string};
    let off = NSNumber::new_bool(false);
    let values = NSDictionary::from_slices(&[ns_string!("ApplePressAndHoldEnabled")], &[off.as_ref()]);
    unsafe { NSUserDefaults::standardUserDefaults().registerDefaults(&values) };
}
