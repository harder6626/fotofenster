// Zeichnet App-Symbol, Schriftzüge und DMG-Hintergrund:
//   swift logo.swift <Schriftdatei> <Zielordner>
import AppKit
import CoreText

let out = CommandLine.arguments[2]
CTFontManagerRegisterFontsForURL(URL(fileURLWithPath: CommandLine.arguments[1]) as CFURL, .process, nil)

func color(_ hex: Int, _ a: CGFloat = 1) -> NSColor {
    NSColor(srgbRed: CGFloat(hex >> 16 & 255) / 255, green: CGFloat(hex >> 8 & 255) / 255, blue: CGFloat(hex & 255) / 255, alpha: a)
}
func font(_ size: CGFloat) -> NSFont {
    let base = NSFontDescriptor(fontAttributes: [.family: "Google Sans"])
    return NSFont(descriptor: base.addingAttributes([.traits: [NSFontDescriptor.TraitKey.weight: NSFont.Weight.medium.rawValue]]), size: size)!
}
func save(_ name: String, _ w: CGFloat, _ h: CGFloat, scale: CGFloat = 1, _ draw: () -> Void) {
    let r = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: Int(w * scale), pixelsHigh: Int(h * scale), bitsPerSample: 8,
        samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    r.size = NSSize(width: w, height: h)
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: r)
    draw()
    NSGraphicsContext.current!.flushGraphics()
    try! r.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: out + "/" + name))
}

/// Das Fenster mit Landschaft, `b` = Außenkante des Rahmens.
func window(_ b: NSRect, frame: NSColor) {
    let s = b.width, bar = s * 0.075
    let outer = NSBezierPath(roundedRect: b, xRadius: s * 0.17, yRadius: s * 0.17)
    frame.setFill(); outer.fill()
    let view = b.insetBy(dx: bar, dy: bar)
    NSGraphicsContext.saveGraphicsState()
    NSBezierPath(roundedRect: view, xRadius: s * 0.105, yRadius: s * 0.105).addClip()
    NSGradient(colors: [color(0x1F6F8B), color(0x6FB7B7), color(0xFFD9A0), color(0xFF9E6D)],
               atLocations: [0, 0.35, 0.68, 1], colorSpace: .sRGB)!.draw(in: view, angle: -90)
    let p = { (x: CGFloat, y: CGFloat) in NSPoint(x: view.minX + x * view.width, y: view.minY + y * view.height) }
    let sun = s * 0.1, c = p(0.7, 0.56)
    color(0xFFF4D6).setFill(); NSBezierPath(ovalIn: NSRect(x: c.x - sun, y: c.y - sun, width: 2 * sun, height: 2 * sun)).fill()
    func hills(_ hex: Int, _ points: [(CGFloat, CGFloat)]) {
        let path = NSBezierPath(); path.move(to: p(0, 0))
        for (x, y) in points { path.line(to: p(x, y)) }
        path.line(to: p(1, 0)); path.close(); color(hex).setFill(); path.fill()
    }
    hills(0xC9605B, [(0, 0.3), (0.16, 0.45), (0.27, 0.37), (0.44, 0.6), (0.6, 0.38), (0.74, 0.46), (1, 0.28)])
    hills(0x6B3350, [(0, 0.4), (0.14, 0.33), (0.3, 0.2), (0.52, 0.3), (0.76, 0.16), (0.9, 0.26), (1, 0.34)])
    hills(0x2B1B3A, [(0, 0.16), (0.25, 0.1), (0.55, 0.15), (0.8, 0.07), (1, 0.13)])
    NSGraphicsContext.restoreGraphicsState()
    frame.setFill()
    NSRect(x: b.midX - bar * 0.36, y: view.minY, width: bar * 0.72, height: view.height).fill()
    NSRect(x: view.minX, y: b.midY - bar * 0.36, width: view.width, height: bar * 0.72).fill()
}

for px in [16, 32, 64, 128, 256, 512, 1024] as [CGFloat] {
    save("symbol-\(Int(px)).png", px, px) {
        let k = px / 1024, box = NSRect(x: 100 * k, y: 100 * k, width: 824 * k, height: 824 * k)
        NSGradient(starting: color(0x1D4E68), ending: color(0x0C2536))!
            .draw(in: NSBezierPath(roundedRect: box, xRadius: 185 * k, yRadius: 185 * k), angle: -90)
        window(NSRect(x: 222 * k, y: 222 * k, width: 580 * k, height: 580 * k), frame: color(0xFFF8EC))
    }
}

func wordmark(_ x: CGFloat, _ y: CGFloat, _ h: CGFloat, dark: Bool) -> CGFloat {
    let text = NSAttributedString(string: "Fotofenster", attributes: [.font: font(h * 0.66), .foregroundColor: color(dark ? 0xF3EFE6 : 0x17435A)])
    window(NSRect(x: x, y: y + h * 0.04, width: h * 0.92, height: h * 0.92), frame: color(dark ? 0xFFF8EC : 0x17435A))
    text.draw(at: NSPoint(x: x + h * 1.16, y: y + (h - text.size().height) / 2))
    return h * 1.16 + text.size().width
}
var wide: CGFloat = 0
save("probe.png", 10, 10) { wide = wordmark(0, 0, 104, dark: false) }
for dark in [false, true] {
    save(dark ? "logo-dunkel.png" : "logo-hell.png", ceil(wide) + 4, 120) { _ = wordmark(0, 8, 104, dark: dark) }
}

let w: CGFloat = 660, h: CGFloat = 440
for scale in [1, 2] as [CGFloat] {
    save("bg\(Int(scale)).png", w, h, scale: scale) {
        color(0xFFFDF9).setFill(); NSRect(x: 0, y: 0, width: w, height: h).fill()
        for (hex, x, y, size) in [(0x6FB7B7, 20, 430, 340), (0xFFD9A0, 640, 430, 340), (0xFF9E6D, 650, 0, 330), (0x1F6F8B, 20, 0, 320)]
            as [(Int, CGFloat, CGFloat, CGFloat)] {
            let p = NSPoint(x: x, y: y)
            NSGradient(starting: color(hex, 0.38), ending: color(hex, 0))!.draw(fromCenter: p, radius: 0, toCenter: p, radius: size, options: [])
        }
        let size: CGFloat = 42, width = wide * size / 104
        _ = wordmark((w - width) / 2, h - 72, size, dark: false)
        // Pfeil auf Höhe der Symbole (205 von oben)
        let y = h - 205, arrow = NSBezierPath()
        arrow.move(to: NSPoint(x: 284, y: y)); arrow.line(to: NSPoint(x: 374, y: y))
        arrow.move(to: NSPoint(x: 352, y: y + 22)); arrow.line(to: NSPoint(x: 375, y: y)); arrow.line(to: NSPoint(x: 352, y: y - 22))
        arrow.lineWidth = 7; arrow.lineCapStyle = .round; arrow.lineJoinStyle = .round
        color(0x17435A, 0.9).setStroke(); arrow.stroke()
        let text = NSAttributedString(string: "Zieh Fotofenster in den Ordner „Programme“", attributes: [.font: font(15), .foregroundColor: color(0x33404A)])
        text.draw(at: NSPoint(x: (w - text.size().width) / 2, y: h - 352))
    }
}
