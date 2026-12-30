// Genera assets/dmg.tiff, el fondo de la ventana del DMG: swift scripts/dmg.swift
// Las posiciones coinciden con las de scripts/dmg.py.
import AppKit
let size = NSSize(width: 620, height: 400)
func rgb(_ v: Int) -> NSColor {
    NSColor(srgbRed: CGFloat(v >> 16) / 255, green: CGFloat(v >> 8 & 255) / 255, blue: CGFloat(v & 255) / 255, alpha: 1)
}
func draw(_ scale: Int) -> NSBitmapImageRep {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: Int(size.width) * scale, pixelsHigh: Int(size.height) * scale,
                               bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                               colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    rep.size = size
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    // `y` desde arriba, como en Finder.
    func box(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat, _ r: CGFloat, _ c: Int) {
        rgb(c).setFill()
        NSBezierPath(roundedRect: NSRect(x: x, y: size.height - y - h, width: w, height: h), xRadius: r, yRadius: r).fill()
    }
    func text(_ s: String, _ y: CGFloat, _ font: NSFont, _ c: Int) {
        let t = NSAttributedString(string: s, attributes: [.font: font, .foregroundColor: rgb(c)])
        t.draw(at: NSPoint(x: (size.width - t.size().width) / 2, y: size.height - y - t.size().height))
    }
    NSGradient(starting: rgb(0xf6f7f8), ending: rgb(0xe4e7ea))!.draw(in: NSRect(origin: .zero, size: size), angle: -90)

    // La flecha: los cuadros y la punta del icono.
    for (i, c) in [0x8ac0c4, 0xdcc080, 0xdf8c96].enumerated() { box(262 + CGFloat(i) * 24, 153, 14, 14, 4, c) }
    let p = NSBezierPath(); p.lineWidth = 7; p.lineCapStyle = .round; p.lineJoinStyle = .round
    p.move(to: NSPoint(x: 340, y: size.height - 142))
    p.line(to: NSPoint(x: 358, y: size.height - 160))
    p.line(to: NSPoint(x: 340, y: size.height - 178))
    rgb(0x191a1d).setStroke(); p.stroke()

    // Finder escribe los nombres en negro o en blanco: este tono sirve para los dos.
    for x: CGFloat in [155, 465] { box(x - 58, 231, 116, 24, 12, 0x54838a) }

    text("Arrastra lpac a Aplicaciones", 298, .systemFont(ofSize: 15, weight: .semibold), 0x191a1d)
    text("Drag lpac to Applications to install it", 321, .systemFont(ofSize: 12), 0x5c6068)
    return rep
}
let data = NSBitmapImageRep.representationOfImageReps(in: [draw(1), draw(2)], using: .tiff, properties: [.compressionMethod: NSBitmapImageRep.TIFFCompression.lzw.rawValue])!
try! data.write(to: URL(fileURLWithPath: "assets/dmg.tiff"))
