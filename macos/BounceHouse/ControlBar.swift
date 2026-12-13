import SwiftUI

private let displayFill = Pro.lcd
private let displayInk = Pro.lcdInk
private let displayLabel = Pro.lcdLabel

let transportKeyDiameter: CGFloat = 32
/// Between keys, and between a key and its capsule's edge.
let transportKeyGap: CGFloat = 4

/// Stop, pause and record drawn as shapes rather than symbols, which
/// sit on a text baseline and so a little low in their circles.
/// Each glyph sits in the same square, so every key's circle is the
/// same size.
enum TransportGlyph {
    private static let side: CGFloat = 18

    static var stop: some View {
        RoundedRectangle(cornerRadius: 2.5)
            .frame(width: 14, height: 14)
            .frame(width: side, height: side)
    }

    static var pause: some View {
        HStack(spacing: 4) {
            RoundedRectangle(cornerRadius: 1.5).frame(width: 5, height: 15)
            RoundedRectangle(cornerRadius: 1.5).frame(width: 5, height: 15)
        }
        .frame(width: side, height: side)
    }

    static var record: some View {
        Circle()
            .frame(width: 16, height: 16)
            .frame(width: side, height: side)
    }
}

/// A transport key: a glyph in a circle that shows on hover
/// and fills with `lit` while its mode is on. Keys sit on a flat capsule
/// `transportKeyGap` apart and inset by the same gap.
struct TransportKey: ButtonStyle {
    var glyph: Color = .white
    var lit: Color?

    func makeBody(configuration: Configuration) -> some View {
        Key(configuration: configuration, glyph: glyph, lit: lit)
    }

    private struct Key: View {
        let configuration: Configuration
        let glyph: Color
        let lit: Color?
        @Environment(\.isEnabled) private var enabled
        @State private var hovering = false

        var body: some View {
            configuration.label
                .labelStyle(.iconOnly)
                .font(.system(size: 18, weight: .semibold))
                .foregroundStyle(lit == nil ? glyph : .white)
                .opacity(enabled || lit != nil ? 1 : 0.35)
                .frame(width: transportKeyDiameter, height: transportKeyDiameter)
                .background(Circle().fill(lit ?? .white.opacity(highlight)))
                .contentShape(Circle())
                .onHover { hovering = $0 }
        }

        private var highlight: Double {
            guard enabled else { return 0 }
            if configuration.isPressed { return 0.18 }
            return hovering ? 0.1 : 0
        }
    }
}

extension View {
    func transportKey(glyph: Color = .white, lit: Color? = nil) -> some View {
        buttonStyle(TransportKey(glyph: glyph, lit: lit))
    }
}

struct StopKey: View {
    let rolling: Bool
    @Environment(EngineModel.self) private var model

    var body: some View {
        Button { model.confirmingStop = true } label: {
            Label { Text("Stop") } icon: { TransportGlyph.stop }
        }
            .transportKey()
            .disabled(!rolling)
            .help("Stop recording")
    }
}

struct PauseKey: View {
    let snapshot: Snapshot
    let rolling: Bool
    @Environment(EngineModel.self) private var model

    private var paused: Bool { snapshot.transport == .paused }

    var body: some View {
        Button { model.togglePause() } label: {
            Label { Text(paused ? "Resume" : "Pause") } icon: { TransportGlyph.pause }
        }
            .transportKey(lit: paused ? .orange : nil)
            .disabled(!rolling)
            .help(paused ? "Resume recording" : "Pause recording")
    }
}

struct RecordKey: View {
    let snapshot: Snapshot
    @Environment(EngineModel.self) private var model

    /// Bright while recording, and still lit but dim while paused.
    private var lit: Color? {
        switch snapshot.transport {
        case .recording: Pro.record
        case .paused: Color(red: 0.45, green: 0.1, blue: 0.09)
        case .idle, .playing: nil
        }
    }

    var body: some View {
        Button {
            if snapshot.transport == .idle { model.record() }
        } label: {
            Label { Text("Record") } icon: { TransportGlyph.record }
        }
        .transportKey(glyph: Pro.record, lit: lit)
        .disabled(lit == nil && (snapshot.transport != .idle || snapshot.input == nil))
            .help("Record the armed inputs")
    }
}

/// Moves the playhead in review.
struct SeekKey: View {
    let title: String
    let symbol: String
    let to: Seek
    @Environment(EngineModel.self) private var model

    var body: some View {
        Button(title, systemImage: symbol) { model.seek(to) }
            .transportKey()
            .help(title)
    }
}

struct PlayKey: View {
    let snapshot: Snapshot
    @Environment(EngineModel.self) private var model

    private var playing: Bool { snapshot.transport == .playing }

    var body: some View {
        Button(playing ? "Pause" : "Play", systemImage: playing ? "pause.fill" : "play.fill") { model.togglePlayback() }
            .transportKey(lit: playing ? Pro.play : nil)
            .help(playing ? "Pause" : "Play from the playhead")
    }
}

/// The clock's type, and how wide each of its characters is.
private let clockFont = Font.system(size: 30, weight: .thin, design: .monospaced)
private let clockAdvance = ("0" as NSString).size(
    withAttributes: [.font: NSFont.monospacedSystemFont(ofSize: 30, weight: .thin)]
).width

/// The clock and the recorder's settings, each value over a small
/// label, on a dark panel.
struct ControlDisplay: View {
    let engine: AppEngine?
    let snapshot: Snapshot

    private var armed: Int { snapshot.channels.filter(\.armed).count }

    /// Armed inputs while recording; the recording's tracks after.
    private var tracks: (Int, String) {
        if let review = snapshot.review {
            return (review.tracks.count, "TRACKS")
        }
        return (armed, "ARMED")
    }

    var body: some View {
        HStack(spacing: 0) {
            TimelineView(.animation(minimumInterval: 0.05)) { _ in
                clockField(clockText(engine?.clockMillis() ?? 0))
            }
            .frame(width: clockAdvance * 9 + 20)
            divider
            field(rateText, "KHZ").frame(width: 58)
            divider
            field("\(tracks.0)", tracks.1).frame(width: 58)
            divider
            field(mode.0, "MODE", ink: mode.1).frame(width: 74)
        }
        .frame(height: 48)
        .padding(.horizontal, 6)
        .background(displayFill, in: RoundedRectangle(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(.white.opacity(0.06), lineWidth: 1))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(accessibilityText)
    }

    private func field(_ value: String, _ label: String, size: CGFloat = 15, ink: Color = displayInk) -> some View {
        VStack(spacing: 0) {
            Text(value)
                .font(.system(size: size, weight: .medium, design: .monospaced))
                .foregroundStyle(ink)
                .lineLimit(1)
            Text(label)
                .font(.system(size: 8, weight: .semibold))
                .tracking(0.6)
                .foregroundStyle(displayLabel)
        }
    }

    /// Leading zeros dimmed, with each unit's label under its digits.
    private func clockField(_ time: String) -> some View {
        let lead = time.prefix { "0:".contains($0) }.count
        let dim = min(lead, time.count - 3)
        let hours = time.count - 8
        return VStack(spacing: -2) {
            Text("\(Text(time.prefix(dim)).foregroundStyle(Pro.lcdDim))\(Text(time.dropFirst(dim)).foregroundStyle(displayInk))")
                .font(clockFont)
                .lineLimit(1)
            HStack(spacing: 0) {
                clockLabel("HR", over: hours)
                clockLabel("", over: 1)
                clockLabel("MIN", over: 2)
                clockLabel("", over: 1)
                clockLabel("SEC", over: 2)
                clockLabel("", over: 2)
            }
        }
    }

    private func clockLabel(_ label: String, over digits: Int) -> some View {
        Text(label)
            .font(.system(size: 8, weight: .semibold))
            .tracking(0.6)
            .foregroundStyle(displayLabel)
            .frame(width: clockAdvance * CGFloat(digits))
    }

    private var divider: some View {
        Rectangle().fill(.white.opacity(0.08)).frame(width: 1, height: 28)
    }

    private var mode: (String, Color) {
        switch snapshot.transport {
        case .recording: ("REC", Color(red: 1, green: 0.3, blue: 0.25))
        case .paused: ("PAUSE", .orange)
        case .playing: ("PLAY", .green)
        case .idle: (snapshot.review != nil ? "STOP" : "READY", displayInk)
        }
    }

    private var rateText: String {
        guard let rate = snapshot.sampleRate ?? snapshot.review?.sampleRate else { return "–" }
        return rate % 1000 == 0 ? "\(rate / 1000)" : String(format: "%.1f", Double(rate) / 1000)
    }

    private var accessibilityText: String {
        "\(longClock((engine?.clockMillis() ?? 0) / 1000)), \(mode.0.lowercased()), \(tracks.0) \(tracks.1.lowercased())"
    }
}

/// `0:00:12.3`: hours, minutes, seconds and tenths.
func clockText(_ millis: UInt64) -> String {
    let secs = millis / 1000
    return String(format: "%d:%02d:%02d.%d", secs / 3600, secs / 60 % 60, secs % 60, millis % 1000 / 100)
}
