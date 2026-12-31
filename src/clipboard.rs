//! ⌘V con una imagen copiada. egui solo pega texto y no avisa cuando no lo hay,
//! así que la tecla se mira antes de que llegue a la ventana.

use std::fs;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::time::{SystemTime, UNIX_EPOCH};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, MainThreadMarker};
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSEvent, NSEventMask, NSEventModifierFlags, NSPasteboard,
    NSPasteboardTypePNG, NSPasteboardTypeString, NSPasteboardTypeTIFF,
};
use objc2_foundation::NSDictionary;

/// Deja de mirar el teclado al soltarse.
pub struct Watch(Retained<AnyObject>);

impl Drop for Watch {
    fn drop(&mut self) {
        unsafe { NSEvent::removeMonitor(&self.0) };
    }
}

/// `None` fuera del hilo principal, como en las pruebas.
pub fn watch(on_picture: impl Fn(Vec<u8>) + 'static) -> Option<Watch> {
    MainThreadMarker::new()?;
    let block = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
        if is_paste(unsafe { event.as_ref() })
            && let Some(png) = picture(&NSPasteboard::generalPasteboard())
        {
            on_picture(png);
        }
        event.as_ptr()
    });
    unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &block) }.map(Watch)
}

fn is_paste(event: &NSEvent) -> bool {
    let keys = NSEventModifierFlags::Command
        | NSEventModifierFlags::Shift
        | NSEventModifierFlags::Option
        | NSEventModifierFlags::Control;
    event.modifierFlags() & keys == NSEventModifierFlags::Command
        && !event.isARepeat()
        && event.charactersIgnoringModifiers().is_some_and(|c| c.to_string().eq_ignore_ascii_case("v"))
}

/// La imagen copiada, como PNG. Si también hay texto, se pega el texto.
fn picture(board: &NSPasteboard) -> Option<Vec<u8>> {
    let (string, png, tiff) = unsafe { (NSPasteboardTypeString, NSPasteboardTypePNG, NSPasteboardTypeTIFF) };
    if board.stringForType(string).is_some_and(|s| s.length() > 0) {
        return None;
    }
    if let Some(data) = board.dataForType(png) {
        return Some(data.to_vec());
    }
    let image = NSBitmapImageRep::initWithData(NSBitmapImageRep::alloc(), &*board.dataForType(tiff)?)?;
    let data = unsafe { image.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) };
    Some(data?.to_vec())
}

/// La guarda donde macOS limpia solo; los programas la reciben por su ruta.
pub fn save(png: &[u8], dir: &Path) -> std::io::Result<PathBuf> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let path = dir.join(format!("lpac-imagen-{now}.png"));
    fs::write(&path, png)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use objc2_foundation::NSData;

    use super::*;

    #[test]
    fn copied_pictures_become_png() {
        // Un portapapeles aparte: el de verdad no se toca.
        let board = NSPasteboard::pasteboardWithUniqueName();
        let mut png = vec![];
        let image = image::RgbaImage::from_pixel(3, 2, image::Rgba([200, 30, 30, 255]));
        image.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        board.clearContents();
        assert_eq!(picture(&board), None);
        let (kind_png, kind_tiff) = unsafe { (NSPasteboardTypePNG, NSPasteboardTypeTIFF) };
        assert!(board.setData_forType(Some(&NSData::with_bytes(&png)), kind_png));
        assert_eq!(picture(&board).as_ref(), Some(&png));

        let rep = NSBitmapImageRep::initWithData(NSBitmapImageRep::alloc(), &NSData::with_bytes(&png)).unwrap();
        let tiff = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::TIFF, &NSDictionary::new()) };
        board.clearContents();
        assert!(board.setData_forType(tiff.as_deref(), kind_tiff));
        let out = image::load_from_memory(&picture(&board).unwrap()).unwrap();
        assert_eq!((out.width(), out.height()), (3, 2));

        // Con texto al lado, manda el texto.
        let text = NSData::with_bytes(b"hola");
        assert!(board.setData_forType(Some(&text), unsafe { NSPasteboardTypeString }));
        assert_eq!(picture(&board), None);
    }
}
