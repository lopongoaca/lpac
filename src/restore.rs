//! Recordar qué corría en cada consola y cómo volver a lanzarlo.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Lo que estaba corriendo en una consola.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Running {
    pub line: String,
    /// El mismo comando con los alias resueltos; solo sirve para reconocerlo.
    #[serde(default)]
    pub full: String,
    /// Conversación de Claude Code abierta en ese momento.
    #[serde(default)]
    pub claude: Option<String>,
}

/// Comando para el shell nuevo. Con `go` se ejecuta; si no, queda escrito.
#[derive(Clone, PartialEq, Debug)]
pub struct Resume {
    pub line: String,
    pub go: bool,
}

impl Running {
    /// Lee la nota del shell: comando escrito y expandido, separados por NUL.
    pub fn parse(note: &str, claude: Option<String>) -> Option<Self> {
        let mut parts = note.split('\0');
        let (line, full) = (parts.next()?.trim(), parts.next().unwrap_or("").trim());
        let line = if line.is_empty() { full } else { line };
        (!line.is_empty()).then(|| Self { line: line.into(), full: full.into(), claude })
    }
}

pub fn claude_dir() -> PathBuf {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".claude"))
}

/// Un id se pone en una línea de comandos: solo se acepta algo tipo UUID.
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && !id.starts_with('-') && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// Id de la conversación que tiene abierta el proceso `pid`, si es Claude Code.
pub fn claude_session(pid: i32) -> Option<String> {
    session_in(&claude_dir(), pid)
}

/// Id que ya venía en el comando: `claude --resume <id>`. Cubre el rato en que
/// Claude aún no ha registrado su proceso, p. ej. si pregunta por la carpeta.
fn resumed_id(line: &str) -> Option<&str> {
    let mut words = line.split_whitespace().skip_while(|w| is_assignment(w));
    if words.next()?.rsplit('/').next() != Some("claude") {
        return None;
    }
    let looks_like_id = |id: &&str| valid_id(id) && id.len() == 36;
    while let Some(word) = words.next() {
        match word {
            "--resume" | "-r" => return words.next().filter(looks_like_id),
            _ => {
                if let Some(id) = word.strip_prefix("--resume=") {
                    return Some(id).filter(looks_like_id);
                }
            },
        }
    }
    None
}

fn session_in(dir: &Path, pid: i32) -> Option<String> {
    let text = fs::read_to_string(dir.join(format!("sessions/{pid}.json"))).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value.get("sessionId")?.as_str().filter(|id| valid_id(id)).map(str::to_owned)
}

fn transcript(id: &str) -> Option<PathBuf> {
    let projects = fs::read_dir(claude_dir().join("projects")).ok()?;
    projects.flatten().map(|p| p.path().join(format!("{id}.jsonl"))).find(|p| p.exists())
}

/// Claude solo puede retomar conversaciones que llegaron a tener mensajes.
fn has_transcript(id: &str) -> bool {
    transcript(id).is_some()
}

/// Lo último que escribió Claude en una conversación.
pub fn last_message(id: &str) -> Option<String> {
    last_message_in(&transcript(id).filter(|_| valid_id(id))?)
}

/// Solo lee el final: el archivo puede pesar muchos megas.
fn last_message_in(path: &Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    const TAIL: u64 = 256 * 1024;
    let mut file = fs::File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(size.saturating_sub(TAIL))).ok()?;
    let mut bytes = vec![];
    file.take(TAIL).read_to_end(&mut bytes).ok()?;
    String::from_utf8_lossy(&bytes).lines().rev().find_map(|line| {
        let value: serde_json::Value = serde_json::from_str(line).ok()?;
        if value["type"] != "assistant" || value["isSidechain"] == true {
            return None;
        }
        let parts = value["message"]["content"].as_array()?;
        let text = parts.iter().rev().find(|p| p["type"] == "text")?["text"].as_str()?.trim();
        (!text.is_empty()).then(|| text.to_owned())
    })
}

pub fn plan(running: &Running) -> Option<Resume> {
    plan_with(running, has_transcript)
}

fn plan_with(running: &Running, resumable: impl Fn(&str) -> bool) -> Option<Resume> {
    let line = running.line.trim();
    if line.is_empty() || line.len() > 4000 || line.chars().any(char::is_control) {
        return None;
    }
    let full = if running.full.is_empty() { line } else { &running.full };
    if let Some(id) = running.claude.as_deref().or_else(|| resumed_id(full)).filter(|id| valid_id(id)) {
        let resume = if resumable(id) { format!(" --resume {id}") } else { String::new() };
        return Some(Resume { line: format!("{}{resume}", claude_base(full)), go: true });
    }
    Some(Resume { line: line.to_owned(), go: is_safe(full) })
}

fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// `claude` con las opciones que vale la pena conservar; sin el mensaje inicial
/// ni la conversación anterior, para no repetirlos.
fn claude_base(line: &str) -> String {
    const FLAGS: [&str; 2] = ["--dangerously-skip-permissions", "--allow-dangerously-skip-permissions"];
    const VALUES: [&str; 4] = ["--model", "--permission-mode", "--effort", "--agent"];
    let plain = |w: &str| w.chars().all(|c| c.is_alphanumeric() || "-_./:=[]@".contains(c));
    let mut out = vec!["claude".to_owned()];
    let mut words = line.split_whitespace();
    while let Some(word) = words.next() {
        let name = word.split('=').next().unwrap_or(word);
        if FLAGS.contains(&word) || (VALUES.contains(&name) && name != word && plain(word)) {
            out.push(word.to_owned());
        } else if VALUES.contains(&word)
            && let Some(value) = words.next().filter(|v| plain(v))
        {
            out.extend([word.to_owned(), value.to_owned()]);
        }
    }
    // Los corchetes de un modelo como `opus[1m]` son comodines para zsh.
    out.iter().map(|w| if w.contains('[') { format!("'{w}'") } else { w.clone() }).collect::<Vec<_>>().join(" ")
}

/// Programas interactivos y servidores de desarrollo: repetirlos no hace daño.
/// Todo lo demás (deploys, migraciones, scripts…) lo decide la persona.
fn is_safe(line: &str) -> bool {
    if line.contains(['\n', ';', '&', '|', '<', '>', '`', '$', '(', ')']) {
        return false;
    }
    let words: Vec<&str> = line.split_whitespace().skip_while(|w| is_assignment(w)).collect();
    let Some((program, args)) = words.split_first() else { return false };
    let program = program.rsplit('/').next().unwrap_or(program);
    const SCRIPTS: [&str; 7] = ["dev", "develop", "start", "serve", "watch", "preview", "storybook"];
    let script = |name: &str| SCRIPTS.contains(&name.split(':').next().unwrap_or(name));
    let first = args.first().copied().unwrap_or("");
    match program {
        "claude" => args.is_empty(),
        "lazygit" | "lazydocker" | "gitui" | "tig" | "vim" | "nvim" | "vi" | "nano" | "hx" | "less" | "man"
        | "top" | "htop" | "btop" | "yazi" | "ranger" | "nnn" | "k9s" => true,
        "ssh" => {
            // Solo entrar: sin comando remoto ni opciones que ejecuten algo aquí.
            let mut rest = args.iter();
            let mut host = None;
            while let Some(a) = rest.next() {
                match *a {
                    "-4" | "-6" | "-A" | "-C" | "-q" | "-t" | "-v" => {},
                    "-p" | "-i" | "-l" | "-J" => drop(rest.next()),
                    a if host.is_none() && crate::ssh::valid(a) => host = Some(a),
                    _ => return false,
                }
            }
            host.is_some()
        },
        "tail" => args.iter().any(|a| matches!(*a, "-f" | "-F")),
        "pnpm" | "npm" | "yarn" | "bun" => {
            // Salta opciones como `--filter web` o `-C carpeta`.
            let mut rest = args.iter().copied().peekable();
            while let Some(a) = rest.peek() {
                match *a {
                    "--filter" | "-F" | "-C" | "--dir" | "--prefix" | "--cwd" | "-w" | "--workspace" => {
                        rest.next();
                        rest.next();
                    },
                    "run" => {
                        rest.next();
                    },
                    a if a.starts_with('-') => {
                        rest.next();
                    },
                    _ => break,
                }
            }
            rest.next().is_some_and(script)
        },
        "vite" => args.is_empty() || first.starts_with('-') || script(first),
        "next" | "astro" | "nuxt" | "turbo" => script(first),
        _ => false,
    }
}

/// Carpeta de apoyo: el `.zshenv` propio y una nota por consola.
pub struct Hooks {
    pub zdotdir: PathBuf,
    /// La app ya notifica: se le pide a `claude-notifier` que no lo repita.
    pub quiet: bool,
    run: PathBuf,
}

impl Hooks {
    pub fn install(dir: &Path) -> std::io::Result<Self> {
        use std::os::unix::fs::PermissionsExt;
        let hooks = Self { quiet: false, zdotdir: dir.join("zsh"), run: dir.join("run") };
        for d in [&hooks.zdotdir, &hooks.run] {
            fs::create_dir_all(d)?;
            // Un comando puede llevar secretos: solo para este usuario.
            fs::set_permissions(d, fs::Permissions::from_mode(0o700))?;
        }
        // Notas de instancias que ya no existen (cierre forzado, reinicio).
        for note in fs::read_dir(&hooks.run)?.flatten() {
            let name = note.file_name().to_string_lossy().into_owned();
            let pid = name.split('-').next().and_then(|p| p.parse::<i32>().ok());
            if pid.is_some_and(|pid| unsafe { libc::kill(pid, 0) } != 0) {
                let _ = fs::remove_file(note.path());
            }
        }
        fs::write(hooks.zdotdir.join(".zshenv"), include_str!("hooks.zsh"))?;
        Ok(hooks)
    }

    /// Si no se pudo crear la carpeta: zsh arranca igual, sin anotar nada.
    pub fn fallback() -> Self {
        Self { quiet: false, zdotdir: dirs::home_dir().unwrap_or_default(), run: std::env::temp_dir() }
    }

    /// Nota de una consola. Lleva el pid para que dos instancias no se pisen.
    pub fn note(&self, id: u64) -> PathBuf {
        self.run.join(format!("{}-{id}", std::process::id()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_last_message() {
        let path = std::env::temp_dir().join(format!("elepe-transcript-{}.jsonl", std::process::id()));
        let lines = [
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"viejo"}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Listo"}]}}"#,
            r#"{"type":"assistant","isSidechain":true,"message":{"content":[{"type":"text","text":"ajeno"}]}}"#,
            r#"{"type":"user","message":{"content":"hola"}}"#,
            "{ roto",
        ];
        fs::write(&path, lines.join("\n")).unwrap();
        assert_eq!(last_message_in(&path).as_deref(), Some("Listo"));
        fs::remove_file(path).unwrap();
    }

    fn plan_line(line: &str) -> Resume {
        plan_with(&Running { line: line.into(), full: String::new(), claude: None }, |_| true).unwrap()
    }

    #[test]
    fn only_harmless_commands_run_alone() {
        for line in [
            "lazygit",
            "pnpm dev",
            "pnpm run dev",
            "npm start",
            "npm run dev:web -- --port 3001",
            "PORT=3000 pnpm --filter web dev",
            "bun run --hot dev",
            "nvim src/main.rs",
            "tail -f log.txt",
            "ssh web",
            "ssh -p 2222 -i ~/.ssh/id root@10.0.0.1",
            "claude",
        ] {
            assert!(plan_line(line).go, "{line}");
        }
        for line in [
            "git push",
            "ssh web reboot",
            "ssh -o ProxyCommand=x web",
            "ssh -p 22",
            "vercel --prod",
            "pnpm run deploy",
            "pnpm i",
            "npm publish",
            "node server.js",
            "rm -rf dist",
            "sudo htop",
            "pnpm dev && rm -rf x",
            "vim $(rm x)",
            "claude -p hola",
            "tail notas",
        ] {
            let plan = plan_line(line);
            assert!(!plan.go, "{line}");
            assert_eq!(plan.line, line);
        }
        assert_eq!(plan(&Running { line: "a\nb".into(), full: String::new(), claude: None }), None);
    }

    #[test]
    fn reads_the_conversation_of_a_process() {
        let dir = std::env::temp_dir().join(format!("elepe-claude-{}", std::process::id()));
        fs::create_dir_all(dir.join("sessions")).unwrap();
        fs::write(dir.join("sessions/42.json"), r#"{"pid":42,"sessionId":"ab-12"}"#).unwrap();
        fs::write(dir.join("sessions/43.json"), r#"{"sessionId":"x; rm"}"#).unwrap();
        assert_eq!(session_in(&dir, 42).as_deref(), Some("ab-12"));
        assert_eq!(session_in(&dir, 43), None);
        assert_eq!(session_in(&dir, 44), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn aliases_are_recognised_but_kept_as_typed() {
        let r = plan(&Running::parse("lg\0lazygit\0", None).unwrap()).unwrap();
        assert_eq!(r, Resume { line: "lg".into(), go: true });
        let r = plan(&Running::parse("dev\0pnpm dev\nrm x\0", None).unwrap()).unwrap();
        assert_eq!(r, Resume { line: "dev".into(), go: false });
        assert_eq!(Running::parse("", None), None);
    }

    #[test]
    fn claude_comes_back_to_the_same_conversation() {
        let run = |line: &str, id: &str, known: bool| {
            plan_with(&Running { line: line.into(), full: String::new(), claude: Some(id.into()) }, |_| known).unwrap()
        };
        let r = run("claude", "ab-12", true);
        assert_eq!((r.line.as_str(), r.go), ("claude --resume ab-12", true));
        // Sin mensajes todavía no hay nada que retomar.
        assert_eq!(run("claude", "ab-12", false).line, "claude");
        let line = "claude --model opus --dangerously-skip-permissions -r viejo 'arregla el bug'";
        assert_eq!(
            run(line, "ab-12", true).line,
            "claude --model opus --dangerously-skip-permissions --resume ab-12"
        );
        assert_eq!(run("claude --model=opus[1m]", "a", true).line, "claude '--model=opus[1m]' --resume a");
        // Cerrar antes de que Claude registre su proceso no pierde el hilo.
        let id = "1ea02338-f3f1-4d39-aad6-ac006548e844";
        let line = format!("claude --resume {id}");
        assert_eq!(plan_line(&line), Resume { line: line.clone(), go: true });
        assert!(!plan_line("claude --resume mi-tema").go);
        // Un id raro nunca llega a la línea de comandos.
        assert!(!run("claude; x", "a; rm -rf", true).line.contains("--resume"));
    }
}
