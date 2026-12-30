//! Actualizaciones: busca versiones publicadas en GitHub, las baja y las deja
//! listas. Se instalan al cerrar la app, que nunca se reinicia por su cuenta.
//!
//! No se confía en de dónde viene el archivo: solo se instala si cumple el mismo
//! requisito de firma que la app que está corriendo y Apple la notarizó.

use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui::{Align, Context, Frame, Id, Layout, Modal, RichText, vec2};

use crate::theme::{self, TEXT_MID};

const REPO: &str = "lopongoaca/lpac";
const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// Espera antes de la primera búsqueda, para no estorbar al abrir.
const FIRST: Duration = Duration::from_secs(15);
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const MAX_SIZE: &str = "200000000";

#[derive(Clone, PartialEq, Debug)]
pub enum Status {
    Idle,
    Checking,
    Downloading(String),
    /// Verificada y lista para instalar.
    Ready(String),
    Latest,
    Failed(String),
}

type Version = (u32, u32, u32);

/// Solo números: así también es seguro usarla en rutas y direcciones.
fn version(text: &str) -> Option<Version> {
    let mut parts = text.split('.').map(|p| p.bytes().all(|b| b.is_ascii_digit()).then(|| p.parse().ok()).flatten());
    let found = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(found)
}

fn asset(version: &str) -> String {
    format!("lpac-{version}-arm64.dmg")
}

/// La versión publicada más alta que traiga su archivo.
fn newest(json: &str) -> Result<Option<String>, String> {
    let releases: serde_json::Value = serde_json::from_str(json).map_err(|_| "GitHub dio una respuesta extraña.")?;
    let releases = releases.as_array().ok_or("GitHub dio una respuesta extraña.")?;
    let found = releases.iter().filter(|r| r["draft"] != true).filter_map(|r| {
        let name = r["tag_name"].as_str()?.strip_prefix('v')?;
        let number = version(name)?;
        let file = asset(name);
        r["assets"].as_array()?.iter().any(|a| a["name"] == file.as_str()).then(|| (number, name.to_owned()))
    });
    Ok(found.max().map(|f| f.1))
}

fn run(program: &str, args: &[&std::ffi::OsStr]) -> Option<String> {
    let output = Command::new(program).args(args).stdin(Stdio::null()).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

macro_rules! run {
    ($program:expr $(, $arg:expr)* $(,)?) => { run($program, &[$($arg.as_ref()),*]) };
}

/// Requisito que macOS usa para reconocer la app entre versiones. Solo sirve el
/// de una firma con Developer ID; una sin identidad no permite comprobar nada.
fn requirement(app: &Path) -> Option<String> {
    let text = run!("/usr/bin/codesign", "-d", "-r-", app)?;
    let rule = text.lines().find_map(|l| l.strip_prefix("designated => "))?;
    (rule.contains("anchor apple generic") && rule.contains("certificate leaf[subject.OU] = ")).then(|| rule.to_owned())
}

fn is_signed(app: &Path, rule: &str) -> bool {
    // Un enlace llevaría a otra parte después de comprobarlo.
    std::fs::symlink_metadata(app).is_ok_and(|m| m.is_dir())
        && run!("/usr/bin/codesign", "--verify", "--strict", "--deep", format!("-R={rule}"), app).is_some()
}

fn version_of(app: &Path) -> Option<String> {
    let plist = app.join("Contents/Info.plist");
    let text = run!("/usr/bin/plutil", "-extract", "CFBundleShortVersionString", "raw", "-o", "-", plist)?;
    Some(text.trim().to_owned())
}

fn check(app: &Path, rule: &str, version: &str) -> Result<(), String> {
    if !is_signed(app, rule) {
        return Err("La descarga no tiene la firma de lpac, así que no se instaló.".into());
    }
    if version_of(app).as_deref() != Some(version) {
        return Err("La descarga no es de la versión anunciada, así que no se instaló.".into());
    }
    run!("/usr/sbin/spctl", "--assess", "--type", "execute", app).map(drop).ok_or("Apple no reconoce la descarga, así que no se instaló.".into())
}

/// Lo que debe cumplir el DMG: ser del mismo desarrollador que la app.
fn developer(rule: &str) -> Option<String> {
    let team = &rule[rule.find("certificate leaf[subject.OU] = ")?..];
    Some(format!("anchor apple generic and {team}"))
}

/// Saca la app del DMG, que solo se monta si la firma es buena.
fn unpack(dmg: &Path, dir: &Path, rule: &str) -> Result<(), String> {
    let wrong = "La descarga no tiene la firma de lpac, así que no se instaló.";
    let rule = developer(rule).ok_or(wrong)?;
    run!("/usr/bin/codesign", "--verify", "--strict", format!("-R={rule}"), dmg).ok_or(wrong)?;
    let mount = dir.join("dmg");
    std::fs::create_dir_all(&mount).map_err(|e| e.to_string())?;
    let copied = run!("/usr/bin/hdiutil", "attach", "-nobrowse", "-readonly", "-noautoopen", "-mountpoint", &mount, dmg)
        .and_then(|_| run!("/usr/bin/ditto", mount.join("lpac.app"), dir.join("lpac.app")));
    let detach = |force: &[&str]| {
        let args: Vec<&std::ffi::OsStr> = ["detach"].iter().chain(force).map(|a| a.as_ref()).chain([mount.as_os_str()]).collect();
        run("/usr/bin/hdiutil", &args)
    };
    let _ = detach(&[]).or_else(|| detach(&["-force"]));
    // Solo si quedó vacía: nunca se borra dentro de un disco montado.
    let _ = std::fs::remove_dir(&mount);
    copied.map(drop).ok_or("La descarga llegó dañada.".into())
}

/// `-q`: sin el `.curlrc` de cada quien, que podría quitar comprobaciones.
fn curl(url: &str, limit: &str, to: Option<&Path>) -> Option<String> {
    let mut command = Command::new("/usr/bin/curl");
    command.args(["-q", "-fsSL", "--proto", "=https", "--proto-redir", "=https", "--connect-timeout", "15"]);
    command.args(["--max-time", limit, "--max-filesize", MAX_SIZE, "-A", "lpac"]);
    if let Some(to) = to {
        command.arg("-o").arg(to);
    }
    let output = command.arg(url).stdin(Stdio::null()).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// La app abierta y con qué compararla, o por qué no se puede actualizar.
fn installed() -> Result<(PathBuf, String), String> {
    let exe = std::env::current_exe().and_then(|p| p.canonicalize()).unwrap_or_default();
    let app = exe.ancestors().nth(3).filter(|p| p.extension().is_some_and(|e| e == "app"));
    let app = app.ok_or("Solo se actualiza la app empaquetada.")?;
    if app.to_string_lossy().contains("/AppTranslocation/") {
        return Err("Mueve lpac a la carpeta Aplicaciones y ábrela desde ahí para poder actualizarla.".into());
    }
    if !cfg!(target_arch = "aarch64") {
        return Err("Solo hay descargas para Apple Silicon.".into());
    }
    let rule = requirement(app).ok_or("Esta copia no tiene la firma de las versiones publicadas.")?;
    Ok((app.to_path_buf(), rule))
}

/// Busca, baja y comprueba. Lo que queda en `dir` está listo para instalar.
fn prepare(dir: &Path, rule: &str, tell: &dyn Fn(Status)) -> Result<Status, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases?per_page=20");
    let list = curl(&url, "30", None).ok_or("No se pudo consultar GitHub. Revisa tu conexión.")?;
    let Some(new) = newest(&list)?.filter(|n| version(n) > version(CURRENT)) else { return Ok(Status::Latest) };
    let app = dir.join("lpac.app");
    if version_of(&app).as_ref() == Some(&new) && check(&app, rule, &new).is_ok() {
        return Ok(Status::Ready(new));
    }
    tell(Status::Downloading(new.clone()));
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let dmg = dir.join("lpac.dmg");
    let url = format!("https://github.com/{REPO}/releases/download/v{new}/{}", asset(&new));
    let result = curl(&url, "900", Some(&dmg))
        .ok_or("No se pudo descargar la versión nueva.".to_owned())
        .and_then(|_| unpack(&dmg, dir, rule))
        .and_then(|_| check(&app, rule, &new));
    let _ = std::fs::remove_file(&dmg);
    if let Err(err) = result {
        let _ = std::fs::remove_dir_all(dir);
        return Err(err);
    }
    Ok(Status::Ready(new))
}

/// Cambia una carpeta por otra de una sola vez: nunca falta la app.
fn swap(a: &Path, b: &Path) -> std::io::Result<()> {
    let (a, b) = (CString::new(a.as_os_str().as_bytes())?, CString::new(b.as_os_str().as_bytes())?);
    match unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

/// Pone `new` en el lugar de `app`, con una copia al lado por si está en otro disco.
fn replace(app: &Path, new: &Path, valid: impl Fn(&Path) -> bool) -> Result<(), String> {
    let side = app.with_file_name(".lpac-actualizacion.app");
    let _ = std::fs::remove_dir_all(&side);
    let done = run!("/usr/bin/ditto", new, &side)
        .ok_or("no se pudo copiar".to_owned())
        .and_then(|_| if valid(&side) { Ok(()) } else { Err("la copia no es válida".into()) })
        .and_then(|_| swap(app, &side).map_err(|e| e.to_string()));
    // Tras el cambio, aquí queda la versión anterior.
    let _ = std::fs::remove_dir_all(&side);
    done
}

pub struct Updates {
    status: Arc<Mutex<Status>>,
    auto: Arc<AtomicBool>,
    dir: PathBuf,
    poke: Option<Sender<()>>,
    /// Volver a abrir la app después de cerrarla.
    pub relaunch: bool,
    pub open: bool,
}

pub enum Choice {
    Restart,
    Auto(bool),
}

impl Updates {
    /// Sin hilo, para las pruebas.
    pub fn off(dir: PathBuf) -> Self {
        let status = Arc::new(Mutex::new(Status::Idle));
        Self { status, auto: Arc::default(), dir, poke: None, relaunch: false, open: false }
    }

    pub fn watch(ctx: &Context, dir: PathBuf, auto: bool) -> Self {
        let (tx, rx) = channel();
        let mut updates = Self::off(dir);
        updates.auto.store(auto, Ordering::Relaxed);
        updates.poke = Some(tx);
        let (status, auto, dir, ctx) =
            (updates.status.clone(), updates.auto.clone(), updates.dir.clone(), ctx.clone());
        std::thread::spawn(move || {
            let tell = |new: Status| {
                *status.lock().unwrap() = new;
                ctx.request_repaint();
            };
            let mut pause = FIRST;
            loop {
                let asked = match rx.recv_timeout(pause) {
                    Ok(()) => true,
                    Err(RecvTimeoutError::Timeout) => false,
                    Err(RecvTimeoutError::Disconnected) => return,
                };
                pause = EVERY;
                let before = status.lock().unwrap().clone();
                if !asked && !auto.load(Ordering::Relaxed) {
                    continue;
                }
                if asked {
                    tell(Status::Checking);
                }
                let result = installed().and_then(|(_, rule)| prepare(&dir, &rule, &tell));
                tell(match result {
                    Ok(new) => new,
                    // Sin red, lo ya comprobado sigue sirviendo.
                    Err(_) if matches!(before, Status::Ready(_)) && dir.join("lpac.app").exists() => before,
                    Err(err) => Status::Failed(err),
                });
            }
        });
        updates
    }

    pub fn ready(&self) -> Option<String> {
        match &*self.status.lock().unwrap() {
            Status::Ready(new) => Some(new.clone()),
            _ => None,
        }
    }

    #[cfg(test)]
    pub fn set(&self, status: Status) {
        *self.status.lock().unwrap() = status;
    }

    /// Abre el cuadro y, si no hay nada en curso, busca.
    pub fn ask(&mut self) {
        self.open = true;
        let mut status = self.status.lock().unwrap();
        if !matches!(*status, Status::Checking | Status::Downloading(_) | Status::Ready(_))
            && let Some(poke) = &self.poke
        {
            *status = Status::Checking;
            let _ = poke.send(());
        }
    }

    pub fn show(&mut self, ctx: &Context) -> Option<Choice> {
        if !self.open {
            return None;
        }
        let status = self.status.lock().unwrap().clone();
        let (title, detail) = match &status {
            Status::Idle | Status::Checking => ("Buscando actualizaciones…".to_owned(), format!("Tienes la versión {CURRENT}.")),
            Status::Downloading(new) => (format!("Descargando lpac {new}…"), "Puedes seguir trabajando.".into()),
            Status::Ready(new) => (
                format!("lpac {new} está lista"),
                "Se instala cuando cierres la app. Si reinicias ahora, se detiene lo que esté corriendo; al abrir se retoma lo que se pueda.".into(),
            ),
            Status::Latest => ("Tienes la última versión".into(), format!("lpac {CURRENT}")),
            Status::Failed(err) => ("No se pudo actualizar".into(), err.clone()),
        };
        let mut choice = None;
        let frame = Frame::popup(&ctx.global_style()).inner_margin(20).corner_radius(10);
        let modal = Modal::new(Id::new("updates")).frame(frame).show(ctx, |ui| {
            ui.set_width(320.0);
            ui.label(RichText::new(title).font(theme::ui_medium(15.0)));
            ui.add_space(4.0);
            ui.label(RichText::new(detail).color(TEXT_MID));
            if let Status::Ready(new) = &status {
                ui.add_space(4.0);
                ui.hyperlink_to("Ver los cambios", format!("https://github.com/{REPO}/releases/tag/v{new}"));
            }
            ui.add_space(10.0);
            let mut auto = self.auto.load(Ordering::Relaxed);
            if ui.checkbox(&mut auto, "Buscar y descargar automáticamente").changed() {
                self.auto.store(auto, Ordering::Relaxed);
                choice = Some(Choice::Auto(auto));
            }
            ui.add_space(12.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().button_padding = vec2(12.0, 5.0);
                if matches!(status, Status::Ready(_)) && ui.button("Reiniciar ahora").clicked() {
                    choice = Some(Choice::Restart);
                    self.open = false;
                }
                if ui.button("Cerrar").clicked() {
                    self.open = false;
                }
            });
        });
        if modal.should_close() {
            self.open = false;
        }
        choice
    }

    fn install(&self, version: &str) -> Result<PathBuf, String> {
        let (app, rule) = installed()?;
        // Pudo cambiar en el disco desde que se descargó.
        check(&self.dir.join("lpac.app"), &rule, version)?;
        replace(&app, &self.dir.join("lpac.app"), |copy| is_signed(copy, &rule))?;
        let _ = std::fs::remove_dir_all(&self.dir);
        Ok(app)
    }
}

/// Al cerrar la app.
impl Drop for Updates {
    fn drop(&mut self) {
        if self.poke.is_none() {
            return;
        }
        if let Some(version) = self.ready()
            && let Err(err) = self.install(&version)
        {
            eprintln!("no se pudo instalar la versión {version}: {err}");
        }
        if self.relaunch
            && let Ok((app, _)) = installed()
        {
            let script = r#"while kill -0 "$1" 2>/dev/null; do sleep 0.2; done; exec /usr/bin/open "$2""#;
            let _ = Command::new("/bin/sh")
                .args(["-c", script, "sh", &std::process::id().to_string()])
                .arg(app)
                .stdin(Stdio::null())
                .process_group(0)
                .spawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_newest_release_with_a_download() {
        let release = |tag: &str, draft: bool, file: &str| {
            format!(r#"{{"tag_name":"{tag}","draft":{draft},"prerelease":true,"assets":[{{"name":"{file}"}}]}}"#)
        };
        let list = [
            release("v0.9.0", false, "lpac-0.9.0-arm64.dmg"),
            release("v0.10.0", false, "lpac-0.10.0-arm64.dmg"),
            release("v0.11.0", true, "lpac-0.11.0-arm64.dmg"),
            release("v0.12.0", false, "lpac-0.12.0-arm64.zip"),
            release("v1.0.0/../x", false, "lpac-1.0.0/../x-arm64.dmg"),
        ];
        assert_eq!(newest(&format!("[{}]", list.join(","))), Ok(Some("0.10.0".into())));
        assert_eq!(newest("[]"), Ok(None));
        assert!(newest(r#"{"message":"rate limit"}"#).is_err() && newest("<html>").is_err());
        assert_eq!(version("1.2.3"), Some((1, 2, 3)));
        assert!(["1.2", "1.2.3.4", "1.2.x", "1.2.+3", "", "1..3"].iter().all(|v| version(v).is_none()));
        assert!(version(CURRENT).is_some());
    }

    #[test]
    fn only_accepts_its_own_signature() {
        let rule = r#"identifier "com.lopongoaca.elepe-console" and anchor apple generic"#;
        let other = Path::new("/System/Applications/Calculator.app");
        assert!(other.exists() && !is_signed(other, rule));
        assert!(is_signed(other, r#"identifier "com.apple.calculator" and anchor apple"#));
        assert!(!is_signed(Path::new("/no/existe.app"), rule));
        // La de Apple no es de un desarrollador: no sirve para comparar.
        assert_eq!(requirement(other), None);
        let full = r#"identifier "x" and anchor apple generic and certificate leaf[subject.OU] = "ABC""#;
        assert_eq!(developer(full).unwrap(), r#"anchor apple generic and certificate leaf[subject.OU] = "ABC""#);
        assert!(developer(rule).is_none());
    }

    #[test]
    fn replaces_the_app_or_leaves_it_alone() {
        let dir = std::env::temp_dir().join(format!("elepe-updates-{}", std::process::id()));
        let (app, new) = (dir.join("sitio/lpac.app"), dir.join("nueva/lpac.app"));
        for (path, text) in [(&app, "vieja"), (&new, "nueva")] {
            std::fs::create_dir_all(path).unwrap();
            std::fs::write(path.join("v"), text).unwrap();
        }
        let read = || std::fs::read_to_string(app.join("v")).unwrap();
        assert!(replace(&app, &new, |_| false).is_err());
        assert_eq!(read(), "vieja");
        assert!(replace(&app, &dir.join("falta.app"), |_| true).is_err());
        assert_eq!(read(), "vieja");
        replace(&app, &new, |_| true).unwrap();
        assert_eq!(read(), "nueva");
        assert_eq!(std::fs::read_dir(dir.join("sitio")).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
