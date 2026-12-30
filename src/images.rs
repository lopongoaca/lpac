//! Imágenes en la consola, con el protocolo gráfico de Kitty. Solo la parte que
//! usa Claude Code: la imagen llega aparte y unas celdas especiales, escritas
//! como texto, dicen qué pedazo va en cada lugar.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{OnResize, WindowSize};
use alacritty_terminal::term::cell::Cell;
use alacritty_terminal::tty::{ChildEvent, EventedPty, EventedReadWrite};
use alacritty_terminal::vte::ansi::Color;
use base64::Engine;
use eframe::egui::{self, Color32, ColorImage, Context, Id, Modal, Rect, Sense, TextureHandle, TextureOptions, Vec2, vec2};

/// La celda que muestra un pedazo de imagen.
pub const PLACEHOLDER: char = '\u{10eeee}';
/// Más que esto en una sola imagen se descarta.
const MAX_DATA: usize = 48 << 20;
const MAX_SIDE: u32 = 8192;
/// Píxeles que guarda cada consola; al pasarse salen las más viejas.
const MAX_PIXELS: usize = 40 << 20;
/// Claude reduce cada imagen a las celdas que ocupa. Se le dice que son de este
/// alto, varias veces el real, para que al ampliarla se vea bien.
const CELL_HEIGHT: u32 = 136;

pub struct Image {
    pub texture: TextureHandle,
    /// En píxeles.
    pub size: Vec2,
}

struct Stored {
    id: u32,
    image: Arc<Image>,
    /// Columnas y filas que ocupa, según cada colocación.
    grids: HashMap<u32, (u32, u32)>,
}

/// Las imágenes de una consola, de la más vieja a la más nueva.
#[derive(Default)]
pub struct Images(Mutex<Vec<Stored>>);

/// El pedazo que muestra una celda.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tile {
    id: u32,
    placement: u32,
    pub row: u32,
    pub col: u32,
}

impl Tile {
    /// `left` es la celda anterior: lo que no se diga sigue desde ella.
    pub fn of(cell: &Cell, left: Option<Tile>) -> Option<Tile> {
        if cell.c != PLACEHOLDER {
            return None;
        }
        let number = |color: Option<Color>| match color {
            Some(Color::Spec(c)) => u32::from_be_bytes([0, c.r, c.g, c.b]),
            Some(Color::Indexed(i)) => i.into(),
            _ => 0,
        };
        let marks = cell.zerowidth().unwrap_or_default();
        let mark = |i: usize| marks.get(i).and_then(|c| DIACRITICS.binary_search(&(*c as u32)).ok()).map(|n| n as u32);
        let (low, placement) = (number(Some(cell.fg)), number(cell.underline_color()));
        let left = left.filter(|l| l.id & 0xff_ffff == low && l.placement == placement);
        let row = mark(0).or(left.map(|l| l.row)).unwrap_or(0);
        let left = left.filter(|l| l.row == row);
        let col = mark(1).or(left.map(|l| l.col + 1)).unwrap_or(0);
        let high = mark(2).or(left.map(|l| l.id >> 24)).unwrap_or(0);
        Some(Tile { id: low | high << 24, placement, row, col })
    }

    /// Si son de la misma imagen.
    pub fn same(&self, other: &Tile) -> bool {
        (self.id, self.placement) == (other.id, other.placement)
    }
}

impl Images {
    /// La imagen de ese pedazo, y cuántas columnas y filas ocupa completa.
    pub fn get(&self, tile: Tile) -> Option<(Arc<Image>, (u32, u32))> {
        let all = self.0.lock().unwrap();
        let s = all.iter().find(|s| s.id == tile.id)?;
        let grid = s.grids.get(&tile.placement).or(s.grids.values().next())?;
        Some((s.image.clone(), *grid))
    }

    fn store(&self, id: u32, image: Image) {
        let mut all = self.0.lock().unwrap();
        all.retain(|s| s.id != id);
        all.push(Stored { id, image: Arc::new(image), grids: HashMap::new() });
        let pixels = |s: &Stored| (s.image.size.x * s.image.size.y) as usize;
        let mut total: usize = all.iter().map(pixels).sum();
        while total > MAX_PIXELS && all.len() > 1 {
            total -= pixels(&all.remove(0));
        }
    }

    fn place(&self, id: u32, placement: u32, grid: (u32, u32)) -> bool {
        let mut all = self.0.lock().unwrap();
        let Some(s) = all.iter_mut().find(|s| s.id == id) else { return false };
        s.grids.insert(placement, grid);
        true
    }
}

/// Dónde se ve la imagen dentro de su espacio: entera y centrada.
pub fn fit(size: Vec2, space: Rect) -> Rect {
    let scale = (space.width() / size.x).min(space.height() / size.y);
    Rect::from_center_size(space.center(), size * scale)
}

/// La imagen en grande, sobre toda la ventana. `false` al cerrarla.
pub fn show(ctx: &Context, image: &Image) -> bool {
    let screen = ctx.content_rect().size();
    let room = (screen - vec2(64.0, 64.0)).max(vec2(80.0, 80.0));
    let scale = (room.x / image.size.x).min(room.y / image.size.y).min(1.0);
    let modal = Modal::new(Id::new("image")).frame(egui::Frame::NONE).backdrop_color(Color32::from_black_alpha(200)).show(ctx, |ui| {
        let (rect, response) = ui.allocate_exact_size(image.size * scale, Sense::click());
        ui.painter().image(image.texture.id(), rect, Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);
        response.on_hover_cursor(egui::CursorIcon::ZoomOut).clicked()
    });
    !modal.inner && !modal.should_close()
}

/// Lee la salida del programa y aparta lo que el emulador no entiende.
pub struct Filter {
    images: Arc<Images>,
    ctx: Context,
    reply: Box<dyn Fn(String) + Send>,
    /// Ancho y alto de una celda.
    cell: Box<dyn Fn() -> (u16, u16) + Send>,
    /// Comienzo de una secuencia que aún no se sabe cuál es.
    held: Vec<u8>,
    /// Orden de imagen a medio llegar.
    order: Option<Vec<u8>>,
    /// Imagen que llega en varias órdenes: la primera, y sus datos.
    upload: Option<(Order, Vec<u8>)>,
}

const ORDER: &[u8] = b"\x1b_G";
const VERSION: [&[u8]; 2] = [b"\x1b[>0q", b"\x1b[>q"];
const CELL: &[u8] = b"\x1b[16t";

impl Filter {
    pub fn new(
        images: Arc<Images>,
        ctx: Context,
        reply: impl Fn(String) + Send + 'static,
        cell: impl Fn() -> (u16, u16) + Send + 'static,
    ) -> Self {
        let (reply, cell) = (Box::new(reply), Box::new(cell));
        Self { images, ctx, reply, cell, held: vec![], order: None, upload: None }
    }

    /// Pasa a `out` lo que es para el emulador.
    fn feed(&mut self, input: &[u8], out: &mut Vec<u8>) {
        let joined;
        let mut rest = input;
        if !self.held.is_empty() {
            self.held.extend_from_slice(input);
            joined = std::mem::take(&mut self.held);
            rest = &joined;
        }
        while !rest.is_empty() {
            let esc = rest.iter().position(|b| *b == 0x1b);
            if let Some(order) = &mut self.order {
                let end = esc.unwrap_or(rest.len());
                if order.len() <= MAX_DATA {
                    order.extend_from_slice(&rest[..end]);
                }
                rest = &rest[end..];
                if rest.len() == 1 {
                    self.held = rest.to_vec();
                    return;
                }
                if !rest.is_empty() {
                    let order = self.order.take().unwrap_or_default();
                    // Sin su cierre, quedó cortada.
                    if rest[1] == b'\\' {
                        rest = &rest[2..];
                        if order.len() <= MAX_DATA {
                            self.run(&order);
                        }
                    }
                }
                continue;
            }
            let Some(esc) = esc else { return out.extend_from_slice(rest) };
            out.extend_from_slice(&rest[..esc]);
            rest = &rest[esc..];
            if rest.starts_with(ORDER) {
                self.order = Some(vec![]);
                rest = &rest[ORDER.len()..];
                continue;
            }
            if let Some(q) = VERSION.iter().find(|q| rest.starts_with(q)) {
                // Claude solo manda imágenes a las terminales que conoce por nombre.
                (self.reply)(format!("\x1bP>|ghostty (lpac {})\x1b\\", env!("CARGO_PKG_VERSION")));
                rest = &rest[q.len()..];
                continue;
            }
            if rest.starts_with(CELL) {
                let (w, h) = (self.cell)();
                let width = (CELL_HEIGHT * u32::from(w) + u32::from(h) / 2) / u32::from(h).max(1);
                (self.reply)(format!("\x1b[6;{CELL_HEIGHT};{}t", width.max(1)));
                rest = &rest[CELL.len()..];
                continue;
            }
            if [ORDER, VERSION[0], VERSION[1], CELL].iter().any(|q| q.starts_with(rest)) {
                self.held = rest.to_vec();
                return;
            }
            out.push(0x1b);
            rest = &rest[1..];
        }
    }

    fn run(&mut self, text: &[u8]) {
        let cut = text.iter().position(|b| *b == b';').unwrap_or(text.len());
        let order = Order::parse(&text[..cut]);
        let data = text.get(cut + 1..).unwrap_or_default();
        if let Some((_, all)) = &mut self.upload {
            all.extend_from_slice(data);
            if all.len() > MAX_DATA {
                self.upload = None;
            } else if !order.more {
                let (first, all) = self.upload.take().unwrap();
                self.finish(&first, &all);
            }
            return;
        }
        match order.action {
            b'q' | b't' | b'T' if order.more => self.upload = Some((order, data.to_vec())),
            b'q' | b't' | b'T' => self.finish(&order, data),
            b'p' => {
                let result = if !order.cells {
                    Err("ENOTSUP:only unicode placeholders")
                } else if self.images.place(order.id, order.placement, order.grid) {
                    Ok(())
                } else {
                    Err("ENOENT:no such image")
                };
                self.answer(&order, result);
            },
            b'd' => {
                let mut all = self.images.0.lock().unwrap();
                match order.delete {
                    b'I' => all.retain(|s| s.id != order.id),
                    b'A' => all.clear(),
                    _ => {},
                }
            },
            _ => {},
        }
    }

    fn finish(&self, order: &Order, data: &[u8]) {
        let result = if order.action == b'T' && !order.cells {
            Err("ENOTSUP:only unicode placeholders")
        } else {
            decode(order, data)
        };
        let result = result.map(|image| {
            if order.action == b'q' {
                return;
            }
            let size = vec2(image.width() as f32, image.height() as f32);
            let options = TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..TextureOptions::LINEAR };
            let texture = self.ctx.load_texture("consola", image, options);
            self.images.store(order.id, Image { texture, size });
            if order.action == b'T' {
                self.images.place(order.id, order.placement, order.grid);
            }
        });
        self.answer(order, result);
    }

    fn answer(&self, order: &Order, result: Result<(), &str>) {
        if order.id != 0 && order.quiet < if result.is_ok() { 1 } else { 2 } {
            (self.reply)(format!("\x1b_Gi={};{}\x1b\\", order.id, result.err().unwrap_or("OK")));
        }
    }
}

struct Order {
    action: u8,
    delete: u8,
    source: u8,
    format: u32,
    packed: bool,
    more: bool,
    /// Se coloca con celdas especiales, no donde esté el cursor.
    cells: bool,
    quiet: u32,
    id: u32,
    placement: u32,
    pixels: (u32, u32),
    grid: (u32, u32),
}

impl Order {
    fn parse(text: &[u8]) -> Self {
        let text = String::from_utf8_lossy(text);
        let get = |key: &str| text.split(',').find_map(|p| p.strip_prefix(key)?.strip_prefix('='));
        let number = |key: &str| get(key).and_then(|v| v.parse::<u32>().ok());
        let letter = |key: &str, default: u8| get(key).and_then(|v| v.bytes().next()).unwrap_or(default);
        let count = |key: &str| number(key).unwrap_or(1).clamp(1, DIACRITICS.len() as u32);
        Self {
            action: letter("a", b't'),
            delete: letter("d", b'a'),
            source: letter("t", b'd'),
            format: number("f").unwrap_or(32),
            packed: get("o").is_some(),
            more: number("m") == Some(1),
            cells: number("U") == Some(1),
            quiet: number("q").unwrap_or(0),
            id: number("i").unwrap_or(0),
            placement: number("p").unwrap_or(0),
            pixels: (number("s").unwrap_or(0), number("v").unwrap_or(0)),
            grid: (count("c"), count("r")),
        }
    }
}

fn decode(order: &Order, data: &[u8]) -> Result<ColorImage, &'static str> {
    // Nada de abrir archivos porque un programa lo pida.
    if order.source != b'd' || order.packed {
        return Err("ENOTSUP:only direct data");
    }
    let engine = base64::engine::GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        base64::engine::GeneralPurposeConfig::new().with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent),
    );
    let data = engine.decode(data).map_err(|_| "EINVAL:bad base64")?;
    let (w, h) = order.pixels;
    let raw = |bytes: u64| {
        let good = (1..=MAX_SIDE).contains(&w) && (1..=MAX_SIDE).contains(&h) && data.len() as u64 == u64::from(w) * u64::from(h) * bytes;
        good.then_some([w as usize, h as usize]).ok_or("EINVAL:bad size")
    };
    match order.format {
        24 => Ok(ColorImage::from_rgb(raw(3)?, &data)),
        32 => Ok(ColorImage::from_rgba_unmultiplied(raw(4)?, &data)),
        100 => {
            let mut reader = image::ImageReader::with_format(io::Cursor::new(&data), image::ImageFormat::Png);
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(MAX_SIDE);
            limits.max_image_height = Some(MAX_SIDE);
            reader.limits(limits);
            let image = reader.decode().map_err(|_| "EBADPNG:bad png")?.into_rgba8();
            let size = [image.width() as usize, image.height() as usize];
            Ok(ColorImage::from_rgba_unmultiplied(size, image.as_raw()))
        },
        _ => Err("ENOTSUP:unknown format"),
    }
}

/// El PTY de siempre, con el filtro en la lectura.
pub struct Pty<P: EventedReadWrite> {
    pty: P,
    reader: Filtered,
}

pub struct Filtered {
    file: std::fs::File,
    filter: Filter,
    input: Vec<u8>,
    out: Vec<u8>,
    sent: usize,
}

impl<P: EventedReadWrite> Pty<P> {
    /// `file` es otra copia del extremo que lee `pty`.
    pub fn new(pty: P, file: std::fs::File, filter: Filter) -> Self {
        Self { pty, reader: Filtered { file, filter, input: vec![0; 1 << 16], out: vec![], sent: 0 } }
    }
}

impl Read for Filtered {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        // Una imagen no deja nada para el emulador: se sigue leyendo.
        while self.sent == self.out.len() {
            self.out.clear();
            self.sent = 0;
            let most = self.input.len().min(buf.len().max(1));
            let got = self.file.read(&mut self.input[..most])?;
            if got == 0 {
                return Ok(0);
            }
            self.filter.feed(&self.input[..got], &mut self.out);
        }
        let count = buf.len().min(self.out.len() - self.sent);
        buf[..count].copy_from_slice(&self.out[self.sent..self.sent + count]);
        self.sent += count;
        Ok(count)
    }
}

impl<P: EventedReadWrite> EventedReadWrite for Pty<P>
where
    P::Writer: Write,
{
    type Reader = Filtered;
    type Writer = P::Writer;

    unsafe fn register(&mut self, poll: &Arc<polling::Poller>, event: polling::Event, mode: polling::PollMode) -> io::Result<()> {
        // SAFETY: el PTY vive tanto como este envoltorio, igual que sin él.
        unsafe { self.pty.register(poll, event, mode) }
    }

    fn reregister(&mut self, poll: &Arc<polling::Poller>, event: polling::Event, mode: polling::PollMode) -> io::Result<()> {
        self.pty.reregister(poll, event, mode)
    }

    fn deregister(&mut self, poll: &Arc<polling::Poller>) -> io::Result<()> {
        self.pty.deregister(poll)
    }

    fn reader(&mut self) -> &mut Filtered {
        &mut self.reader
    }

    fn writer(&mut self) -> &mut P::Writer {
        self.pty.writer()
    }
}

impl<P: EventedPty> EventedPty for Pty<P> {
    fn next_child_event(&mut self) -> Option<ChildEvent> {
        self.pty.next_child_event()
    }
}

impl<P: EventedReadWrite + OnResize> OnResize for Pty<P> {
    fn on_resize(&mut self, size: WindowSize) {
        self.pty.on_resize(size);
    }
}

/// Marcas que numeran filas y columnas, del protocolo de Kitty
/// (`rowcolumn-diacritics.txt`).
#[rustfmt::skip]
const DIACRITICS: [u32; 297] = [
    0x0305, 0x030d, 0x030e, 0x0310, 0x0312, 0x033d, 0x033e, 0x033f, 0x0346, 0x034a, 0x034b, 0x034c,
    0x0350, 0x0351, 0x0352, 0x0357, 0x035b, 0x0363, 0x0364, 0x0365, 0x0366, 0x0367, 0x0368, 0x0369,
    0x036a, 0x036b, 0x036c, 0x036d, 0x036e, 0x036f, 0x0483, 0x0484, 0x0485, 0x0486, 0x0487, 0x0592,
    0x0593, 0x0594, 0x0595, 0x0597, 0x0598, 0x0599, 0x059c, 0x059d, 0x059e, 0x059f, 0x05a0, 0x05a1,
    0x05a8, 0x05a9, 0x05ab, 0x05ac, 0x05af, 0x05c4, 0x0610, 0x0611, 0x0612, 0x0613, 0x0614, 0x0615,
    0x0616, 0x0617, 0x0657, 0x0658, 0x0659, 0x065a, 0x065b, 0x065d, 0x065e, 0x06d6, 0x06d7, 0x06d8,
    0x06d9, 0x06da, 0x06db, 0x06dc, 0x06df, 0x06e0, 0x06e1, 0x06e2, 0x06e4, 0x06e7, 0x06e8, 0x06eb,
    0x06ec, 0x0730, 0x0732, 0x0733, 0x0735, 0x0736, 0x073a, 0x073d, 0x073f, 0x0740, 0x0741, 0x0743,
    0x0745, 0x0747, 0x0749, 0x074a, 0x07eb, 0x07ec, 0x07ed, 0x07ee, 0x07ef, 0x07f0, 0x07f1, 0x07f3,
    0x0816, 0x0817, 0x0818, 0x0819, 0x081b, 0x081c, 0x081d, 0x081e, 0x081f, 0x0820, 0x0821, 0x0822,
    0x0823, 0x0825, 0x0826, 0x0827, 0x0829, 0x082a, 0x082b, 0x082c, 0x082d, 0x0951, 0x0953, 0x0954,
    0x0f82, 0x0f83, 0x0f86, 0x0f87, 0x135d, 0x135e, 0x135f, 0x17dd, 0x193a, 0x1a17, 0x1a75, 0x1a76,
    0x1a77, 0x1a78, 0x1a79, 0x1a7a, 0x1a7b, 0x1a7c, 0x1b6b, 0x1b6d, 0x1b6e, 0x1b6f, 0x1b70, 0x1b71,
    0x1b72, 0x1b73, 0x1cd0, 0x1cd1, 0x1cd2, 0x1cda, 0x1cdb, 0x1ce0, 0x1dc0, 0x1dc1, 0x1dc3, 0x1dc4,
    0x1dc5, 0x1dc6, 0x1dc7, 0x1dc8, 0x1dc9, 0x1dcb, 0x1dcc, 0x1dd1, 0x1dd2, 0x1dd3, 0x1dd4, 0x1dd5,
    0x1dd6, 0x1dd7, 0x1dd8, 0x1dd9, 0x1dda, 0x1ddb, 0x1ddc, 0x1ddd, 0x1dde, 0x1ddf, 0x1de0, 0x1de1,
    0x1de2, 0x1de3, 0x1de4, 0x1de5, 0x1de6, 0x1dfe, 0x20d0, 0x20d1, 0x20d4, 0x20d5, 0x20d6, 0x20d7,
    0x20db, 0x20dc, 0x20e1, 0x20e7, 0x20e9, 0x20f0, 0x2cef, 0x2cf0, 0x2cf1, 0x2de0, 0x2de1, 0x2de2,
    0x2de3, 0x2de4, 0x2de5, 0x2de6, 0x2de7, 0x2de8, 0x2de9, 0x2dea, 0x2deb, 0x2dec, 0x2ded, 0x2dee,
    0x2def, 0x2df0, 0x2df1, 0x2df2, 0x2df3, 0x2df4, 0x2df5, 0x2df6, 0x2df7, 0x2df8, 0x2df9, 0x2dfa,
    0x2dfb, 0x2dfc, 0x2dfd, 0x2dfe, 0x2dff, 0xa66f, 0xa67c, 0xa67d, 0xa6f0, 0xa6f1, 0xa8e0, 0xa8e1,
    0xa8e2, 0xa8e3, 0xa8e4, 0xa8e5, 0xa8e6, 0xa8e7, 0xa8e8, 0xa8e9, 0xa8ea, 0xa8eb, 0xa8ec, 0xa8ed,
    0xa8ee, 0xa8ef, 0xa8f0, 0xa8f1, 0xaab0, 0xaab2, 0xaab3, 0xaab7, 0xaab8, 0xaabe, 0xaabf, 0xaac1,
    0xfe20, 0xfe21, 0xfe22, 0xfe23, 0xfe24, 0xfe25, 0xfe26, 0x10a0f, 0x10a38, 0x1d185, 0x1d186, 0x1d187,
    0x1d188, 0x1d189, 0x1d1aa, 0x1d1ab, 0x1d1ac, 0x1d1ad, 0x1d242, 0x1d243, 0x1d244,
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn filter() -> (Filter, Arc<Images>, mpsc::Receiver<String>) {
        let images = Arc::new(Images::default());
        let (tx, rx) = mpsc::channel();
        let reply = move |s| tx.send(s).unwrap();
        (Filter::new(images.clone(), Context::default(), reply, || (8, 17)), images, rx)
    }

    /// 2×1: rojo y azul.
    const UPLOAD: &[u8] = b"a\x1b_Ga=T,U=1,i=7,f=24,s=2,v=1,c=4,r=2,p=1,m=1;/wAA\x1b\\\x1b_Gm=0;AAD/\x1b\\b\x1b[1mc";

    #[test]
    fn takes_images_out_however_they_are_cut() {
        for size in 1..UPLOAD.len() {
            let (mut f, images, rx) = filter();
            let mut out = vec![];
            for part in UPLOAD.chunks(size) {
                f.feed(part, &mut out);
            }
            assert_eq!(out, b"ab\x1b[1mc", "en pedazos de {size}");
            assert_eq!(rx.try_iter().collect::<Vec<_>>(), ["\x1b_Gi=7;OK\x1b\\"]);
            let (image, grid) = images.get(Tile { id: 7, placement: 1, row: 0, col: 0 }).unwrap();
            assert_eq!((image.size, grid), (vec2(2.0, 1.0), (4, 2)));
        }
    }

    #[test]
    fn answers_only_what_it_supports() {
        let (mut f, images, rx) = filter();
        let mut ask = |text: &[u8]| {
            let mut out = vec![];
            f.feed(text, &mut out);
            assert!(out.is_empty(), "{out:?}");
            rx.try_iter().collect::<String>()
        };
        assert_eq!(ask(b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\"), "\x1b_Gi=31;OK\x1b\\");
        assert!(ask(b"\x1b[>0q").starts_with("\x1bP>|ghostty (lpac "));
        assert_eq!(ask(b"\x1b[16t"), "\x1b[6;136;64t");
        // Leer un archivo, datos rotos o de otro tamaño, y colocar en el cursor.
        assert!(ask(b"\x1b_Gi=1,a=t,t=f,f=100;L2V0Yy9wYXNzd2Q=\x1b\\").contains("ENOTSUP"));
        assert!(ask(b"\x1b_Gi=1,a=t,f=100;AAAA\x1b\\").contains("EBADPNG"));
        assert!(ask(b"\x1b_Gi=1,a=t,f=24,s=99999,v=99999;AAAA\x1b\\").contains("EINVAL"));
        assert!(ask(b"\x1b_Gi=1,a=T,f=24,s=1,v=1;AAAA\x1b\\").contains("ENOTSUP"));
        assert_eq!(ask(b"\x1b_Gi=1,q=2,a=p,U=1\x1b\\"), "");
        assert!(images.0.lock().unwrap().is_empty());
        ask(b"\x1b_Gi=1,a=t,f=24,s=1,v=1;AAAA\x1b\\");
        assert_eq!(images.0.lock().unwrap().len(), 1);
        ask(b"\x1b_Ga=d,d=I,i=1,q=2\x1b\\");
        assert!(images.0.lock().unwrap().is_empty());
        // Lo demás pasa intacto, aunque empiece parecido o quede cortado.
        let mut out = vec![];
        for text in [&b"\x1b[1"[..], b"6mx\x1b", b"[>1uy", b"\x1b_Gi=1", b"\x1b[0mz"] {
            f.feed(text, &mut out);
        }
        assert_eq!(out, b"\x1b[16mx\x1b[>1uy\x1b[0mz");
    }

    #[test]
    fn tiles_follow_the_previous_cell() {
        let mut cell = Cell { c: PLACEHOLDER, fg: Color::Indexed(7), ..Cell::default() };
        let next = Tile::of(&cell, Some(Tile { id: 7, placement: 0, row: 2, col: 3 })).unwrap();
        assert_eq!((next.row, next.col), (2, 4));
        cell.push_zerowidth('\u{30d}');
        cell.push_zerowidth('\u{30e}');
        assert_eq!(Tile::of(&cell, None), Some(Tile { id: 7, placement: 0, row: 1, col: 2 }));
        assert_eq!(Tile::of(&Cell::default(), None), None);
    }
}
