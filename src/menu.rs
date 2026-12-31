//! Menú de la app en la barra de macOS.

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSApplication, NSEventModifierFlags, NSMenu, NSMenuItem};
use objc2_foundation::NSString;

use crate::terminal::Notice;

type OnChoice = Box<dyn Fn(Notice)>;

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = OnChoice]
    struct Target;

    unsafe impl NSObjectProtocol for Target {}

    impl Target {
        /// En vez de `terminate:`, que cerraría sin preguntar por lo que corre.
        #[unsafe(method(quitApp:))]
        fn quit(&self, _sender: Option<&AnyObject>) {
            // La pregunta sale en la ventana: tiene que estar a la vista.
            let app = NSApplication::sharedApplication(self.mtm());
            app.unhide(None);
            for window in app.windows().iter().filter(|w| w.isMiniaturized()) {
                window.deminiaturize(None);
            }
            (self.ivars())(Notice::Quit);
        }

        #[unsafe(method(updates:))]
        fn updates(&self, _sender: Option<&AnyObject>) {
            (self.ivars())(Notice::Updates);
        }

        #[unsafe(method(hotkeys:))]
        fn hotkeys(&self, _sender: Option<&AnyObject>) {
            (self.ivars())(Notice::Hotkeys);
        }

        #[unsafe(method(closedNotes:))]
        fn closed_notes(&self, _sender: Option<&AnyObject>) {
            (self.ivars())(Notice::ClosedNotes);
        }
    }
);

/// Las pestañas están en la franja del título, y macOS movería la ventana al
/// arrastrarlas. Solo se impide sobre ellas: sin esto tampoco funcionarían los
/// mosaicos ni pasar la ventana a otro escritorio.
pub fn hold_window(hold: bool) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    if let Some(window) = NSApplication::sharedApplication(mtm).mainWindow()
        && window.isMovable() == hold
    {
        window.setMovable(!hold);
    }
}

/// Lo mantiene vivo quien lo recibe: el menú no retiene su destino.
pub struct Menu {
    _target: Retained<Target>,
}

/// `None` fuera del hilo principal, como en las pruebas.
pub fn install(on_choice: impl Fn(Notice) + 'static) -> Option<Menu> {
    let mtm = MainThreadMarker::new()?;
    let target = Target::alloc(mtm).set_ivars(Box::new(on_choice) as OnChoice);
    let target: Retained<Target> = unsafe { msg_send![super(target), init] };

    let menu = NSMenu::new(mtm);
    let add = |title: &str, action, key: &str| unsafe {
        menu.addItemWithTitle_action_keyEquivalent(&NSString::from_str(title), Some(action), &NSString::from_str(key))
    };
    let separate = || menu.addItem(&NSMenuItem::separatorItem(mtm));
    // El panel toma icono, nombre, versión y créditos del paquete.
    add("Acerca de lpac", sel!(orderFrontStandardAboutPanel:), "");
    let updates = add("Buscar actualizaciones…", sel!(updates:), "");
    unsafe { updates.setTarget(Some(&target)) };
    separate();
    let hotkeys = add("Atajos de teclado", sel!(hotkeys:), "");
    unsafe { hotkeys.setTarget(Some(&target)) };
    let closed = add("Abrir notas cerradas", sel!(closedNotes:), "");
    unsafe { closed.setTarget(Some(&target)) };
    separate();
    add("Ocultar lpac", sel!(hide:), "h");
    add("Ocultar otras", sel!(hideOtherApplications:), "h")
        .setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Option);
    add("Mostrar todas", sel!(unhideAllApplications:), "");
    separate();
    let quit = add("Salir de lpac", sel!(quitApp:), "q");
    unsafe { quit.setTarget(Some(&target)) };

    let bar = NSMenu::new(mtm);
    let item = NSMenuItem::new(mtm);
    item.setSubmenu(Some(&menu));
    bar.addItem(&item);
    NSApplication::sharedApplication(mtm).setMainMenu(Some(&bar));
    Some(Menu { _target: target })
}
