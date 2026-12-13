import SwiftUI

private let displayFill = Color(red: 0.11, green: 0.12, blue: 0.14)
private let displayInk = Color(white: 0.92)
private let displayLabel = Color(white: 0.5)

/// A transport key: a dark square that lights in `lit` while its mode
/// is on, like a console's.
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

        var body: some View {
            configuration.label
                .labelStyle(.iconOnly)
                .font(.system(size: 13, weight: .bold))
                .foregroundStyle(lit == nil ? glyph : .white)
                .opacity(enabled || lit != nil ? 1 : 0.3)
                .frame(width: 36, height: 26)
                .background(
                    RoundedRectangle(cornerRadius: 6)
                        .fill(lit ?? Color(white: configuration.isPressed ? 0.32 : 0.22))
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 6)
                        .strokeBorder(.black.opacity(0.4), lineWidth: 1)
                )
                .contentShape(Rectangle())
        }
    }
}

struct StopKey: View {
    let rolling: Bool
    @Environment(EngineModel.self) private var model

    var body: some View {
        Button("Stop", systemImage: "stop.fill") { model.confirmingStop = true }
            .buttonStyle(TransportKey())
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
        Button(paused ? "Resume" : "Pause", systemImage: "pause.fill") { model.togglePause() }
            .buttonStyle(TransportKey(lit: paused ? .orange : nil))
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
        case .recording: Color(red: 0.86, green: 0.16, blue: 0.13)
        case .paused: Color(red: 0.45, green: 0.1, blue: 0.09)
        case .idle, .playing: nil
        }
    }

    var body: some View {
        Button("Record", systemImage: "circle.fill") { model.record() }
            .buttonStyle(TransportKey(
                glyph: Color(red: 1, green: 0.27, blue: 0.23),
                lit: lit
            ))
            .disabled(snapshot.transport != .idle || snapshot.input == nil)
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
            .buttonStyle(TransportKey())
            .help(title)
    }
}

struct PlayKey: View {
    let snapshot: Snapshot
    @Environment(EngineModel.self) private var model

    private var playing: Bool { snapshot.transport == .playing }

    var body: some View {
        Button(playing ? "Pause" : "Play", systemImage: "play.fill") { model.togglePlayback() }
            .buttonStyle(TransportKey(lit: playing ? Color(red: 0.2, green: 0.62, blue: 0.3) : nil))
            .help(playing ? "Pause" : "Play from the playhead")
    }
}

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
                field(clockText(engine?.clockMillis() ?? 0), "HR   MIN   SEC", size: 22)
            }
            .frame(width: 150)
            divider
            field(rateText, "KHZ").frame(width: 58)
            divider
            field("\(tracks.0)", tracks.1).frame(width: 58)
            divider
            field(mode.0, "MODE", ink: mode.1).frame(width: 74)
        }
        .padding(.vertical, 3)
        .padding(.horizontal, 6)
        .background(displayFill, in: RoundedRectangle(cornerRadius: 8))
        .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(.white.opacity(0.08), lineWidth: 1))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(accessibilityText)
    }

    private func field(_ value: String, _ label: String, size: CGFloat = 15, ink: Color = displayInk) -> some View {
        VStack(spacing: 0) {
            Text(value)
                .font(.system(size: size, weight: .medium, design: .rounded).monospacedDigit())
                .foregroundStyle(ink)
                .lineLimit(1)
            Text(label)
                .font(.system(size: 8, weight: .semibold))
                .tracking(0.6)
                .foregroundStyle(displayLabel)
        }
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
