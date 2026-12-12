// Render the toolbar's Sine vector at each native macOS icon size.
import AppKit

guard let mark = NSImage(contentsOfFile: "design/logos/session/b-sine.svg") else {
    fatalError("Cannot load the sigmund logo")
}
mark.cacheMode = .never

for size in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let n = size * scale
        let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: n, pixelsHigh: n,
            bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
            colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
        let context = NSGraphicsContext(bitmapImageRep: bitmap)!
        NSGraphicsContext.current = context
        let k = CGFloat(n) / 100
        context.cgContext.scaleBy(x: k, y: k)
        let plate = NSBezierPath(roundedRect: NSRect(x: 9, y: 9, width: 82, height: 82),
                                 xRadius: 18.6, yRadius: 18.6)
        NSGradient(starting: NSColor(srgbRed: 17/255, green: 19/255, blue: 23/255, alpha: 1),
                   ending: NSColor(srgbRed: 41/255, green: 48/255, blue: 57/255, alpha: 1))!.draw(in: plate, angle: 90)
        NSColor(srgbRed: 68/255, green: 74/255, blue: 80/255, alpha: 1).setStroke()
        plate.lineWidth = 0.74
        plate.stroke()
        mark.draw(in: NSRect(x: 18, y: 18, width: 64, height: 64))
        let suffix = scale == 2 ? "@2x" : ""
        let path = "target/sigmund.iconset/icon_\(size)x\(size)\(suffix).png"
        try bitmap.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: path))
        NSGraphicsContext.current = nil
    }
}
