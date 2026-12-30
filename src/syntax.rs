//! Colores de sintaxis. No analiza de verdad: reconoce comentarios, textos,
//! palabras clave y etiquetas, que es lo que hace falta para leer cómodo.

use std::path::Path;

use eframe::egui::text::{LayoutJob, LayoutSection, TextFormat};
use eframe::egui::{Color32, FontId, Grid, Popup, Response, RichText};

use crate::theme;

/// Más allá de esto se muestra sin colores, para que escribir siga siendo fluido.
const MAX: usize = 400_000;
/// Lo mismo con las líneas: las de archivos minificados son enormes.
const MAX_LINE: usize = 10_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Text,
    Comment,
    Str,
    Keyword,
    Number,
    Func,
    Type,
    Tag,
    Attr,
}

impl Kind {
    fn color(self) -> Color32 {
        match self {
            Kind::Text => theme::indexed(256),
            Kind::Comment => theme::TEXT_DIM,
            Kind::Str => theme::indexed(2),
            Kind::Keyword => theme::indexed(5),
            Kind::Number => theme::WAITING,
            Kind::Func => theme::indexed(4),
            Kind::Type => theme::indexed(6),
            Kind::Tag => theme::indexed(1),
            Kind::Attr => theme::indexed(3),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Plain,
    Code(&'static Spec),
    Markup(Flavor),
    Css,
    Config(Flavor),
    Markdown,
    Diff,
}

#[derive(Clone, Copy, PartialEq)]
enum Flavor {
    Html,
    Xml,
    Astro,
    Svelte,
    Vue,
    Php,
    Yaml,
    Ini,
}

pub struct Language {
    /// Como se escribe en el archivo de una nota; los mismos de Heynote.
    pub key: &'static str,
    pub name: &'static str,
    /// Extensiones, o nombres completos de archivo.
    files: &'static str,
    mode: Mode,
}

pub type Lang = &'static Language;

impl PartialEq for Language {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl std::fmt::Debug for Language {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.key)
    }
}

const fn lang(key: &'static str, name: &'static str, files: &'static str, mode: Mode) -> Language {
    Language { key, name, files, mode }
}

/// La primera es texto sin colores.
pub static LANGUAGES: [Language; 30] = [
    lang("text", "Texto", "txt log", Mode::Plain),
    lang("markdown", "Markdown", "md mdx markdown", Mode::Markdown),
    lang("javascript", "JavaScript", "js mjs cjs jsx", Mode::Code(&JS)),
    lang("typescript", "TypeScript", "ts mts cts tsx", Mode::Code(&JS)),
    lang("json", "JSON", "json jsonc json5 webmanifest map", Mode::Code(&JSON)),
    lang("html", "HTML", "html htm njk hbs ejs liquid", Mode::Markup(Flavor::Html)),
    lang("css", "CSS", "css scss sass less pcss", Mode::Css),
    lang("astro", "Astro", "astro", Mode::Markup(Flavor::Astro)),
    lang("svelte", "Svelte", "svelte", Mode::Markup(Flavor::Svelte)),
    lang("vue", "Vue", "vue", Mode::Markup(Flavor::Vue)),
    lang("php", "PHP", "php phtml", Mode::Markup(Flavor::Php)),
    lang("sql", "SQL", "sql", Mode::Code(&SQL)),
    lang("shell", "Shell", "sh bash zsh fish command .zshrc .zshenv .zprofile .bashrc .bash_profile .profile", Mode::Code(&SHELL)),
    lang("python", "Python", "py pyi", Mode::Code(&PYTHON)),
    lang("rust", "Rust", "rs", Mode::Code(&RUST)),
    lang("golang", "Go", "go", Mode::Code(&GO)),
    lang("swift", "Swift", "swift", Mode::Code(&SWIFT)),
    lang("java", "Java", "java gradle groovy", Mode::Code(&JAVA)),
    lang("kotlin", "Kotlin", "kt kts", Mode::Code(&KOTLIN)),
    lang("csharp", "C#", "cs", Mode::Code(&CSHARP)),
    lang("cpp", "C / C++", "c h cc cpp cxx hpp hh m mm ino", Mode::Code(&CPP)),
    lang("ruby", "Ruby", "rb rake gemspec Gemfile Rakefile Podfile Brewfile", Mode::Code(&RUBY)),
    lang("dart", "Dart", "dart", Mode::Code(&DART)),
    lang("lua", "Lua", "lua", Mode::Code(&LUA)),
    lang("yaml", "YAML", "yml yaml", Mode::Config(Flavor::Yaml)),
    lang("toml", "TOML", "toml Cargo.lock", Mode::Config(Flavor::Ini)),
    lang("ini", "INI / .env", "ini env conf cfg properties editorconfig npmrc gitconfig gitignore dockerignore", Mode::Config(Flavor::Ini)),
    lang("xml", "XML / SVG", "xml svg plist xib storyboard xsd rss", Mode::Markup(Flavor::Xml)),
    lang("dockerfile", "Dockerfile", "Dockerfile dockerfile Containerfile Makefile mk", Mode::Code(&DOCKER)),
    lang("diff", "Diff", "diff patch", Mode::Diff),
];

pub fn plain() -> Lang {
    &LANGUAGES[0]
}

pub fn by_key(key: &str) -> Option<Lang> {
    LANGUAGES.iter().find(|l| l.key == key)
}

/// Por el nombre del archivo o, si no dice nada, por su primera línea.
pub fn detect(path: &Path, text: &str) -> Lang {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let has = |what: &str| LANGUAGES.iter().find(|l| l.files.split(' ').any(|f| f == what));
    // `.env.pruebas` y `.gitignore` no tienen una extensión que ayude.
    if name.starts_with(".env") {
        return by_key("ini").unwrap_or(plain());
    }
    let ext = name.rsplit_once('.').map(|(_, ext)| ext.to_lowercase()).unwrap_or_default();
    if let Some(found) = has(&name).or_else(|| has(&ext)) {
        return found;
    }
    let first = text.lines().next().unwrap_or("");
    let shebang = [("python", "python"), ("node", "javascript"), ("ruby", "ruby"), ("php", "php"), ("sh", "shell")];
    let key = shebang.iter().find(|(program, _)| first.starts_with("#!") && first.contains(program));
    key.and_then(|(_, key)| by_key(key)).unwrap_or(plain())
}

/// Lista de lenguajes que se abre al hacer clic en `button`.
pub fn menu(button: &Response, current: Lang) -> Option<Lang> {
    let mut picked = None;
    Popup::menu(button).id(menu_id(button.id)).show(|ui| {
        Grid::new("languages").num_columns(3).spacing([4.0, 2.0]).show(ui, |ui| {
            let rows = LANGUAGES.len().div_ceil(3);
            for row in 0..rows {
                for lang in LANGUAGES.iter().skip(row).step_by(rows) {
                    let color = if lang == current { theme::ACCENT } else { theme::TEXT };
                    if ui.button(RichText::new(lang.name).color(color)).clicked() {
                        picked = Some(lang);
                        ui.close();
                    }
                }
                ui.end_row();
            }
        });
    });
    picked
}

pub fn menu_id(button: eframe::egui::Id) -> eframe::egui::Id {
    button.with("languages")
}

/// Último resultado, para no repetir el trabajo en cada cuadro.
#[derive(Default)]
pub struct Painter {
    last: Option<(Lang, f32, f32, LayoutJob)>,
}

impl Painter {
    pub fn job(&mut self, text: &str, lang: Lang, size: f32, wrap: f32) -> LayoutJob {
        if let Some((l, s, w, job)) = &self.last
            && (*l, *s, *w) == (lang, size, wrap)
            && job.text == text
        {
            return job.clone();
        }
        let job = paint(text, lang, theme::mono(size, false, false), wrap);
        self.last = Some((lang, size, wrap, job.clone()));
        job
    }
}

fn paint(text: &str, lang: Lang, font: FontId, wrap: f32) -> LayoutJob {
    let mut job = LayoutJob::simple(text.to_owned(), font.clone(), Kind::Text.color(), wrap);
    let spans = spans(text, lang);
    if spans.len() > 1 || spans.first().is_some_and(|s| s.1 != Kind::Text) {
        let mut start = 0;
        job.sections = spans
            .into_iter()
            .map(|(end, kind)| {
                let byte_range = start.into()..end.into();
                start = end;
                LayoutSection { leading_space: 0.0, byte_range, format: TextFormat::simple(font.clone(), kind.color()) }
            })
            .collect();
    }
    job
}

/// Dónde termina cada tramo y qué es. Cubren todo el texto, en orden.
fn spans(text: &str, lang: Lang) -> Vec<(usize, Kind)> {
    let mut out = Out::default();
    if text.len() <= MAX && text.lines().all(|l| l.len() <= MAX_LINE) {
        lex(text.as_bytes(), 0, text.len(), lang.mode, &mut out);
    }
    out.to(text.len(), Kind::Text);
    out.0
}

#[derive(Default)]
struct Out(Vec<(usize, Kind)>);

impl Out {
    fn to(&mut self, end: usize, kind: Kind) {
        match self.0.last_mut() {
            Some(last) if end <= last.0 => {},
            Some(last) if last.1 == kind => last.0 = end,
            None if end == 0 => {},
            _ => self.0.push((end, kind)),
        }
    }
}

fn lex(s: &[u8], i: usize, end: usize, mode: Mode, out: &mut Out) {
    match mode {
        Mode::Plain => out.to(end, Kind::Text),
        Mode::Code(spec) => code(s, i, end, spec, out),
        Mode::Markup(flavor) => markup(s, i, end, flavor, out),
        Mode::Css => css(s, i, end, out),
        Mode::Config(flavor) => config(s, i, end, flavor, out),
        Mode::Markdown => markdown(s, i, end, out),
        Mode::Diff => diff(s, i, end, out),
    }
}

// --- Piezas ---
// Todo corte cae en un carácter ASCII o al final de una palabra, y lo que no es
// ASCII cuenta como parte de una palabra: así nunca se parte una letra.

fn word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80
}

fn at(s: &[u8], i: usize, end: usize, what: &str) -> bool {
    i <= end && s[i..end].starts_with(what.as_bytes())
}

/// Posición de `what` desde `i`, o el final.
fn find(s: &[u8], i: usize, end: usize, what: &str) -> usize {
    let what = what.as_bytes();
    (i..end).find(|&j| s[j..end].starts_with(what)).unwrap_or(end)
}

fn after(s: &[u8], i: usize, end: usize, what: &str) -> usize {
    (find(s, i, end, what) + what.len()).min(end)
}

fn line_end(s: &[u8], i: usize, end: usize) -> usize {
    s[i..end].iter().position(|c| *c == b'\n').map_or(end, |p| i + p)
}

fn run(s: &[u8], mut i: usize, end: usize, ok: impl Fn(u8) -> bool) -> usize {
    while i < end && ok(s[i]) {
        i += 1;
    }
    i
}

/// Final de un texto entre comillas que empieza en `i`.
fn quoted(s: &[u8], i: usize, end: usize, multi: bool) -> usize {
    let quote = s[i];
    let mut j = i + 1;
    while j < end {
        match s[j] {
            b'\\' => j += 1,
            b'\n' if !multi => return j,
            c if c == quote => return j + 1,
            _ => {},
        }
        j += 1;
    }
    end
}

/// Final del bloque `{…}` que empieza en `i`.
fn braces(s: &[u8], i: usize, end: usize) -> usize {
    let mut depth = 0;
    for (j, c) in s.iter().enumerate().take(end).skip(i) {
        match c {
            b'{' => depth += 1,
            b'}' if depth == 1 => return j + 1,
            b'}' => depth -= 1,
            _ => {},
        }
    }
    end
}

// --- Lenguajes de programación ---

#[derive(PartialEq)]
struct Spec {
    line: &'static [&'static str],
    block: Option<(&'static str, &'static str)>,
    quotes: &'static str,
    /// Textos de varias líneas con cualquier comilla.
    multi: bool,
    /// `"""` abre un texto largo.
    triple: bool,
    words: &'static str,
    /// Las palabras clave valen en mayúsculas o minúsculas.
    fold: bool,
    /// Lo que empieza en mayúscula es un tipo.
    types: bool,
    /// `$nombre` es una variable.
    vars: bool,
    /// Expresiones regulares y etiquetas dentro del código.
    js: bool,
    /// `'a` es un tiempo de vida, no un texto.
    life: bool,
    /// Un texto seguido de `:` es una clave.
    keys: bool,
}

const C_LIKE: Spec = Spec {
    line: &["//"],
    block: Some(("/*", "*/")),
    quotes: "\"'",
    multi: false,
    triple: false,
    words: "",
    fold: false,
    types: true,
    vars: false,
    js: false,
    life: false,
    keys: false,
};
const HASH: Spec = Spec { line: &["#"], block: None, ..C_LIKE };

static JS: Spec = Spec {
    quotes: "\"'`",
    js: true,
    words: "abstract any as async await boolean break case catch class const continue debugger declare default delete do else enum export extends false finally for from function get if implements import in infer instanceof interface is keyof let namespace never new null number object of private protected public readonly return satisfies set static string super switch this throw true try type typeof undefined unknown var void while with yield",
    ..C_LIKE
};
static JSON: Spec = Spec { keys: true, types: false, words: "true false null", ..C_LIKE };
static SQL: Spec = Spec {
    line: &["--"],
    multi: true,
    fold: true,
    types: false,
    words: "add all alter and as asc autoincrement begin between bigint blob boolean by cascade case char check column commit conflict constraint create cross current_timestamp database date datetime decimal default delete desc distinct do drop else end exists explain false float foreign from full function group having if ilike in index inner insert int integer into is join json jsonb key left like limit not null numeric offset on or order outer primary real references replace returning right rollback select serial set table text then timestamp timestamptz to transaction trigger true truncate union unique update using uuid values varchar view when where with",
    ..C_LIKE
};
static SHELL: Spec = Spec {
    quotes: "\"'`",
    multi: true,
    types: false,
    vars: true,
    words: "alias autoload break case cd continue do done echo elif else esac eval exec exit export fi for function if in local printf read readonly return select set shift source then trap typeset unset until while",
    ..HASH
};
static DOCKER: Spec = Spec {
    types: false,
    vars: true,
    words: "FROM AS RUN CMD LABEL EXPOSE ENV ADD COPY ENTRYPOINT VOLUME USER WORKDIR ARG ONBUILD STOPSIGNAL HEALTHCHECK SHELL ifeq ifneq ifdef ifndef else endif include define endef export",
    ..HASH
};
static PYTHON: Spec = Spec {
    triple: true,
    words: "False None True and as assert async await break case class continue def del elif else except finally for from global if import in is lambda match nonlocal not or pass raise return self try while with yield",
    ..HASH
};
static RUBY: Spec = Spec {
    words: "alias and begin break case class def defined do else elsif end ensure false for if in module next nil not or redo require require_relative rescue retry return self super then true undef unless until when while yield",
    ..HASH
};
static RUST: Spec = Spec {
    life: true,
    multi: true,
    words: "as async await bool break char const continue crate dyn else enum extern f32 f64 false fn for i8 i16 i32 i64 i128 if impl in isize let loop match mod move mut pub ref return self Self static str struct super trait true type u8 u16 u32 u64 u128 union unsafe use usize where while",
    ..C_LIKE
};
static GO: Spec = Spec {
    quotes: "\"'`",
    words: "any bool break byte case chan const continue default defer else error fallthrough false float32 float64 for func go goto if import int int32 int64 interface map nil package range return rune select string struct switch true type uint uint8 uint32 uint64 var",
    ..C_LIKE
};
static SWIFT: Spec = Spec {
    quotes: "\"",
    triple: true,
    words: "actor as associatedtype async await break case catch class continue default defer deinit do else enum extension fallthrough false fileprivate final for func guard if import in init inout internal is lazy let mutating nil open override private protocol public repeat required return self Self some static struct subscript super switch throw throws true try typealias var weak where while",
    ..C_LIKE
};
static JAVA: Spec = Spec {
    triple: true,
    words: "abstract assert boolean break byte case catch char class const continue def default do double else enum extends false final finally float for if implements import instanceof int interface long native new null package private protected public record return short static super switch synchronized this throw throws transient true try var void volatile while",
    ..C_LIKE
};
static KOTLIN: Spec = Spec {
    triple: true,
    words: "abstract as break by class companion const constructor continue data do else enum false final finally for fun if import in init inline interface internal is it lateinit null object open override package private protected public return sealed super suspend this throw true try typealias val var when where while",
    ..C_LIKE
};
static CSHARP: Spec = Spec {
    words: "abstract as async await base bool break byte case catch char class const continue decimal default delegate do double else enum event false finally float for foreach get if in int interface internal is lock long namespace new null object out override params private protected public readonly record ref return sealed set static string struct switch this throw true try typeof uint using var virtual void where while yield",
    ..C_LIKE
};
static CPP: Spec = Spec {
    words: "auto bool break case catch char class const constexpr continue default delete do double else enum explicit extern false final float for friend id if inline int long mutable namespace new nil noexcept nullptr operator override private protected public return self short signed sizeof static static_cast struct super switch template this throw true try typedef typename union unsigned using virtual void volatile while define elif endif ifdef ifndef import include pragma undef interface implementation property end",
    ..C_LIKE
};
static DART: Spec = Spec {
    triple: true,
    words: "abstract as assert async await bool break case catch class const continue default do double dynamic else enum extends extension factory false final finally for get if implements import in int is late library mixin new null on override part required return set static String super switch this throw true try typedef var void while with yield",
    ..C_LIKE
};
static LUA: Spec = Spec {
    line: &["--"],
    block: Some(("--[[", "]]")),
    types: false,
    words: "and break do else elseif end false for function goto if in local nil not or repeat return then true until while",
    ..C_LIKE
};
static PHP: Spec = Spec {
    line: &["//", "#"],
    multi: true,
    vars: true,
    words: "abstract and array as break callable case catch class clone const continue declare default do echo else elseif empty enum extends false final finally fn for foreach function global if implements include include_once instanceof insteadof interface isset list match namespace new null or print private protected public readonly require require_once return self static string switch this throw trait true try unset use var void while yield int bool float",
    ..C_LIKE
};
static VALUES: Spec =
    Spec { types: false, vars: true, fold: true, words: "true false null yes no on off", ..HASH };

fn code(s: &[u8], from: usize, end: usize, spec: &Spec, out: &mut Out) {
    let mut i = from;
    // Último carácter que no es espacio, y si fue una palabra clave.
    let (mut prev, mut keyword) = (0u8, false);
    while i < end {
        let c = s[i];
        let next = if i + 1 < end { s[i + 1] } else { 0 };
        let near = if i > from { s[i - 1] } else { b' ' };
        if c.is_ascii_whitespace() {
            i += 1;
            out.to(i, Kind::Text);
            continue;
        }
        if let Some((open, close)) = spec.block.filter(|b| at(s, i, end, b.0)) {
            i = after(s, i + open.len(), end, close);
            out.to(i, Kind::Comment);
            continue;
        }
        // `#` en medio de una palabra no es comentario: `$#`, `a#b`.
        if spec.line.iter().any(|l| at(s, i, end, l)) && (c != b'#' || near.is_ascii_whitespace()) {
            i = line_end(s, i, end);
            out.to(i, Kind::Comment);
            continue;
        }
        if spec.quotes.as_bytes().contains(&c) {
            // La comilla de «don't» dentro de un texto suelto.
            let apostrophe = c == b'\'' && word(near) && word(next) && !keyword;
            let life = spec.life && c == b'\'' && next < 0x80 && word(next) && s.get(i + 2) != Some(&b'\'');
            if apostrophe || life {
                let stop = run(s, i + 1, end, word);
                out.to(stop, if life { Kind::Type } else { Kind::Text });
                i = stop;
            } else {
                let long = spec.triple && s[i..end].starts_with(&[c; 3]);
                i = if long {
                    after(s, i + 3, end, std::str::from_utf8(&[c; 3]).unwrap_or("\"\"\""))
                } else {
                    quoted(s, i, end, c == b'`' || (spec.multi && !(spec.life && c == b'\'')))
                };
                let key = spec.keys && s.get(run(s, i, end, |c| c == b' ')) == Some(&b':');
                out.to(i, if key { Kind::Attr } else { Kind::Str });
            }
            (prev, keyword) = (c, false);
            continue;
        }
        // En estos dos, lo de antes dice si es una división o una comparación.
        let value = !keyword && (word(prev) || matches!(prev, b')' | b']' | b'}' | b'"' | b'\'' | b'`' | b'$'));
        if spec.js && c == b'/' && !value && next != b'>' && prev != b'<' {
            let stop = regex(s, i, end);
            out.to(stop, if stop > i + 1 { Kind::Str } else { Kind::Text });
            (i, prev, keyword) = (stop, b'"', false);
            continue;
        }
        if spec.js && c == b'<' && (next == b'/' || (next.is_ascii_alphabetic() && !(word(near) || near == b')'))) {
            let name = if next == b'/' { i + 2 } else { i + 1 };
            out.to(name, Kind::Text);
            i = run(s, name, end, |c| word(c) || matches!(c, b'.' | b'-' | b':'));
            out.to(i, Kind::Tag);
            (prev, keyword) = (b'<', false);
            continue;
        }
        if c.is_ascii_digit() {
            i = run(s, i, end, |c| c.is_ascii_alphanumeric() || c == b'_');
            // `1.5` sigue; `1..5` y `1.max()` no.
            if i + 1 < end && s[i] == b'.' && s[i + 1].is_ascii_digit() {
                i = run(s, i + 1, end, |c| c.is_ascii_alphanumeric() || c == b'_');
            }
            out.to(i, Kind::Number);
            (prev, keyword) = (b'0', false);
            continue;
        }
        if word(c) || c == b'$' || c == b'@' {
            let start = i;
            i = run(s, i + 1, end, |c| word(c) || (c == b'$' && !spec.vars));
            let text = &s[start..i];
            keyword = prev != b'.' && is_word(text, spec);
            let mut then = i;
            if spec.js {
                // `data-id=` y `className=` en una etiqueta.
                then = run(s, i, end, |c| word(c) || c == b'-');
            }
            let attr = spec.js && at(s, then, end, "=") && matches!(s.get(then + 1), Some(b'"' | b'{' | b'\''));
            let kind = if attr {
                i = then;
                Kind::Attr
            } else if (c == b'$' && spec.vars && text.len() > 1) || (c == b'@' && text.len() > 1) {
                Kind::Attr
            } else if keyword {
                Kind::Keyword
            } else if at(s, i, end, "(") || at(s, i, end, "!(") {
                Kind::Func
            } else if spec.types && c.is_ascii_uppercase() {
                Kind::Type
            } else {
                Kind::Text
            };
            out.to(i, kind);
            prev = if keyword { b' ' } else { b'a' };
            continue;
        }
        i += 1;
        out.to(i, Kind::Text);
        (prev, keyword) = (c, false);
    }
}

fn is_word(text: &[u8], spec: &Spec) -> bool {
    spec.words.split(' ').any(|w| {
        w.len() == text.len() && if spec.fold { w.as_bytes().eq_ignore_ascii_case(text) } else { w.as_bytes() == text }
    })
}

/// Final de una expresión regular, o solo la barra si no lo es.
fn regex(s: &[u8], i: usize, end: usize) -> usize {
    let mut class = false;
    let mut j = i + 1;
    while j < end {
        match s[j] {
            b'\n' => break,
            b'\\' => j += 1,
            b'[' => class = true,
            b']' => class = false,
            b'/' if !class => return run(s, j + 1, end, |c| c.is_ascii_alphabetic()),
            _ => {},
        }
        j += 1;
    }
    i + 1
}

// --- Etiquetas: HTML, Astro, Svelte, Vue, PHP, XML ---

fn markup(s: &[u8], mut i: usize, end: usize, flavor: Flavor, out: &mut Out) {
    let curly = matches!(flavor, Flavor::Astro | Flavor::Svelte);
    if flavor == Flavor::Astro && at(s, i, end, "---") {
        let close = find(s, i + 3, end, "\n---");
        out.to(i + 3, Kind::Comment);
        code(s, i + 3, close, &JS, out);
        i = (close + 4).min(end);
        out.to(i, Kind::Comment);
    }
    while i < end {
        let next = if i + 1 < end { s[i + 1] } else { 0 };
        if at(s, i, end, "<!--") {
            i = after(s, i + 4, end, "-->");
            out.to(i, Kind::Comment);
        } else if flavor == Flavor::Php && at(s, i, end, "<?") {
            let open = if at(s, i, end, "<?php") { i + 5 } else { (i + 3).min(end) };
            let open = if at(s, i, end, "<?=") || at(s, i, end, "<?php") { open } else { i + 2 };
            let close = find(s, open, end, "?>");
            out.to(open, Kind::Tag);
            code(s, open, close, &PHP, out);
            i = (close + 2).min(end);
            out.to(i, Kind::Tag);
        } else if s[i] == b'<' && (next.is_ascii_alphabetic() || matches!(next, b'/' | b'!' | b'?')) {
            i = tag(s, i, end, curly, out);
        } else if (curly && s[i] == b'{') || (flavor == Flavor::Vue && at(s, i, end, "{{")) {
            let close = braces(s, i, end);
            code(s, i, close, &JS, out);
            i = close;
        } else {
            i = run(s, i + 1, end, |c| c != b'<' && c != b'{');
            out.to(i, Kind::Text);
        }
    }
}

/// Una etiqueta y, si es `script` o `style`, también lo que lleva dentro.
fn tag(s: &[u8], from: usize, end: usize, curly: bool, out: &mut Out) -> usize {
    let closing = s[from + 1] == b'/';
    let mut i = if s[from + 1].is_ascii_alphabetic() { from + 1 } else { from + 2 };
    out.to(i, Kind::Text);
    let start = i;
    i = run(s, i, end, |c| word(c) || matches!(c, b'-' | b':' | b'.'));
    out.to(i, Kind::Tag);
    let name = &s[start..i];
    while i < end {
        match s[i] {
            b'>' => {
                let alone = s[i - 1] == b'/';
                i += 1;
                out.to(i, Kind::Text);
                let inside = [("script", "</script"), ("style", "</style")].into_iter().find(|t| t.0.as_bytes() == name);
                if let Some((which, close)) = inside.filter(|_| !closing && !alone) {
                    let stop = find(s, i, end, close);
                    if which == "style" { css(s, i, stop, out) } else { code(s, i, stop, &JS, out) }
                    i = stop;
                }
                return i;
            },
            // Una etiqueta sin cerrar, a medio escribir.
            b'<' => return i,
            b'"' | b'\'' | b'`' => {
                i = after(s, i + 1, end, match s[i] { b'"' => "\"", b'`' => "`", _ => "'" });
                out.to(i, Kind::Str);
            },
            b'{' if curly => {
                let close = braces(s, i, end);
                code(s, i, close, &JS, out);
                i = close;
            },
            c if word(c) || matches!(c, b'@' | b':' | b'#') => {
                i = run(s, i + 1, end, |c| word(c) || matches!(c, b'-' | b':' | b'.' | b'@'));
                out.to(i, Kind::Attr);
            },
            _ => {
                i += 1;
                out.to(i, Kind::Text);
            },
        }
    }
    end
}

// --- CSS y parecidos ---

fn css(s: &[u8], from: usize, end: usize, out: &mut Out) {
    let mut i = from;
    // Dentro de una declaración: antes de los dos puntos va la propiedad.
    let (mut property, mut value) = (false, false);
    let mut fresh = true;
    while i < end {
        let c = s[i];
        if c.is_ascii_whitespace() {
            i += 1;
            out.to(i, Kind::Text);
            continue;
        }
        if at(s, i, end, "/*") {
            i = after(s, i + 2, end, "*/");
            out.to(i, Kind::Comment);
            continue;
        }
        if at(s, i, end, "//") && (i == from || s[i - 1].is_ascii_whitespace()) {
            i = line_end(s, i, end);
            out.to(i, Kind::Comment);
            continue;
        }
        if fresh {
            // Si antes de `;` o `}` hay una llave, es un selector.
            let stop = run(s, i, end, |c| !matches!(c, b';' | b'{' | b'}'));
            property = s[i..stop].contains(&b':') && (stop == end || s[stop] != b'{');
            (value, fresh) = (false, false);
        }
        let start = i;
        match c {
            b'"' | b'\'' => {
                i = quoted(s, i, end, false);
                out.to(i, Kind::Str);
            },
            b';' | b'{' | b'}' => {
                i += 1;
                out.to(i, Kind::Text);
                fresh = true;
            },
            b':' if property => {
                i += 1;
                out.to(i, Kind::Text);
                value = true;
            },
            b'@' => {
                i = run(s, i + 1, end, |c| word(c) || c == b'-');
                out.to(i, Kind::Keyword);
            },
            b'#' if property => {
                i = run(s, i + 1, end, word);
                out.to(i, Kind::Number);
            },
            b'.' | b'#' if !property && i + 1 < end && (word(s[i + 1]) || s[i + 1] == b'-') => {
                i = run(s, i + 1, end, |c| word(c) || c == b'-');
                out.to(i, Kind::Type);
            },
            _ if c.is_ascii_digit() || (c == b'.' && s.get(i + 1).is_some_and(u8::is_ascii_digit)) => {
                i = run(s, i + 1, end, |c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'%'));
                out.to(i, Kind::Number);
            },
            _ if word(c) || matches!(c, b'-' | b'$') => {
                i = run(s, i + 1, end, |c| word(c) || c == b'-');
                let kind = if property && !value || s[start..i].starts_with(b"--") || c == b'$' {
                    Kind::Attr
                } else if at(s, i, end, "(") {
                    Kind::Func
                } else if !property {
                    Kind::Tag
                } else {
                    Kind::Text
                };
                out.to(i, kind);
            },
            _ => {
                i += 1;
                out.to(i, Kind::Text);
            },
        }
    }
}

// --- Configuración, por líneas ---

fn config(s: &[u8], mut i: usize, end: usize, flavor: Flavor, out: &mut Out) {
    while i < end {
        let stop = line_end(s, i, end);
        i = run(s, i, stop, |c| c == b' ' || c == b'\t');
        while flavor == Flavor::Yaml && at(s, i, stop, "- ") {
            i = run(s, i + 1, stop, |c| c == b' ');
        }
        out.to(i, Kind::Text);
        let comment = i < stop && (s[i] == b'#' || (s[i] == b';' && flavor == Flavor::Ini));
        if comment {
            out.to(stop, Kind::Comment);
        } else if flavor == Flavor::Ini && i < stop && s[i] == b'[' {
            let close = after(s, i, stop, "]");
            out.to(run(s, close, stop, |c| c == b']'), Kind::Tag);
        } else {
            let split = (i..stop).find(|&j| match flavor {
                Flavor::Yaml => s[j] == b':' && (j + 1 == stop || s[j + 1] == b' '),
                _ => s[j] == b'=',
            });
            if let Some(split) = split.filter(|&j| !s[i..j].contains(&b'#') && s[i] != b'{') {
                out.to(split, Kind::Attr);
                i = split + 1;
                out.to(i, Kind::Text);
            }
        }
        if !comment {
            let done = out.0.last().map_or(0, |l| l.0).max(i).min(stop);
            code(s, done, stop, &VALUES, out);
        }
        i = (stop + 1).min(end);
        out.to(i, Kind::Text);
    }
}

fn markdown(s: &[u8], mut i: usize, end: usize, out: &mut Out) {
    if at(s, i, end, "---\n") {
        let close = find(s, i + 3, end, "\n---");
        out.to(i + 3, Kind::Comment);
        config(s, i + 3, close, Flavor::Yaml, out);
        i = (close + 4).min(end);
        out.to(i, Kind::Comment);
    }
    while i < end {
        let stop = line_end(s, i, end);
        let start = run(s, i, stop, |c| c == b' ' || c == b'\t');
        out.to(start, Kind::Text);
        if at(s, start, stop, "```") {
            out.to(stop, Kind::Comment);
            let name = std::str::from_utf8(&s[start + 3..stop]).unwrap_or("");
            let name = name.trim().split([' ', '{', ':']).next().unwrap_or("").to_lowercase();
            let close = find(s, stop, end, "\n```");
            let inner = LANGUAGES.iter().find(|l| l.key == name || l.files.split(' ').any(|f| f == name));
            lex(s, stop, close, inner.map_or(Mode::Plain, |l| l.mode), out);
            i = (close + 1).min(end);
            out.to(i, Kind::Text);
            let last = line_end(s, i, end);
            out.to(last, Kind::Comment);
            i = (last + 1).min(end);
            out.to(i, Kind::Text);
            continue;
        }
        let hashes = run(s, start, stop, |c| c == b'#');
        if hashes > start && at(s, hashes, stop, " ") {
            out.to(stop, Kind::Func);
        } else if at(s, start, stop, ">") {
            out.to(stop, Kind::Comment);
        } else {
            let digits = run(s, start, stop, |c| c.is_ascii_digit());
            let bullet = ["- ", "* ", "+ "].iter().any(|b| at(s, start, stop, b));
            let mark = if bullet {
                start + 1
            } else if digits > start && at(s, digits, stop, ". ") {
                digits + 1
            } else {
                start
            };
            out.to(mark, Kind::Keyword);
            inline(s, mark, stop, out);
        }
        i = (stop + 1).min(end);
        out.to(i, Kind::Text);
    }
}

/// Código, negrita y enlaces dentro de una línea de Markdown.
fn inline(s: &[u8], mut i: usize, end: usize, out: &mut Out) {
    while i < end {
        let pair = |open: &str, close: &str| {
            let from = i + open.len();
            (at(s, i, end, open) && from < end).then(|| find(s, from, end, close)).filter(|j| *j < end && *j > from).map(|j| j + close.len())
        };
        if let Some(stop) = pair("`", "`") {
            out.to(stop, Kind::Str);
            i = stop;
        } else if let Some(stop) = pair("**", "**") {
            out.to(stop, Kind::Type);
            i = stop;
        } else if let Some(stop) = pair("[", "](") {
            out.to(stop - 1, Kind::Attr);
            i = after(s, stop, end, ")");
            out.to(i, Kind::Comment);
        } else {
            i = run(s, i + 1, end, |c| !matches!(c, b'`' | b'*' | b'['));
            out.to(i, Kind::Text);
        }
    }
}

fn diff(s: &[u8], mut i: usize, end: usize, out: &mut Out) {
    while i < end {
        let stop = line_end(s, i, end);
        let kind = match s[i] {
            _ if at(s, i, stop, "+++") || at(s, i, stop, "---") => Kind::Comment,
            b'+' => Kind::Str,
            b'-' => Kind::Tag,
            b'@' => Kind::Func,
            b' ' | b'\n' => Kind::Text,
            _ => Kind::Comment,
        };
        out.to(stop, kind);
        i = (stop + 1).min(end);
        out.to(i, Kind::Text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Trozos que no son texto normal.
    fn marked(key: &str, text: &str) -> Vec<(String, Kind)> {
        let mut start = 0;
        let mut found = vec![];
        for (end, kind) in spans(text, by_key(key).unwrap()) {
            if kind != Kind::Text {
                found.push((text[start..end].trim().to_owned(), kind));
            }
            start = end;
        }
        found
    }

    fn check(key: &str, text: &str, expected: &[(&str, Kind)]) {
        let expected: Vec<_> = expected.iter().map(|(t, k)| (t.to_string(), *k)).collect();
        assert_eq!(marked(key, text), expected, "{key}: {text}");
    }

    #[test]
    fn colors_code() {
        use Kind::*;
        check("javascript", "const año = f('a\\'b') // x", &[("const", Keyword), ("f", Func), ("'a\\'b'", Str), ("// x", Comment)]);
        check("javascript", "x = a / b; y = /['\"]/g.test(z)", &[("/['\"]/g", Str), ("test", Func)]);
        check("typescript", "return <Foo id=\"a\">don't</Foo>", &[("return", Keyword), ("Foo", Tag), ("id", Attr), ("\"a\"", Str), ("Foo", Tag)]);
        check("typescript", "Array<string>", &[("Array", Type), ("string", Keyword)]);
        check("json", "{\"a\": \"b\", \"n\": 1.5}", &[("\"a\"", Attr), ("\"b\"", Str), ("\"n\"", Attr), ("1.5", Number)]);
        check("rust", "fn f<'a>(c: char) { 'x'; 1..2 }", &[("fn", Keyword), ("f", Text), ("'a", Type), ("char", Keyword), ("'x'", Str), ("1", Number), ("2", Number)].into_iter().filter(|x| x.1 != Text).collect::<Vec<_>>());
        check("python", "\"\"\"a\nb\"\"\" # c", &[("\"\"\"a\nb\"\"\"", Str), ("# c", Comment)]);
        check("shell", "echo $HOME a#b # c", &[("echo", Keyword), ("$HOME", Attr), ("# c", Comment)]);
        check("sql", "select * FROM t -- c", &[("select", Keyword), ("FROM", Keyword), ("-- c", Comment)]);
    }

    #[test]
    fn colors_markup_and_the_rest() {
        use Kind::*;
        check("astro", "---\nconst a = 1\n---\n<p class=\"x\">{a}</p>", &[("---", Comment), ("const", Keyword), ("1", Number), ("---", Comment), ("p", Tag), ("class", Attr), ("\"x\"", Str), ("p", Tag)]);
        check("html", "<style>.a { color: #fff }</style>", &[("style", Tag), (".a", Type), ("color", Attr), ("#fff", Number), ("style", Tag)]);
        check("php", "<b><?php echo $a; ?></b>", &[("b", Tag), ("<?php", Tag), ("echo", Keyword), ("$a", Attr), ("?>", Tag), ("b", Tag)]);
        check("css", "@media (x) { a:hover { top: 1.5rem } }", &[("@media", Keyword), ("x", Tag), ("a", Tag), ("hover", Tag), ("top", Attr), ("1.5rem", Number)]);
        check("yaml", "a: true # c\n- b: 'x'", &[("a", Attr), ("true", Keyword), ("# c", Comment), ("b", Attr), ("'x'", Str)]);
        check("toml", "[a.b]\nc = 1", &[("[a.b]", Tag), ("c", Attr), ("1", Number)]);
        check("markdown", "# T\n- `a`\n```js\nlet x\n```\nfin", &[("# T", Func), ("-", Keyword), ("`a`", Str), ("```js", Comment), ("let", Keyword), ("```", Comment)]);
        check("diff", "+a\n-b\n c", &[("+a", Str), ("-b", Tag)]);
    }

    #[test]
    fn detects_the_language() {
        let of = |name: &str, text: &str| detect(Path::new(name), text).key;
        assert_eq!((of("/a/b.astro", ""), of("x.TSX", ""), of(".env.pruebas", "")), ("astro", "typescript", "ini"));
        assert_eq!((of("Dockerfile", ""), of("run", "#!/bin/zsh\n"), of("run", "hola")), ("dockerfile", "shell", "text"));
    }

    /// Con cualquier texto, incluso cortado a la mitad, los tramos lo cubren
    /// entero, avanzan y no parten letras.
    #[test]
    fn never_breaks_the_text() {
        let sample = "---\nñ = `é${a}` /* ü */ 'ó\\é' \"\"\"á\"\"\" <a b='í' {c}>dón't</a> <?php $ñ ?> <!-- é --> {{ x }}\n---\n[s]\nk: \"v\" # c\n```js\n/[/]é/g\n```\n**ñ** [é](ú) `ó` @é #ff .5 \\";
        for lang in &LANGUAGES {
            for (cut, _) in sample.char_indices() {
                for text in [&sample[..cut], &sample[cut..]] {
                    let spans = spans(text, lang);
                    let mut last = 0;
                    for (end, _) in &spans {
                        assert!(*end > last && text.is_char_boundary(*end), "{} {text:?} {end}", lang.key);
                        last = *end;
                    }
                    assert_eq!(last, text.len(), "{} {text:?}", lang.key);
                }
            }
        }
    }

    /// Con `--ignored --nocapture`: cuánto tarda un archivo grande.
    #[test]
    #[ignore = "mide tiempos"]
    fn speed() {
        let ctx = eframe::egui::Context::default();
        theme::install(&ctx);
        for (key, line) in [("typescript", "const a = { b: 'c', d: f(1) } // e\n"), ("json", "\"a\": [1, 2, \"b\"],\n"), ("json", "\"a\":[1,2,\"b\"],"), ("markdown", "[a [b *c `d\n"), ("css", ".a{b:c}"), ("svelte", "{a-b-c ")] {
            let text = line.repeat(390_000 / line.len());
            let t = std::time::Instant::now();
            let n = spans(&text, by_key(key).unwrap()).len();
            let lexed = t.elapsed();
            let mut times = vec![];
            for lang in [plain(), by_key(key).unwrap()] {
                let _ = ctx.run_ui(Default::default(), |ui| {
                    let t = std::time::Instant::now();
                    let job = paint(&text, lang, theme::mono(13.0, false, false), f32::INFINITY);
                    ui.fonts_mut(|f| f.layout_job(job));
                    times.push(t.elapsed());
                });
            }
            println!("{key} {line:?} tramos {n} análisis {lexed:?} sin/con color {times:?}");
        }
    }
}
