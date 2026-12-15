import AppKit

// Render each size from the same vector artwork on a 1024-point canvas.
let folder = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
let space = CGColorSpace(name: CGColorSpace.sRGB)!
func paint(_ rgb: Int, _ a: CGFloat = 1) -> CGColor {
    CGColor(
        colorSpace: space,
        components: [CGFloat(rgb >> 16) / 255, CGFloat((rgb >> 8) & 255) / 255, CGFloat(rgb & 255) / 255, a])!
}
func art(_ ctx: CGContext, _ pixels: Int) {
    let scale = CGFloat(pixels) / 1024
    ctx.scaleBy(x: scale, y: scale)
    let tile = CGPath(
        roundedRect: CGRect(x: 100, y: 100, width: 824, height: 824), cornerWidth: 187, cornerHeight: 187,
        transform: nil)
    func gradient(_ shape: CGPath, _ colors: [CGColor], _ a: CGPoint, _ b: CGPoint) {
        ctx.saveGState()
        ctx.addPath(shape)
        ctx.clip()
        ctx.drawLinearGradient(
            CGGradient(colorsSpace: space, colors: colors as CFArray, locations: nil)!, start: a, end: b,
            options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
        ctx.restoreGState()
    }
    func shadow(_ shape: CGPath, dy: CGFloat, blur: CGFloat, shade: CGColor, fill: CGColor) {
        ctx.saveGState()
        ctx.setShadow(offset: CGSize(width: 0, height: dy * scale), blur: blur * scale, color: shade)
        ctx.addPath(shape)
        ctx.setFillColor(fill)
        ctx.fillPath()
        ctx.restoreGState()
    }
    func stroke(_ shape: CGPath, _ color: CGColor, _ w: CGFloat) {
        ctx.addPath(shape)
        ctx.setLineWidth(w)
        ctx.setStrokeColor(color)
        ctx.strokePath()
    }
    shadow(tile, dy: -16, blur: 26, shade: paint(0x0f1733, 0.25), fill: paint(0xf8faff))
    gradient(
        tile, [paint(0xffffff), paint(0xf6fbff), paint(0xe4ecff)], CGPoint(x: 468, y: 915), CGPoint(x: 557, y: 100))
    stroke(tile, paint(0xffffff, 0.8), 4)
    ctx.addPath(tile)
    ctx.clip()
    func slab(_ cy: CGFloat) -> CGPath {
        let line = CGMutablePath()
        line.move(to: CGPoint(x: 461, y: cy + 150))
        line.addQuadCurve(to: CGPoint(x: 563, y: cy + 150), control: CGPoint(x: 512, y: cy + 176))
        line.addLine(to: CGPoint(x: 791, y: cy + 34))
        line.addCurve(
            to: CGPoint(x: 791, y: cy - 34), control1: CGPoint(x: 836, y: cy + 12),
            control2: CGPoint(x: 836, y: cy - 12))
        line.addLine(to: CGPoint(x: 563, y: cy - 154))
        line.addQuadCurve(to: CGPoint(x: 461, y: cy - 154), control: CGPoint(x: 512, y: cy - 180))
        line.addLine(to: CGPoint(x: 233, y: cy - 34))
        line.addCurve(
            to: CGPoint(x: 233, y: cy + 34), control1: CGPoint(x: 188, y: cy - 12),
            control2: CGPoint(x: 188, y: cy + 12))
        line.closeSubpath()
        return line
    }
    let layers: [(CGFloat, [Int], [Int])] = [
        (365, [0x706bff, 0x4739db, 0x3125b8], [0x463dd2, 0x201276, 0x4539e7]),
        (522, [0x8ac3ff, 0x5667fa, 0x363ce1], [0x4560ed, 0x2b2aaf, 0x5553fd]),
        (679, [0x8bf0ff, 0x4897fc, 0x3956f4], [0x36aaff, 0x2662e8, 0x478fff]),
    ]
    for (c, inks, sides) in layers {
        let edge = slab(c - 24)
        let face = slab(c)
        shadow(edge, dy: -23, blur: 30, shade: paint(0x2b29a6, 0.32), fill: paint(inks[2]))
        if c > 365 { stroke(edge, paint(0xf7fbff, 0.91), pixels <= 32 ? 37 : 25) }
        gradient(edge, sides.map { paint($0) }, CGPoint(x: 207, y: c), CGPoint(x: 817, y: c - 15))
        gradient(face, inks.map { paint($0) }, CGPoint(x: 345, y: c + 162), CGPoint(x: 680, y: c - 135))
        gradient(
            face, [paint(0xffffff, 0), paint(0xdaefff, 0.02), paint(0xffffff, 0.18)], CGPoint(x: 500, y: c + 26),
            CGPoint(x: 513, y: c - 167))
        stroke(face, paint(0xffffff, 0.36), 3)
    }
}
for size in [16, 32, 128, 256, 512] {
    for ratio in [1, 2] {
        let n = size * ratio
        let ctx = CGContext(
            data: nil, width: n, height: n, bitsPerComponent: 8, bytesPerRow: 4 * n, space: space,
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
        art(ctx, n)
        let rep = NSBitmapImageRep(cgImage: ctx.makeImage()!)
        let filename = "icon_\(size)x\(size)" + (ratio == 2 ? "@2x" : "") + ".png"
        let data = rep.representation(using: .png, properties: [:])!
        try data.write(to: folder.appendingPathComponent(filename))
    }
}
