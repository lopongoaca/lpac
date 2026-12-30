//! Servidores guardados en `~/.ssh/config` y sus archivos, leídos y escritos con
//! el `ssh` del sistema. En el servidor solo hace falta un `sh` corriente.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::time::Duration;

#[derive(Clone, PartialEq, Debug)]
pub struct Host {
    pub alias: String,
    /// `usuario@dirección`, solo para mostrar.
    pub about: String,
}

pub fn command(alias: &str) -> String {
    format!("ssh {alias}")
}

pub fn hosts() -> Vec<Host> {
    let Some(home) = dirs::home_dir() else { return vec![] };
    let mut hosts = vec![];
    read(&home.join(".ssh/config"), &home, 0, &mut hosts);
    hosts
}

/// Un nombre que puede ir tal cual en la línea de comandos.
pub fn valid(alias: &str) -> bool {
    !alias.is_empty()
        && !alias.starts_with(['-', '.'])
        && alias.chars().all(|c| c.is_ascii_alphanumeric() || "._-@".contains(c))
}

#[derive(Default)]
struct Entry {
    alias: Option<String>,
    address: Option<String>,
    user: Option<String>,
}

impl Entry {
    fn close(&mut self, hosts: &mut Vec<Host>) {
        let Entry { alias, address, user } = std::mem::take(self);
        let Some(alias) = alias else { return };
        let address = address.unwrap_or_else(|| alias.clone());
        // Las cuentas de git no dan una consola.
        let git = ["github.com", "gitlab.com", "bitbucket.org", "ssh.dev.azure.com"];
        if user.as_deref() == Some("git") || git.contains(&address.as_str()) || hosts.iter().any(|h| h.alias == alias) {
            return;
        }
        let about = user.map_or(address.clone(), |u| format!("{u}@{address}"));
        hosts.push(Host { alias, about });
    }
}

fn read(path: &Path, home: &Path, depth: usize, hosts: &mut Vec<Host>) {
    let Ok(text) = fs::read_to_string(path) else { return };
    let mut entry = Entry::default();
    for line in text.lines().map(str::trim).filter(|l| !l.starts_with('#')) {
        let Some((key, value)) = line.split_once(|c: char| c.is_whitespace() || c == '=') else { continue };
        let value = value.trim_start_matches(|c: char| c.is_whitespace() || c == '=').trim();
        let first = value.trim_matches('"');
        match key.to_lowercase().as_str() {
            "host" => {
                entry.close(hosts);
                entry.alias = value.split_whitespace().map(|a| a.trim_matches('"')).find(|a| valid(a)).map(str::to_owned);
            },
            "match" => entry.close(hosts),
            // Como en ssh, manda el primer valor.
            "hostname" => entry.address = entry.address.take().or(Some(first.to_owned())),
            "user" => entry.user = entry.user.take().or(Some(first.to_owned())),
            "include" if depth < 4 => {
                for file in value.split_whitespace().flat_map(|p| expand(p.trim_matches('"'), home)) {
                    // OrbStack añade ahí su máquina local, exista o no.
                    if !file.starts_with(home.join(".orbstack")) {
                        read(&file, home, depth + 1, hosts);
                    }
                }
            },
            _ => {},
        }
    }
    entry.close(hosts);
}

/// Rutas de un `Include`: relativas a `~/.ssh`, con `*` en el nombre del archivo.
fn expand(pattern: &str, home: &Path) -> Vec<PathBuf> {
    let path = match pattern.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => home.join(".ssh").join(pattern),
    };
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let Some((before, after)) = name.split_once('*') else { return vec![path] };
    let Some(files) = path.parent().and_then(|d| fs::read_dir(d).ok()) else { return vec![] };
    let fits = |p: &PathBuf| {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        name.len() >= before.len() + after.len() && name.starts_with(before) && name.ends_with(after)
    };
    let mut files: Vec<_> = files.flatten().map(|f| f.path()).filter(fits).collect();
    files.sort();
    files
}

/// Carpeta que muestra el título de la terminal: `usuario@equipo: ~/sitio`, como
/// lo ponen Debian, Ubuntu y Fedora.
pub fn title_dir(title: &str) -> Option<&str> {
    let (who, dir) = title.split_once(':')?;
    let dir = dir.trim();
    let who = who.contains('@') && !who.trim().contains(' ');
    (who && (dir == "~" || dir.starts_with("~/") || dir.starts_with('/'))).then_some(dir)
}

/// Lo que contiene una carpeta: nombre, y si es carpeta.
pub type Listing = Vec<(String, bool)>;

#[derive(PartialEq, Debug)]
pub enum SaveError {
    /// Alguien más lo cambió desde que se abrió.
    Conflict,
    Other(String),
}

/// Acceso a los archivos de un servidor. Todo bloquea: se usa desde otro hilo.
#[derive(Clone)]
pub struct Link {
    pub host: String,
    pub program: PathBuf,
}

/// Cada carpeta empieza con \001 y su ruta, o con \002 si no se pudo entrar.
const LIST: &str = r#"for d do (
case $d in "~"|"~/"*) d=$HOME${d#"~"};; "") d=$HOME;; esac
cd "$d" 2>/dev/null && [ -r . ] || { printf '\002\n'; exit; }
printf '\001%s\n' "$PWD"
LC_ALL=C ls -1ApL 2>/dev/null | head -n 5000
); done"#;

const READ: &str = r#"[ -f "$1" ] || exit 4; [ -r "$1" ] || exit 6
[ "$(wc -c < "$1")" -le "$2" ] || exit 7
cat "$1""#;

/// Ruta, suma de lo que se abrió (vacía para no comprobar), suma de lo nuevo y si
/// se guarda copia. Lo nuevo llega completo antes de tocar el archivo, que se
/// escribe en su sitio para conservar dueño, permisos y enlaces. Nada temporal
/// queda junto a él: hay carpetas que un servicio lee enteras.
const SAVE: &str = r#"f=$1; umask 077; trap '' HUP
[ -f "$f" ] || exit 4; [ -r "$f" ] && [ -w "$f" ] || exit 6
d=$HOME/.lpac-copias; mkdir -p "$d" && chmod 700 "$d" || exit 5
t=$d/.nuevo-$$; b=$d/$(date +%Y%m%d-%H%M%S)-$$-$(basename "$f")
trap 'rm -f "$t"' EXIT
cat > "$t" && [ "$(cksum < "$t")" = "$3" ] || exit 5
[ -z "$2" ] || [ "$(cksum < "$f")" = "$2" ] || exit 3
cp -p "$f" "$b" || { rm -f "$b"; exit 5; }
cat "$t" > "$f" || { cat "$b" > "$f"; exit 5; }
[ "$4" = 1 ] || rm -f "$b""#;

/// La misma suma que `cksum`, que está en cualquier Unix.
fn cksum(data: &[u8]) -> String {
    let step = |crc: u32, byte: u8| {
        (0..8).fold(crc ^ (byte as u32) << 24, |c, _| if c >> 31 == 1 { c << 1 ^ 0x04c1_1db7 } else { c << 1 })
    };
    let mut crc = data.iter().fold(0, |c, b| step(c, *b));
    let mut len = data.len();
    while len > 0 {
        crc = step(crc, len as u8);
        len >>= 8;
    }
    format!("{} {}", !crc, data.len())
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// Carpeta privada para compartir una sola conexión entre pedidos. La ruta tiene
/// que ser corta: los sockets no admiten más de unos 100 caracteres.
fn control_dir() -> Option<PathBuf> {
    let uid = unsafe { libc::getuid() };
    let dir = PathBuf::from(format!("/tmp/lpac-{uid}"));
    let _ = fs::DirBuilder::new().mode(0o700).create(&dir);
    let meta = fs::symlink_metadata(&dir).ok()?;
    (meta.is_dir() && meta.uid() == uid && meta.mode() & 0o077 == 0).then_some(dir)
}

impl Link {
    pub fn new(host: &str) -> Self {
        Self { host: host.to_owned(), program: "/usr/bin/ssh".into() }
    }

    /// Corre un guion allá. Devuelve su código de salida; falla si no hubo conexión.
    fn run(&self, script: &str, args: &[&str], input: Option<Vec<u8>>, output: Option<File>) -> Result<(i32, Vec<u8>), String> {
        if !valid(&self.host) {
            return Err("Nombre de servidor no válido".into());
        }
        let mut line = format!("sh -c {} lpac", quote(script));
        for arg in args {
            line += " ";
            line += &quote(arg);
        }
        let mut command = Command::new(&self.program);
        // Sin preguntas: aquí no hay dónde contestarlas.
        for option in [
            "BatchMode=yes",
            "ConnectTimeout=10",
            "ServerAliveInterval=5",
            "ServerAliveCountMax=3",
            "ClearAllForwardings=yes",
            "RemoteCommand=none",
            "RequestTTY=no",
        ] {
            command.args(["-o", option]);
        }
        if let Some(dir) = control_dir() {
            command.args(["-o", "ControlMaster=auto", "-o", "ControlPersist=60"]);
            command.arg("-o").arg(format!("ControlPath={}/%C", dir.display()));
        }
        let to_file = output.is_some();
        let mut child = command
            .args(["-a", "-x", &self.host, &line])
            .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(output.map_or_else(Stdio::piped, Stdio::from))
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        if let (Some(mut stdin), Some(input)) = (child.stdin.take(), input) {
            std::thread::spawn(move || stdin.write_all(&input));
        }
        // La conexión compartida puede quedarse con el canal de errores abierto:
        // no se espera a que lo cierre.
        let (send, errors) = channel();
        if let Some(mut stderr) = child.stderr.take() {
            std::thread::spawn(move || {
                let mut buffer = [0; 4096];
                while let Ok(n @ 1..) = stderr.read(&mut buffer) {
                    let _ = send.send(buffer[..n].to_vec());
                }
            });
        }
        let mut out = vec![];
        if let Some(mut stdout) = child.stdout.take().filter(|_| !to_file) {
            stdout.read_to_end(&mut out).map_err(|e| e.to_string())?;
        }
        let status = child.wait().map_err(|e| e.to_string())?;
        match status.code() {
            Some(code) if code != 255 => Ok((code, out)),
            _ => {
                let mut text = vec![];
                while let Ok(part) = errors.recv_timeout(Duration::from_millis(200)) {
                    text.extend(part);
                }
                Err(explain(&String::from_utf8_lossy(&text)))
            },
        }
    }

    /// Nombre y versión del sistema, como «Ubuntu 24.04 LTS».
    pub fn system(&self) -> Option<String> {
        let script = r#"[ -r /etc/os-release ] && . /etc/os-release; echo "${PRETTY_NAME:-$(uname -sr)}""#;
        let (code, out) = self.run(script, &[], None, None).ok()?;
        (code == 0).then(|| String::from_utf8_lossy(&out).into_owned())
    }

    /// Lista varias carpetas de una vez, con su ruta completa. `~` y vacío son la
    /// carpeta del usuario.
    pub fn list(&self, dirs: &[&str]) -> Result<Vec<Result<(PathBuf, Listing), String>>, String> {
        let (_, out) = self.run(LIST, dirs, None, None)?;
        let text = String::from_utf8_lossy(&out);
        let mut found: Vec<Result<(PathBuf, Listing), String>> = vec![];
        for line in text.lines() {
            if let Some(path) = line.strip_prefix('\u{1}') {
                found.push(Ok((path.into(), vec![])));
            } else if line.starts_with('\u{2}') {
                found.push(Err("No existe o no tienes permiso".into()));
            } else if let Some(Ok((_, list))) = found.last_mut() {
                let name = line.trim_end_matches('/');
                if !name.is_empty() {
                    list.push((name.to_owned(), line.ends_with('/')));
                }
            }
        }
        if found.len() == dirs.len() { Ok(found) } else { Err("El servidor respondió algo inesperado".into()) }
    }

    pub fn read(&self, path: &str, most: u64) -> Result<String, String> {
        const NOT_TEXT: &str = "No es texto o es muy grande: descárgalo con clic derecho";
        match self.run(READ, &[path, &most.to_string()], None, None)? {
            (0, out) => String::from_utf8(out).ok().filter(|t| !t.contains('\0')).ok_or(NOT_TEXT.into()),
            (7, _) => Err(NOT_TEXT.into()),
            (code, _) => Err(reason(code)),
        }
    }

    pub fn download(&self, path: &str, to: &Path) -> Result<(), String> {
        let mut part = to.as_os_str().to_owned();
        part.push(".descarga");
        let part = PathBuf::from(part);
        let file = File::create(&part).map_err(|e| e.to_string())?;
        let result = match self.run(READ, &[path, "999999999999"], None, Some(file)) {
            Ok((0, _)) => fs::rename(&part, to).map_err(|e| e.to_string()),
            Ok((code, _)) => Err(reason(code)),
            Err(err) => Err(err),
        };
        if result.is_err() {
            let _ = fs::remove_file(&part);
        }
        result
    }

    /// Con `old`, no escribe si el archivo ya no es ese. Con `keep`, deja allá una
    /// copia de lo que había, en `~/.lpac-copias`.
    pub fn save(&self, path: &str, old: Option<&str>, new: &str, keep: bool) -> Result<(), SaveError> {
        let old = old.map(|t| cksum(t.as_bytes())).unwrap_or_default();
        let args = [path, &old, &cksum(new.as_bytes()), if keep { "1" } else { "0" }];
        match self.run(SAVE, &args, Some(new.as_bytes().to_vec()), None) {
            Ok((0, _)) => Ok(()),
            Ok((3, _)) => Err(SaveError::Conflict),
            Ok((code, _)) => Err(SaveError::Other(reason(code))),
            Err(err) => Err(SaveError::Other(err)),
        }
    }
}

fn reason(code: i32) -> String {
    match code {
        4 => "Ya no existe en el servidor".into(),
        5 => "El servidor no pudo escribirlo; el archivo quedó como estaba".into(),
        6 => "Tu usuario no tiene permiso".into(),
        _ => format!("El servidor respondió con el error {code}"),
    }
}

fn explain(error: &str) -> String {
    let last = error.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("se cortó");
    if error.contains("Permission denied") {
        "Para ver archivos hace falta entrar con llave, sin contraseña".into()
    } else if error.contains("Host key verification failed") {
        "Conéctate una vez en la consola para aceptar el servidor".into()
    } else {
        format!("Sin conexión: {last}")
    }
}

/// Un `ssh` de mentira que corre los guiones en este equipo, con `home` de casa.
#[cfg(test)]
pub fn fake(home: &Path) -> Link {
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir_all(home).unwrap();
    let program = home.join(".ssh-falso");
    let script = format!("#!/bin/sh\nfor a; do last=$a; done\nexport HOME={}\ncd; exec sh -c \"$last\"\n", quote(&home.to_string_lossy()));
    fs::write(&program, script).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    Link { host: "web".into(), program }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_titles() {
        assert_eq!(title_dir("root@web: ~/sitio web"), Some("~/sitio web"));
        assert_eq!(title_dir("root@web:/var/www"), Some("/var/www"));
        assert_eq!(title_dir("root@web: ~"), Some("~"));
        for no in ["vim a@b", "nota: ~/x", "root@web: htop", "ver root@web: /x", ""] {
            assert_eq!(title_dir(no), None, "{no}");
        }
    }

    #[test]
    fn reads_and_writes_on_the_other_side() {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(cksum(b""), "4294967295 0");
        assert_eq!(cksum(b"123456789"), "930766865 9");
        let home = std::env::temp_dir().join(format!("elepe-remote-{}", std::process::id())).join("ca'sa $x");
        let link = fake(&home);
        let home = home.canonicalize().unwrap();
        fs::create_dir_all(home.join("sitio/-raro ñ")).unwrap();
        std::os::unix::fs::symlink(home.join("sitio"), home.join("enlace")).unwrap();
        let file = home.join("sitio/it's $(x).conf");
        fs::write(&file, "uno\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        let path = file.to_str().unwrap();

        let found = link.list(&["", "~/sitio", "/no/existe"]).unwrap();
        let (_, list) = found[0].as_ref().unwrap();
        assert!(list.contains(&("sitio".into(), true)) && list.contains(&("enlace".into(), true)));
        let (dir, list) = found[1].as_ref().unwrap();
        assert!(dir.ends_with("sitio") && list.contains(&("-raro ñ".into(), true)));
        assert!(list.contains(&("it's $(x).conf".into(), false)));
        assert!(found[2].is_err());

        assert_eq!(link.read(path, 100).as_deref(), Ok("uno\n"));
        assert!(link.read(path, 2).is_err() && link.read("/no", 9).is_err());
        let copies = || {
            let all = fs::read_dir(home.join(".lpac-copias")).unwrap().flatten();
            all.map(|f| fs::read_to_string(f.path()).unwrap()).collect::<Vec<_>>()
        };
        link.save(path, Some("uno\n"), "dos ñ", true).unwrap();
        assert_eq!((fs::read_to_string(&file).unwrap().as_str(), copies()), ("dos ñ", vec!["uno\n".to_owned()]));
        assert_eq!(fs::metadata(&file).unwrap().mode() & 0o777, 0o640);
        // Otro lo cambió: no se toca salvo que se insista.
        assert_eq!(link.save(path, Some("uno\n"), "tres", true), Err(SaveError::Conflict));
        assert_eq!((fs::read_to_string(&file).unwrap().as_str(), copies().len()), ("dos ñ", 1));
        link.save(path, None, "", false).unwrap();
        assert_eq!((fs::read_to_string(&file).unwrap().as_str(), copies().len()), ("", 1));
        // Si lo nuevo llega cortado, el archivo queda como estaba.
        fs::write(&file, "vivo").unwrap();
        let (code, _) = link.run(SAVE, &[path, "", &cksum(b"completo"), "1"], Some(b"comp".to_vec()), None).unwrap();
        assert_eq!((code, fs::read_to_string(&file).unwrap().as_str(), copies().len()), (5, "vivo", 1));

        let to = home.join("bajado");
        link.download(path, &to).unwrap();
        assert_eq!(fs::read_to_string(&to).unwrap(), "vivo");
        assert!(link.download("/no", &home.join("nada")).is_err() && !home.join("nada.descarga").exists());
        fs::remove_dir_all(home.parent().unwrap()).unwrap();
    }

    #[test]
    fn reads_only_real_servers() {
        let home = std::env::temp_dir().join(format!("elepe-ssh-{}", std::process::id()));
        fs::create_dir_all(home.join(".ssh/conf.d")).unwrap();
        let config = "Include conf.d/*.conf\n# Host viejo\nHost gh\n  HostName github.com\nHost gl\n  User git\n\
            Host web web2\n\tHostName = 10.0.0.1\n  user root\n  User otro\nHost *\n  User yo\nHost solo\nMatch all\n  User x\nHost a;b -x\n";
        fs::write(home.join(".ssh/config"), config).unwrap();
        fs::write(home.join(".ssh/conf.d/a.conf"), "host db\n  hostname \"db.local\"\n").unwrap();
        fs::write(home.join(".ssh/conf.d/a.bak"), "Host no\n").unwrap();
        let mut hosts = vec![];
        read(&home.join(".ssh/config"), &home, 0, &mut hosts);
        let found: Vec<_> = hosts.iter().map(|h| (h.alias.as_str(), h.about.as_str())).collect();
        assert_eq!(found, [("db", "db.local"), ("web", "root@10.0.0.1"), ("solo", "solo")]);
        assert_eq!(command(&hosts[1].alias), "ssh web");
        fs::remove_dir_all(home).unwrap();
    }
}
