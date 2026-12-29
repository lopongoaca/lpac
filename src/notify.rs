//! Notificaciones de macOS que, al hacer clic, llevan a su pestaña.

use crate::model::Id;

pub struct Message {
    pub tab: Id,
    pub title: String,
    pub subtitle: String,
    pub body: String,
    pub sound: bool,
}

/// Una sola línea, recortada, para el cuerpo de la notificación.
pub fn summary(text: &str) -> String {
    let clean = text.replace(['*', '`', '#'], "");
    let line = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= 180 { line } else { line.chars().take(179).chain(['…']).collect() }
}

fn identifier(tab: Id) -> String {
    format!("tab-{tab}")
}

fn parse_identifier(text: &str) -> Option<Id> {
    text.strip_prefix("tab-")?.parse().ok()
}

#[cfg(target_os = "macos")]
pub use mac::Notifier;

#[cfg(target_os = "macos")]
mod mac {
    use std::ptr::NonNull;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::channel;
    use std::time::Duration;

    use block2::{DynBlock, RcBlock};
    use objc2::rc::Retained;
    use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{AnyThread, DefinedClass, define_class, msg_send};
    use objc2_foundation::{NSArray, NSBundle, NSError, NSString};
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification,
        UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse, UNNotificationSettings,
        UNNotificationSound, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
    };

    use super::{Id, Message, identifier, parse_identifier};

    type OnClick = Box<dyn Fn(Id) + Send + Sync>;

    define_class!(
        #[unsafe(super(NSObject))]
        #[ivars = OnClick]
        struct Delegate;

        unsafe impl NSObjectProtocol for Delegate {}

        unsafe impl UNUserNotificationCenterDelegate for Delegate {
            // Con la app al frente macOS no muestra nada si no se pide: aquí se
            // avisa de pestañas que no se están viendo.
            #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
            fn will_present(
                &self,
                _center: &UNUserNotificationCenter,
                _notification: &UNNotification,
                done: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
            ) {
                done.call((UNNotificationPresentationOptions::Banner
                    | UNNotificationPresentationOptions::List
                    | UNNotificationPresentationOptions::Sound,));
            }

            #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
            fn did_receive(
                &self,
                _center: &UNUserNotificationCenter,
                response: &UNNotificationResponse,
                done: &DynBlock<dyn Fn()>,
            ) {
                let id = response.notification().request().identifier().to_string();
                if let Some(tab) = parse_identifier(&id) {
                    (self.ivars())(tab);
                }
                done.call(());
            }
        }
    );

    pub struct Notifier {
        center: Retained<UNUserNotificationCenter>,
        /// El centro no lo retiene.
        _delegate: Retained<Delegate>,
        allowed: Arc<AtomicBool>,
    }

    impl Notifier {
        /// `None` fuera de un paquete .app: ahí macOS no admite notificaciones.
        pub fn new(on_click: impl Fn(Id) + Send + Sync + 'static) -> Option<Self> {
            NSBundle::mainBundle().bundleIdentifier()?;
            let center = UNUserNotificationCenter::currentNotificationCenter();
            let this = Delegate::alloc().set_ivars(Box::new(on_click) as OnClick);
            let delegate: Retained<Delegate> = unsafe { msg_send![super(this), init] };
            center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));

            // Se consulta antes de abrir la primera consola; tarda milisegundos.
            let (tx, rx) = channel();
            center.getNotificationSettingsWithCompletionHandler(&RcBlock::new(
                move |settings: NonNull<UNNotificationSettings>| {
                    let status = unsafe { settings.as_ref() }.authorizationStatus();
                    let _ = tx.send(status == UNAuthorizationStatus::Authorized);
                },
            ));
            let granted = rx.recv_timeout(Duration::from_millis(500)).unwrap_or(false);
            let allowed = Arc::new(AtomicBool::new(granted));
            let answer = allowed.clone();
            // La primera vez pregunta; después responde lo ya decidido.
            center.requestAuthorizationWithOptions_completionHandler(
                UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
                &RcBlock::new(move |yes: Bool, error: *mut NSError| {
                    answer.store(yes.as_bool(), Ordering::Relaxed);
                    report("sin permiso para notificaciones", error);
                }),
            );
            Some(Self { center, _delegate: delegate, allowed })
        }

        pub fn allowed(&self) -> bool {
            self.allowed.load(Ordering::Relaxed)
        }

        /// Reemplaza la notificación anterior de la misma pestaña.
        pub fn send(&self, message: &Message) {
            let content = UNMutableNotificationContent::new();
            content.setTitle(&NSString::from_str(&message.title));
            content.setSubtitle(&NSString::from_str(&message.subtitle));
            content.setBody(&NSString::from_str(&message.body));
            if message.sound {
                content.setSound(Some(&UNNotificationSound::defaultSound()));
            }
            let id = NSString::from_str(&identifier(message.tab));
            let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &content, None);
            let done = RcBlock::new(|error: *mut NSError| report("no se pudo notificar", error));
            self.center.addNotificationRequest_withCompletionHandler(&request, Some(&done));
        }

        /// Retira la notificación de una pestaña que ya se vio.
        pub fn clear(&self, tab: Id) {
            let ids = NSArray::from_retained_slice(&[NSString::from_str(&identifier(tab))]);
            self.center.removeDeliveredNotificationsWithIdentifiers(&ids);
        }
    }

    fn report(what: &str, error: *mut NSError) {
        if let Some(error) = unsafe { error.as_ref() } {
            eprintln!("{what}: {}", error.localizedDescription());
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub struct Notifier;

#[cfg(not(target_os = "macos"))]
impl Notifier {
    pub fn new(_: impl Fn(Id) + Send + Sync + 'static) -> Option<Self> {
        None
    }
    pub fn allowed(&self) -> bool {
        false
    }
    pub fn send(&self, _: &Message) {}
    pub fn clear(&self, _: Id) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_and_summaries() {
        assert_eq!(parse_identifier(&identifier(42)), Some(42));
        assert_eq!(parse_identifier("otra-42"), None);
        assert_eq!(summary("**Listo**:\n\n- `a`  b"), "Listo: - a b");
        assert_eq!(summary(&"ñ".repeat(500)).chars().count(), 180);
    }
}
