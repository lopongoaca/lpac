//! «¿Cómo se hace…?» (⌘I): sugiere comandos para la consola que se está viendo,
//! también si es la de un servidor. Lo elegido solo queda escrito.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

use eframe::egui::{
    Align2, Area, Context, Frame, Id as UiId, Key, Modifiers, Order, Sense, Spinner, Stroke, TextEdit, pos2, vec2,
};

use crate::model::Id;
use crate::ssh::Link;
use crate::theme::{self, HOVER, SELECTED, TEXT, TEXT_DIM, TEXT_MID, WAITING};

/// Las mismas instrucciones que usa `#` en la consola.
const HOOKS: &str = include_str!("hooks.zsh");
const HERE: &str = "zsh para macOS (herramientas BSD, no GNU)";
/// Archivos que dicen con qué se trabaja en una carpeta.
const MARKS: [&str; 14] = [
    ".git", "package.json", "pnpm-lock.yaml", "yarn.lock", "package-lock.json", "bun.lock", "Cargo.toml", "go.mod",
    "pyproject.toml", "requirements.txt", "composer.json", "Gemfile", "Makefile", "docker-compose.yml",
];

/// Sistema de cada servidor ya consultado.
pub type Systems = Arc<Mutex<HashMap<String, String>>>;

/// Dónde se va a escribir el comando.
#[derive(Clone)]
pub enum Place {
    Here(PathBuf),
    /// Sin `Link` si no se sabe a qué servidor se entró.
    Server(Option<Link>),
}

#[derive(Clone, PartialEq, Debug)]
struct Choice {
    command: String,
    about: String,
}

type Answer = Result<Vec<Choice>, String>;

enum Phase {
    Writing,
    Waiting(Receiver<Answer>),
    Choosing(Vec<Choice>, usize),
    Failed(String),
}

pub struct Ask {
    pub tab: Id,
    place: Place,
    program: Option<PathBuf>,
    systems: Systems,
    request: String,
    phase: Phase,
}

pub enum Outcome {
    Open,
    Close,
    Write(String),
}

fn instructions() -> &'static str {
    let text = HOOKS.split_once("_elepe_ask_prompt='").map_or("", |t| t.1);
    text.split_once("'\n").map_or(text, |t| t.0)
}

/// Una app abierta desde Finder no recibe el PATH de la consola.
fn find_claude() -> Option<PathBuf> {
    let home = dirs::home_dir().unwrap_or_default();
    let usual = [
        home.join(".local/bin/claude"),
        "/opt/homebrew/bin/claude".into(),
        "/usr/local/bin/claude".into(),
        home.join(".claude/local/claude"),
    ];
    usual.into_iter().find(|p| p.is_file()).or_else(|| {
        let shell = Command::new("/bin/zsh").args(["-lic", "whence -p claude"]).stdin(Stdio::null()).output().ok()?;
        let path = String::from_utf8(shell.stdout).ok()?;
        path.lines().last().map(PathBuf::from).filter(|p| p.is_file())
    })
}

fn clean(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().trim().to_owned()
}

fn parse(text: &str) -> Answer {
    let options: Vec<_> = text
        .lines()
        .filter_map(|l| l.rsplit_once(" ## "))
        .map(|(command, about)| Choice { command: clean(command), about: clean(about) })
        .filter(|o| !o.command.is_empty())
        .collect();
    if !options.is_empty() {
        return Ok(options);
    }
    let first = text.lines().map(|l| clean(l.trim_start_matches(['#', ' ']))).find(|l| !l.is_empty());
    Err(first.unwrap_or("No hubo respuesta. Inténtalo de nuevo.".into()))
}

fn answer(program: Option<PathBuf>, place: &Place, systems: &Systems, request: &str) -> Answer {
    let Some(program) = program.or_else(find_claude) else {
        return Err("Para sugerir comandos hace falta Claude Code (claude).".into());
    };
    let (system, around) = match place {
        Place::Here(dir) => {
            let found: Vec<_> = MARKS.into_iter().filter(|m| dir.join(m).exists()).collect();
            let found = if found.is_empty() { "nada especial".into() } else { found.join(" ") };
            (HERE.to_owned(), format!("\nEn la carpeta actual hay: {found}"))
        },
        Place::Server(link) => {
            let system = link.as_ref().and_then(|link| {
                let known = systems.lock().unwrap().get(&link.host).cloned();
                known.or_else(|| {
                    let found = clean(&link.system()?).chars().take(60).collect::<String>();
                    systems.lock().unwrap().insert(link.host.clone(), found.clone());
                    Some(found)
                })
            });
            let system = system.filter(|s| !s.is_empty()).unwrap_or("Linux, sin saber cuál".into());
            (format!("la consola de un servidor con {system}"), String::new())
        },
    };
    let output = Command::new(&program)
        .args(["-p", "--model", "haiku", "--tools", "", "--setting-sources", "", "--strict-mcp-config"])
        .args(["--no-session-persistence", "--disable-slash-commands", "--system-prompt"])
        .arg(instructions().replace(HERE, &system))
        .arg(format!("Pedido: {request}{around}"))
        .current_dir("/")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&output.stdout);
    if text.trim().is_empty() { parse(&String::from_utf8_lossy(&output.stderr)) } else { parse(&text) }
}

impl Ask {
    pub fn new(tab: Id, place: Place, program: Option<PathBuf>, systems: Systems) -> Self {
        Self { tab, place, program, systems, request: String::new(), phase: Phase::Writing }
    }

    fn start(&mut self, ctx: &Context) {
        let request = clean(self.request.trim_start_matches(['#', ' ']));
        if request.is_empty() {
            return;
        }
        let (send, receive) = channel();
        let (program, place, systems, ctx) =
            (self.program.clone(), self.place.clone(), self.systems.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = send.send(answer(program, &place, &systems, &request));
            ctx.request_repaint();
        });
        self.phase = Phase::Waiting(receive);
    }

    pub fn show(&mut self, ctx: &Context) -> Outcome {
        let key = |k| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        let (up, down) = (key(Key::ArrowUp), key(Key::ArrowDown));
        let (enter, escape) = (key(Key::Enter), key(Key::Escape));
        if escape {
            return Outcome::Close;
        }
        if let Phase::Waiting(receive) = &self.phase
            && let Ok(answer) = receive.try_recv()
        {
            self.phase = match answer {
                Ok(options) => Phase::Choosing(options, 0),
                Err(err) => Phase::Failed(err),
            };
        } else if let Phase::Choosing(options, index) = &mut self.phase {
            let count = options.len();
            if up {
                *index = (*index + count - 1) % count;
            } else if down {
                *index = (*index + 1) % count;
            } else if enter {
                return Outcome::Write(options[*index].command.clone());
            }
        } else if enter && !matches!(self.phase, Phase::Waiting(_)) {
            self.start(ctx);
        }

        let mut outcome = Outcome::Open;
        let width = (ctx.content_rect().width() - 40.0).min(560.0);
        let area = Area::new(UiId::new("ask"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_TOP, vec2(0.0, 70.0))
            .show(ctx, |ui| {
                Frame::popup(ui.style()).inner_margin(8).corner_radius(10).show(ui, |ui| {
                    ui.set_width(width);
                    let edit = TextEdit::singleline(&mut self.request)
                        .id(UiId::new("ask-request"))
                        .font(theme::ui(13.5))
                        .hint_text("¿Qué quieres hacer?")
                        .frame(Frame::NONE.inner_margin(6))
                        .desired_width(width);
                    let response = ui.add(edit);
                    if !response.has_focus() {
                        response.request_focus();
                    }
                    if response.changed() {
                        // Lo que hubiera era de otra pregunta.
                        self.phase = Phase::Writing;
                    }
                    let line = Stroke::new(1.0, ui.visuals().window_stroke.color);
                    ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), line);
                    ui.add_space(4.0);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let inside = width - 20.0;
                    if let Phase::Choosing(options, index) = &mut self.phase {
                        for (i, option) in options.iter().enumerate() {
                            let selected = i == *index;
                            let ink = if selected { TEXT } else { TEXT_MID };
                            let danger = option.about.starts_with("Ojo");
                            let about = if danger { WAITING } else { TEXT_DIM };
                            let command = theme::mono(12.5, false, false);
                            let command = ui.painter().layout(option.command.clone(), command, ink, inside);
                            let about = ui.painter().layout(option.about.clone(), theme::ui(11.0), about, inside);
                            let height = command.size().y + about.size().y + 13.0;
                            let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
                            if selected || response.hovered() {
                                ui.painter().rect_filled(rect, 6, if selected { SELECTED } else { HOVER });
                            }
                            let at = rect.min + vec2(10.0, 5.0);
                            let below = at + vec2(0.0, command.size().y + 2.0);
                            ui.painter().galley(at, command, ink);
                            ui.painter().galley(below, about, TEXT_DIM);
                            if response.clicked() {
                                outcome = Outcome::Write(option.command.clone());
                            }
                        }
                    }
                    let place = match &self.place {
                        Place::Here(_) => "en este Mac".to_owned(),
                        Place::Server(Some(link)) => format!("en {}", link.host),
                        Place::Server(None) => "en el servidor".to_owned(),
                    };
                    let (text, color) = match &self.phase {
                        Phase::Writing => (format!("Enter busca comandos para usar {place}"), TEXT_DIM),
                        Phase::Waiting(_) => ("Buscando comandos…".to_owned(), TEXT_MID),
                        Phase::Choosing(..) => (format!("↑↓ y Enter: queda escrito {place}, sin ejecutarse"), TEXT_DIM),
                        Phase::Failed(err) => (err.clone(), WAITING),
                    };
                    let left = if matches!(self.phase, Phase::Waiting(_)) { 28.0 } else { 8.0 };
                    let galley = ui.painter().layout(text, theme::ui(11.5), color, width - left - 8.0);
                    let (rect, _) = ui.allocate_exact_size(vec2(width, galley.size().y + 12.0), Sense::hover());
                    if left > 8.0 {
                        let spot = eframe::egui::Rect::from_center_size(rect.left_center() + vec2(14.0, 0.0), vec2(12.0, 12.0));
                        ui.put(spot, Spinner::new().size(12.0).color(TEXT_DIM));
                    }
                    ui.painter().galley(pos2(rect.left() + left, rect.top() + 6.0), galley, color);
                });
            });
        let outside = ctx.input(|i| {
            i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !area.response.rect.contains(p))
        });
        if outside { Outcome::Close } else { outcome }
    }
}

/// Dónde está escribiendo una consola.
pub fn place(cwd: &Path, remote: bool, host: Option<&str>) -> Place {
    if remote { Place::Server(host.map(Link::new)) } else { Place::Here(cwd.to_path_buf()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn understands_the_answer() {
        assert!(instructions().starts_with("Conviertes") && instructions().ends_with("diga por qué."));
        assert!(instructions().contains(HERE));
        let options = parse("ls -la ## Lista\nsobra\nrm X ## Ojo: \u{1b}[31mborra\necho 'a ## b' ## Dos\n").unwrap();
        let seen: Vec<_> = options.iter().map(|o| (o.command.as_str(), o.about.as_str())).collect();
        assert_eq!(seen, [("ls -la", "Lista"), ("rm X", "Ojo:  [31mborra"), ("echo 'a ## b'", "Dos")]);
        assert_eq!(parse("## No es un comando.\n"), Err("No es un comando.".into()));
        assert!(parse("").is_err());
    }
}
