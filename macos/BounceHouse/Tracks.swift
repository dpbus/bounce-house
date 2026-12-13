import SwiftUI

let headerWidth: CGFloat = 250
private let rowHeight: CGFloat = 52
private let rulerHeight: CGFloat = 30
private let columnWidth: CGFloat = 2
private let meterWidth: CGFloat = 64

private let headerFill = Color(white: 0.19)
private let laneFill = Color(white: 0.13)
private let laneFillAlternate = Color(white: 0.145)
private let separator = Color.black.opacity(0.5)
private let recordingRegion = Color.red
private let recordedRegion = Color(red: 0.25, green: 0.47, blue: 0.85)

/// One row per input: its header (number, name, record-arm, meter) and a
/// lane of its waveform, under a ruler of the takes in view. Live, the
/// lanes scroll through the inputs' recent past; once recorded, they
/// hold the whole recording, with a playhead to click anywhere along.
/// Everything that moves is drawn by two canvases; the controls on top
/// of them never redraw per frame.
struct TracksView: View {
    let engine: AppEngine
    let snapshot: Snapshot
    let rolling: Bool
    let toggleArmed: (UInt16) -> Void
    let setWindow: (UInt64) -> Void
    let windows: [UInt64]
    let seek: (UInt64) -> Void

    @State private var frames = FrameSource()
    @State private var laneWidth: CGFloat = 0

    private var rows: [Channel] { snapshot.review?.tracks ?? snapshot.channels }

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 0) {
                rulerCorner
                    .frame(width: headerWidth, height: rulerHeight)
                    .background(headerFill)
                Rectangle().fill(separator).frame(width: 1)
                TakeRuler(engine: engine, frames: frames, snapshot: snapshot)
                    .onTapGesture { seek(toX: $0.x) }
            }
            .frame(height: rulerHeight)
            Rectangle().fill(separator).frame(height: 1)
            ScrollView(.vertical) {
                ZStack(alignment: .topLeading) {
                    TrackCanvas(engine: engine, frames: frames, snapshot: snapshot, rows: rows)
                        .frame(height: CGFloat(rows.count) * rowHeight)
                        .onTapGesture { seek(toX: $0.x - headerWidth - 1) }
                    VStack(spacing: 0) {
                        ForEach(rows, id: \.index) { channel in
                            TrackHeader(channel: channel, armable: snapshot.review == nil, rolling: rolling) {
                                toggleArmed(channel.index)
                            }
                            .frame(width: headerWidth, height: rowHeight)
                        }
                    }
                }
            }
            .scrollIndicators(.automatic)
            .background(laneFill)
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.width - headerWidth - 1 } action: { laneWidth = $0 }
    }

    /// Moves the playhead to where `x` falls along the lanes, in review.
    private func seek(toX x: CGFloat) {
        guard let review = snapshot.review else { return }
        let drawn = CGFloat(columns(for: laneWidth)) * columnWidth
        guard drawn > 0, x >= 0 else { return }
        seek(UInt64(min(x / drawn, 1) * CGFloat(review.lengthMillis)))
    }

    private var rulerCorner: some View {
        HStack {
            Text("Takes").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
            Spacer()
            if let review = snapshot.review {
                if review.waveformFailed {
                    Text("A track couldn't be read")
                        .font(.caption).foregroundStyle(.secondary)
                } else if let percent = review.buildingPercent {
                    Text("Reading waveforms \(percent)%")
                        .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                }
            } else if let window = snapshot.waveformWindowSecs {
                Menu {
                    ForEach(windows, id: \.self) { secs in
                        Button(windowLabel(secs)) { setWindow(secs) }
                    }
                } label: {
                    Label(windowLabel(window), systemImage: "arrow.left.and.right")
                        .font(.caption.monospacedDigit())
                }
                .menuStyle(.borderlessButton)
                .fixedSize()
                .help("How far back the lanes reach")
                .accessibilityLabel("Lanes show the last \(windowLabel(window))")
            }
        }
        .padding(.horizontal, 10)
    }
}

/// What the lanes span: the inputs' recent past, or the whole
/// recording once it's done.
enum LaneSpan {
    case live(windowSecs: UInt64)
    case whole(lengthMillis: UInt64)
}

/// Everything the canvases draw from the engine for one frame.
struct TrackFrame {
    let span: LaneSpan
    let lanes: [Lane]
    let markers: [WaveMarker]
    let takes: [TakeSpan]
}

/// Fetches the lanes for both canvases: live ones once per frame, and a
/// recording's only when it or the width changes, since they only change
/// then.
final class FrameSource: @unchecked Sendable {
    private var date: Date?
    private var columns: UInt32 = 0
    private var snapshot: Snapshot?
    private var frame: TrackFrame?

    func frame(from engine: AppEngine, snapshot: Snapshot, columns: UInt32, at date: Date) -> TrackFrame? {
        if let review = snapshot.review {
            if columns != self.columns || snapshot != self.snapshot {
                frame = engine.reviewTracks(columns: columns).map {
                    TrackFrame(span: .whole(lengthMillis: review.lengthMillis), lanes: $0.lanes, markers: $0.markers, takes: $0.takes)
                }
            }
        } else if date != self.date || columns != self.columns || self.snapshot?.review != nil {
            frame = engine.liveTracks(columns: columns).map {
                TrackFrame(span: .live(windowSecs: $0.windowSecs), lanes: $0.lanes, markers: $0.markers, takes: $0.takes)
            }
        }
        self.date = date
        self.columns = columns
        self.snapshot = snapshot
        return frame
    }
}

/// Where the playhead sits along `width`, in review.
private func playheadX(_ span: LaneSpan?, millis: UInt64, width: CGFloat) -> CGFloat? {
    guard case .whole(let length)? = span, length > 0 else { return nil }
    return width * CGFloat(min(millis, length)) / CGFloat(length)
}

private func columns(for laneWidth: CGFloat) -> UInt32 {
    UInt32(max(laneWidth, 0) / columnWidth)
}

struct TrackHeader: View {
    let channel: Channel
    let armable: Bool
    let rolling: Bool
    let toggle: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            Text("\(channel.number)")
                .font(.system(.callout, design: .rounded).monospacedDigit())
                .foregroundStyle(.secondary)
                .frame(width: 24, alignment: .trailing)
            Text(channel.label ?? "Input \(channel.number)")
                .lineLimit(1)
                .foregroundStyle(channel.armed || !armable ? .primary : .secondary)
            Spacer(minLength: 4)
            if armable {
                armButton
            }
            Color.clear.frame(width: meterWidth)
        }
        .padding(.horizontal, 10)
    }

    private var armButton: some View {
        Button(action: toggle) {
                Text("R")
                    .font(.system(size: 11, weight: .heavy, design: .rounded))
                    .frame(width: 22, height: 18)
                    .foregroundStyle(channel.armed ? Color.white : Color.secondary)
                    .background(
                        channel.armed ? Color.red : Color.white.opacity(0.08),
                        in: RoundedRectangle(cornerRadius: 4)
                    )
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(rolling)
            .help(rolling ? "Can't change while recording" : (channel.armed ? "Disarm" : "Arm for recording"))
            .accessibilityLabel("Record-arm \(channel.label ?? "input \(channel.number)")")
            .accessibilityValue(channel.armed ? "Armed" : "Not armed")
    }
}

/// The rows' backgrounds, their meters, and their lanes.
private struct TrackCanvas: View {
    let engine: AppEngine
    let frames: FrameSource
    let snapshot: Snapshot
    let rows: [Channel]

    private var reviewing: Bool { snapshot.review != nil }

    var body: some View {
        TimelineView(.animation) { frame in
            let meters = engine.meters()
            let playhead = reviewing ? engine.clockMillis() : 0
            Canvas { [date = frame.date] context, size in
                let columns = columns(for: size.width - headerWidth - 1)
                let tracks = frames.frame(from: engine, snapshot: snapshot, columns: columns, at: date)
                for (row, channel) in rows.enumerated() {
                    let top = CGFloat(row) * rowHeight
                    let meter = row < meters.count ? meters[row] : Meter(level: 0, peakHold: 0)
                    let lane = tracks.flatMap { row < $0.lanes.count ? $0.lanes[row] : nil }
                    drawRow(row, channel, meter, lane, top: top, width: size.width, on: &context)
                }
                guard let tracks else { return }
                drawMarkers(tracks.markers, height: size.height, on: &context)
                let drawn = CGFloat(columns) * columnWidth
                if let x = playheadX(tracks.span, millis: playhead, width: drawn) {
                    let line = CGRect(x: headerWidth + 1 + x - 0.5, y: 0, width: 1, height: size.height)
                    context.fill(Path(line), with: .color(.white.opacity(0.9)))
                }
            }
        }
        .accessibilityHidden(true)
    }

    /// Live, only the armed inputs record; a recording's tracks all were.
    private func region(for channel: Channel) -> Color? {
        if reviewing { return recordedRegion }
        return channel.armed ? recordingRegion : nil
    }

    private func drawRow(
        _ row: Int, _ channel: Channel, _ meter: Meter, _ lane: Lane?,
        top: CGFloat, width: CGFloat, on context: inout GraphicsContext
    ) {
        let header = CGRect(x: 0, y: top, width: headerWidth, height: rowHeight)
        let laneRect = CGRect(x: headerWidth + 1, y: top, width: width - headerWidth - 1, height: rowHeight)
        let lit = channel.armed || reviewing
        context.fill(Path(header), with: .color(lit ? headerFill.opacity(1) : headerFill.opacity(0.85)))
        context.fill(Path(laneRect), with: .color(row.isMultiple(of: 2) ? laneFill : laneFillAlternate))
        context.fill(Path(CGRect(x: headerWidth, y: top, width: 1, height: rowHeight)), with: .color(separator))
        context.fill(Path(CGRect(x: 0, y: top + rowHeight - 1, width: width, height: 1)), with: .color(separator))

        let meterRect = CGRect(x: headerWidth - 10 - meterWidth, y: top + rowHeight / 2 - 3, width: meterWidth, height: 6)
        var strip = context
        strip.opacity = lit ? 1 : 0.5
        drawMeter(meter, in: meterRect, on: &strip)

        if let lane {
            drawLane(lane, region: region(for: channel), in: laneRect.insetBy(dx: 0, dy: 3), on: &context)
        }
    }

    private func drawMeter(_ meter: Meter, in rect: CGRect, on context: inout GraphicsContext) {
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

    /// Recorded stretches sit in a colored region, like a take being
    /// cut; what's only being listened to is drawn gray with no region.
    private func drawLane(_ lane: Lane, region color: Color?, in rect: CGRect, on context: inout GraphicsContext) {
        let armed = color != nil
        let middle = rect.midY
        let reach = rect.height / 2 - 2
        var recordedWave = Path()
        var listeningWave = Path()
        var regionStart: Int?
        for column in 0...lane.levels.count {
            let inRegion = armed && column < lane.recorded.count && lane.recorded[column]
            if inRegion, regionStart == nil {
                regionStart = column
            } else if !inRegion, let start = regionStart {
                let region = CGRect(
                    x: rect.minX + CGFloat(start) * columnWidth, y: rect.minY,
                    width: CGFloat(column - start) * columnWidth, height: rect.height
                )
                context.fill(Path(roundedRect: region, cornerRadius: 4), with: .color((color ?? .red).opacity(0.55)))
                context.stroke(Path(roundedRect: region, cornerRadius: 4), with: .color((color ?? .red).opacity(0.9)), lineWidth: 1)
                regionStart = nil
            }
            guard column < lane.levels.count, lane.levels[column] >= 0 else { continue }
            let half = max(reach * meterFraction(lane.levels[column]), 0.5)
            let bar = CGRect(x: rect.minX + CGFloat(column) * columnWidth, y: middle - half, width: columnWidth, height: half * 2)
            if inRegion {
                recordedWave.addRect(bar)
            } else {
                listeningWave.addRect(bar)
            }
        }
        context.fill(listeningWave, with: .color(.white.opacity(armed ? 0.4 : 0.18)))
        context.fill(recordedWave, with: .color(.white.opacity(0.9)))
    }

    private func drawMarkers(_ markers: [WaveMarker], height: CGFloat, on context: inout GraphicsContext) {
        for marker in markers {
            let x = headerWidth + 1 + CGFloat(marker.column) * columnWidth + columnWidth / 2
            let color = marker.takeColor.map(takeColor) ?? .gray
            context.fill(Path(CGRect(x: x - 0.5, y: 0, width: 1, height: height)), with: .color(color.opacity(0.8)))
        }
    }
}

/// Takes in view as labeled blocks over the lanes, with seconds-ago
/// ticks live, or times along the recording and the playhead in review.
private struct TakeRuler: View {
    let engine: AppEngine
    let frames: FrameSource
    let snapshot: Snapshot

    var body: some View {
        TimelineView(.animation) { frame in
            let playhead = snapshot.review != nil ? engine.clockMillis() : 0
            Canvas { [date = frame.date] context, size in
                context.fill(Path(CGRect(origin: .zero, size: size)), with: .color(headerFill))
                let columns = columns(for: size.width)
                guard let tracks = frames.frame(from: engine, snapshot: snapshot, columns: columns, at: date) else { return }
                let drawn = CGFloat(columns) * columnWidth
                switch tracks.span {
                case .live(let window): drawTicks(window: window, in: size, on: &context)
                case .whole(let length): drawTimes(length: length, width: drawn, height: size.height, on: &context)
                }
                for take in tracks.takes {
                    drawTake(take, in: size, on: &context)
                }
                if let x = playheadX(tracks.span, millis: playhead, width: drawn) {
                    var head = Path()
                    head.move(to: CGPoint(x: x - 6, y: 0))
                    head.addLine(to: CGPoint(x: x + 6, y: 0))
                    head.addLine(to: CGPoint(x: x, y: 9))
                    head.closeSubpath()
                    context.fill(head, with: .color(.white))
                    context.fill(Path(CGRect(x: x - 0.5, y: 0, width: 1, height: size.height)), with: .color(.white.opacity(0.9)))
                }
            }
        }
        .accessibilityHidden(true)
    }

    /// A tick every round stretch of time, about every 80 points.
    private func drawTimes(length: UInt64, width: CGFloat, height: CGFloat, on context: inout GraphicsContext) {
        let secs = CGFloat(length) / 1000
        guard secs > 0, width > 0 else { return }
        let steps: [UInt64] = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600]
        let step = steps.first { width * CGFloat($0) / secs >= 80 } ?? 3600
        var at = step
        while CGFloat(at) < secs {
            let x = width * CGFloat(at) / secs
            context.fill(Path(CGRect(x: x, y: height - 6, width: 1, height: 6)), with: .color(.white.opacity(0.3)))
            context.draw(
                Text(clock(at)).font(.system(size: 9).monospacedDigit()).foregroundStyle(.secondary),
                at: CGPoint(x: x + 3, y: height - 3), anchor: .bottomLeading
            )
            at += step
        }
    }

    private func drawTicks(window: UInt64, in size: CGSize, on context: inout GraphicsContext) {
        let step = window / 5
        for i in 1...4 {
            let secsAgo = step * UInt64(i)
            let x = size.width * (1 - CGFloat(secsAgo) / CGFloat(window))
            context.fill(Path(CGRect(x: x, y: size.height - 6, width: 1, height: 6)), with: .color(.white.opacity(0.3)))
            context.draw(
                Text("−\(windowLabel(secsAgo))").font(.system(size: 9).monospacedDigit()).foregroundStyle(.secondary),
                at: CGPoint(x: x + 3, y: size.height - 3), anchor: .bottomLeading
            )
        }
    }

    private func drawTake(_ take: TakeSpan, in size: CGSize, on context: inout GraphicsContext) {
        let start = CGFloat(take.startColumn) * columnWidth
        let end = CGFloat(take.endColumn + 1) * columnWidth
        let block = CGRect(x: start, y: 3, width: max(end - start, 2), height: size.height - 13)
        let color = takeColor(take.color)
        context.fill(Path(roundedRect: block, cornerRadius: 3), with: .color(color.opacity(0.85)))
        var label = context
        label.clip(to: Path(block.insetBy(dx: 4, dy: 0)))
        label.draw(
            Text("\(take.name)\(bounceSuffix(take.bounce))")
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(.black.opacity(0.85)),
            at: CGPoint(x: block.minX + 5, y: block.midY), anchor: .leading
        )
    }

    private func bounceSuffix(_ bounce: Bounce) -> String {
        switch bounce {
        case .pending, .bouncing: " · bouncing"
        case .done: ""
        case .failed: " · bounce failed"
        }
    }
}
