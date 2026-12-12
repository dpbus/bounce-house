import SwiftUI

private let columnWidth: CGFloat = 2

/// The last few seconds to minutes of input, scrolling. Brighter where
/// it was recorded; lines mark takes.
struct LiveWaveform: View {
    let engine: AppEngine

    var body: some View {
        TimelineView(.animation) { frame in
            Canvas { [date = frame.date] context, size in
                _ = date
                let wave = engine.liveWaveform(columns: UInt32(size.width / columnWidth))
                guard let wave else { return }
                draw(wave, in: size, on: &context)
            }
        }
        .background(.black.opacity(0.3), in: RoundedRectangle(cornerRadius: 4))
        .accessibilityHidden(true)
    }

    private func draw(_ wave: Waveform, in size: CGSize, on context: inout GraphicsContext) {
        let middle = size.height / 2
        var recorded = Path()
        var unrecorded = Path()
        for (index, column) in wave.columns.enumerated() {
            guard let column else { continue }
            let half = max(middle * meterFraction(column.level), 0.5)
            let rect = CGRect(x: CGFloat(index) * columnWidth, y: middle - half, width: columnWidth, height: half * 2)
            if column.recorded {
                recorded.addRect(rect)
            } else {
                unrecorded.addRect(rect)
            }
        }
        let shading = GraphicsContext.Shading.linearGradient(
            mirroredBands,
            startPoint: .zero,
            endPoint: CGPoint(x: 0, y: size.height)
        )
        context.fill(recorded, with: shading)
        var dim = context
        dim.opacity = 0.4
        dim.fill(unrecorded, with: shading)

        for marker in wave.markers {
            let x = CGFloat(marker.column) * columnWidth + columnWidth / 2
            let color = marker.takeColor.map(takeColor) ?? .gray
            context.fill(Path(CGRect(x: x - 0.5, y: 0, width: 1, height: size.height)), with: .color(color))
        }
    }
}

func windowLabel(_ secs: UInt64) -> String {
    secs < 60 ? "\(secs) s" : "\(secs / 60) min"
}

/// Successive takes step around the hue wheel by the golden angle, so
/// neighbors never look alike.
func takeColor(_ index: UInt8) -> Color {
    let hue = (0.6 + Double(index) * 0.381_966).truncatingRemainder(dividingBy: 1)
    return Color(hue: hue, saturation: 0.55, brightness: 0.95)
}

/// The meter's bands, top to bottom, mirrored about the middle.
private let mirroredBands: Gradient = {
    let warn = (1 - meterFraction(0.5012)) / 2
    let clip = (1 - meterFraction(1)) / 2
    return Gradient(stops: [
        .init(color: .red, location: 0),
        .init(color: .red, location: clip),
        .init(color: .yellow, location: clip),
        .init(color: .yellow, location: warn),
        .init(color: .green, location: warn),
        .init(color: .green, location: 1 - warn),
        .init(color: .yellow, location: 1 - warn),
        .init(color: .yellow, location: 1 - clip),
        .init(color: .red, location: 1 - clip),
        .init(color: .red, location: 1),
    ])
}()
