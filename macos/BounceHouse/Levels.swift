import SwiftUI

/// The meter's colors, quietest first.
let meterBands = Gradient(stops: [
    .init(color: .green, location: 0),
    .init(color: .green, location: warn),
    .init(color: .yellow, location: warn),
    .init(color: .yellow, location: clip),
    .init(color: .red, location: clip),
    .init(color: .red, location: 1),
])

private let warn = dbFraction(-6)
private let clip = dbFraction(0)

/// How far along a meter a linear level reaches, on the TUI's scale:
/// -45 dB is the floor, 0 dB sits at 92%, and +6 dB at the end.
func meterFraction(_ level: Float) -> CGFloat {
    level > 0.000_01 ? dbFraction(20 * log10(CGFloat(level))) : 0
}

private func dbFraction(_ db: CGFloat) -> CGFloat {
    switch db {
    case ...(-45): 0
    case ...0: (db + 45) / 45 * 0.92
    case ...6: 0.92 + db / 6 * 0.08
    default: 1
    }
}

/// A level meter in its well, with the peak held as a line.
func drawMeter(_ meter: Meter, in rect: CGRect, on context: inout GraphicsContext) {
    let well = Path(roundedRect: rect, cornerRadius: 2)
    context.fill(well, with: .color(.black.opacity(0.45)))
    let lit = rect.width * meterFraction(meter.level)
    var bar = context
    bar.clip(to: Path(CGRect(x: rect.minX, y: rect.minY, width: lit, height: rect.height)))
    bar.fill(well, with: .linearGradient(
        meterBands,
        startPoint: CGPoint(x: rect.minX, y: rect.midY),
        endPoint: CGPoint(x: rect.maxX, y: rect.midY)
    ))
    let hold = meterFraction(meter.peakHold)
    if hold > 0 {
        let x = rect.minX + rect.width * hold
        context.fill(Path(CGRect(x: x - 1, y: rect.minY, width: 2, height: rect.height)), with: .color(.white.opacity(0.9)))
    }
}

func windowLabel(_ secs: UInt64) -> String {
    switch secs {
    case ..<60: "\(secs) s"
    case _ where secs.isMultiple(of: 60): "\(secs / 60) min"
    default: String(format: "%d:%02d", secs / 60, secs % 60)
    }
}

/// Successive takes step around the hue wheel by the golden angle, so
/// neighbors never look alike.
func takeColor(_ index: UInt8) -> Color {
    let hue = (0.6 + Double(index) * 0.381_966).truncatingRemainder(dividingBy: 1)
    return Color(hue: hue, saturation: 0.55, brightness: 0.95)
}
