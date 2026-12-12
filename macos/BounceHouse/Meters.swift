import SwiftUI

let meterColumn: CGFloat = 36
let meterSpacing: CGFloat = 6
private let meterWidth: CGFloat = 18
private let meterHeight: CGFloat = 180

/// Every channel's meter, drawn in one canvas each frame, on the TUI's
/// scale: -45 dB is the floor, 0 dB sits at 92% of the height, and
/// +6 dB at the top.
struct MeterBank: View {
    let engine: AppEngine
    let channels: [Channel]

    var body: some View {
        TimelineView(.animation) { _ in
            let meters = engine.meters()
            Canvas { context, size in
                for (column, channel) in channels.enumerated() {
                    let x = CGFloat(column) * (meterColumn + meterSpacing) + (meterColumn - meterWidth) / 2
                    let meter = column < meters.count ? meters[column] : Meter(level: 0, peakHold: 0)
                    var strip = context
                    strip.opacity = channel.armed ? 1 : 0.45
                    draw(meter, in: CGRect(x: x, y: 0, width: meterWidth, height: size.height), on: &strip)
                }
            }
        }
        .frame(
            width: CGFloat(channels.count) * (meterColumn + meterSpacing) - meterSpacing,
            height: meterHeight
        )
        .accessibilityHidden(true)
    }

    private func draw(_ meter: Meter, in rect: CGRect, on context: inout GraphicsContext) {
        let well = Path(roundedRect: rect, cornerRadius: 3)
        context.fill(well, with: .color(.black.opacity(0.3)))

        let lit = rect.height * meterFraction(meter.level)
        var bar = context
        bar.clip(to: Path(CGRect(x: rect.minX, y: rect.maxY - lit, width: rect.width, height: lit)))
        bar.fill(well, with: .linearGradient(
            bands,
            startPoint: CGPoint(x: rect.minX, y: rect.maxY),
            endPoint: CGPoint(x: rect.minX, y: rect.minY)
        ))

        let hold = meterFraction(meter.peakHold)
        if hold > 0 {
            let y = rect.maxY - rect.height * hold
            context.fill(Path(CGRect(x: rect.minX, y: y, width: rect.width, height: 2)), with: .color(.white.opacity(0.9)))
        }
    }
}

struct ArmButton: View {
    let channel: Channel
    let toggle: () -> Void

    private var name: String { channel.label ?? "\(channel.index + 1)" }

    var body: some View {
        Button(action: toggle) {
            VStack(spacing: 4) {
                Circle()
                    .fill(channel.armed ? Color.red : Color.secondary.opacity(0.3))
                    .frame(width: 10, height: 10)
                Text(name)
                    .font(.caption2.monospacedDigit())
                    .lineLimit(1)
            }
            .frame(width: meterColumn)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(channel.armed ? "Disarm" : "Arm")
        .accessibilityLabel(channel.label ?? "Input \(channel.index + 1)")
        .accessibilityValue(channel.armed ? "Armed" : "Not armed")
    }
}

private let warn = dbFraction(-6)
private let clip = dbFraction(0)

private let bands = Gradient(stops: [
    .init(color: .green, location: 0),
    .init(color: .green, location: warn),
    .init(color: .yellow, location: warn),
    .init(color: .yellow, location: clip),
    .init(color: .red, location: clip),
    .init(color: .red, location: 1),
])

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
