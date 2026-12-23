// Finder uses the same point coordinates for both resolutions of the TIFF.
import AppKit

let size = NSSize(width: 540, height: 350)
let image = NSImage(size: size)
for scale in [1, 2] {
    let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: Int(size.width) * scale,
        pixelsHigh: Int(size.height) * scale, bitsPerSample: 8, samplesPerPixel: 4,
        hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
        bytesPerRow: 0, bitsPerPixel: 0)!
    bitmap.size = size
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)
    NSGradient(starting: NSColor(white: 0.995, alpha: 1),
               ending: NSColor(srgbRed: 0.92, green: 0.94, blue: 0.97, alpha: 1))!
        .draw(in: NSRect(origin: .zero, size: size), angle: -90)

    // A short signal trace leads from the app to the Applications shortcut.
    let y = size.height - 114
    let arrow = NSBezierPath()
    arrow.move(to: NSPoint(x: 209, y: y))
    for x in 210...331 {
        let t = CGFloat(x - 265) / 56
        arrow.line(to: NSPoint(x: CGFloat(x), y: y + 18 * sin(3 * .pi * t) * exp(-5 * t * t)))
    }
    arrow.move(to: NSPoint(x: 319, y: y + 12))
    arrow.line(to: NSPoint(x: 331, y: y))
    arrow.line(to: NSPoint(x: 319, y: y - 12))
    arrow.lineWidth = 4
    arrow.lineJoinStyle = .round
    arrow.lineCapStyle = .round
    NSColor(srgbRed: 0.96, green: 0.61, blue: 0.12, alpha: 1).setStroke()
    arrow.stroke()

    let hint = NSAttributedString(string: "Drag Sigmund to Applications", attributes: [
        .font: NSFont.systemFont(ofSize: 17, weight: .medium),
        .foregroundColor: NSColor(srgbRed: 0.22, green: 0.26, blue: 0.32, alpha: 1)
    ])
    // Finder can reserve space for both the title and status bars.
    hint.draw(at: NSPoint(x: round((size.width - hint.size().width) / 2), y: 100))
    NSGraphicsContext.current = nil
    image.addRepresentation(bitmap)
}
try image.tiffRepresentation!.write(to: URL(fileURLWithPath: "target/dmg-background.tiff"))
