// Genera assets/icon.icns: swift scripts/icon.swift
import AppKit
let dir = FileManager.default.temporaryDirectory.appendingPathComponent("elepe-\(getpid()).iconset")
try! FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
func rgb(_ v: Int) -> NSColor {
    NSColor(srgbRed: CGFloat(v >> 16) / 255, green: CGFloat(v >> 8 & 255) / 255, blue: CGFloat(v & 255) / 255, alpha: 1)
}
func draw(_ px: Int) -> Data {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: px, pixelsHigh: px, bitsPerSample: 8, samplesPerPixel: 4,
                               hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    let t = NSAffineTransform(); t.scale(by: CGFloat(px) / 1024); t.concat()
    func box(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat, _ r: CGFloat, _ c: Int) {
        rgb(c).setFill(); NSBezierPath(roundedRect: NSRect(x: x, y: y, width: w, height: h), xRadius: r, yRadius: r).fill()
    }
    box(100, 100, 824, 824, 186, 0x191a1d)
    for (i, c) in [0x8ac0c4, 0xdcc080, 0xdf8c96].enumerated() { box(232, 612 - CGFloat(i) * 150, 100, 100, 26, c) }
    let p = NSBezierPath(); p.lineWidth = 62; p.lineCapStyle = .round; p.lineJoinStyle = .round
    p.move(to: NSPoint(x: 450, y: 660)); p.line(to: NSPoint(x: 598, y: 512)); p.line(to: NSPoint(x: 450, y: 364))
    rgb(0xecedef).setStroke(); p.stroke()
    box(640, 333, 160, 62, 31, 0xecedef)
    return rep.representation(using: .png, properties: [:])!
}
for s in [16, 32, 128, 256, 512] {
    try! draw(s).write(to: dir.appendingPathComponent("icon_\(s)x\(s).png"))
    try! draw(s * 2).write(to: dir.appendingPathComponent("icon_\(s)x\(s)@2x.png"))
}
let p = Process(); p.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
p.arguments = ["-c", "icns", dir.path, "-o", "assets/icon.icns"]
try! p.run(); p.waitUntilExit()
try! FileManager.default.removeItem(at: dir)
