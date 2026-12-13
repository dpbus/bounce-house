import SwiftUI

let headerWidth: CGFloat = 250
private let rulerHeight: CGFloat = 30
private let columnWidth: CGFloat = 2
private let meterWidth: CGFloat = 64
/// Rows at least this tall put the record-arm key and meter on a line
/// under the name.
private let twoLineHeight: CGFloat = 46
private let nameInset: CGFloat = 44

private let separator = Color.black.opacity(0.7)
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
    let seek: (UInt64) -> Void
    let rename: (String, String) -> Void
    let zoom: LaneZoom

    @State private var frames = FrameSource()
    @State private var laneWidth: CGFloat = 0
    /// The span in review, or the window's seconds live, as a pinch
    /// began.
    @State private var pinchStart: Double?

    private var rows: [Channel] { snapshot.review?.tracks ?? snapshot.channels }
    private var heights: [CGFloat] { rows.map { zoom.height(of: $0.index) } }

    /// The stretch of the recording in view, in milliseconds.
    private var stretch: ClosedRange<UInt64>? {
        guard let length = snapshot.review?.lengthMillis else { return nil }
        let start = UInt64(zoom.start * Double(length))
        let end = UInt64((zoom.start + zoom.span) * Double(length))
        return start...max(end, start + 1)
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 0) {
                rulerCorner
                    .frame(width: headerWidth, height: rulerHeight)
                    .background(Pro.ruler)
                Rectangle().fill(separator).frame(width: 1)
                TakeRuler(engine: engine, frames: frames, snapshot: snapshot, stretch: stretch, rename: rename)
                    .onTapGesture { seek(toX: $0.x) }
            }
            .frame(height: rulerHeight)
            Rectangle().fill(separator).frame(height: 1)
            ScrollView(.vertical) {
                ZStack(alignment: .topLeading) {
                    TrackCanvas(engine: engine, frames: frames, snapshot: snapshot, rows: rows, stretch: stretch, heights: heights)
                        .frame(height: heights.reduce(0, +))
                        .onTapGesture { seek(toX: $0.x - headerWidth - 1) }
                    VStack(spacing: 0) {
                        ForEach(rows, id: \.index) { channel in
                            TrackHeader(
                                channel: channel, armable: snapshot.review == nil, rolling: rolling,
                                twoLines: zoom.height(of: channel.index) >= twoLineHeight
                            ) {
                                toggleArmed(channel.index)
                            }
                            .frame(width: headerWidth, height: zoom.height(of: channel.index))
                            .overlay(alignment: .bottom) {
                                RowResizer(channel: channel, zoom: zoom)
                            }
                        }
                    }
                }
            }
            .scrollIndicators(.automatic)
            .background {
                HStack(spacing: 0) {
                    Pro.header.frame(width: headerWidth)
                    separator.frame(width: 1)
                    Pro.lane
                }
            }
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.width - headerWidth - 1 } action: { laneWidth = $0 }
        .simultaneousGesture(pinch)
        .background(ScrollCatcher(leftInset: headerWidth + 1, scrolled: scrolled))
    }

    /// Moves the playhead to where `x` falls along the lanes, in review.
    private func seek(toX x: CGFloat) {
        guard let stretch else { return }
        let drawn = CGFloat(columns(for: laneWidth)) * columnWidth
        guard drawn > 0, x >= 0 else { return }
        let span = CGFloat(stretch.upperBound - stretch.lowerBound)
        seek(stretch.lowerBound + UInt64(min(x / drawn, 1) * span))
    }

    /// Spreading two fingers zooms in on where they started: along the
    /// recording, or live, how far back the lanes reach.
    private var pinch: some Gesture {
        MagnifyGesture()
            .onChanged { value in
                let scale = 1 / max(value.magnification, 0.05)
                if let length = snapshot.review?.lengthMillis {
                    let before = pinchStart ?? zoom.span
                    pinchStart = before
                    zoom.zoom(by: before * scale / zoom.span, around: laneAnchor(value.startLocation.x), length: length)
                } else if let window = snapshot.waveformWindowSecs {
                    let before = pinchStart ?? Double(window)
                    pinchStart = before
                    let secs = UInt64((before * scale).rounded())
                    if secs != window {
                        setWindow(secs)
                    }
                }
            }
            .onEnded { _ in pinchStart = nil }
    }

    /// A sideways swipe or shift-scroll pans a zoomed-in recording;
    /// option-scroll zooms. Says whether it took the scroll.
    private func scrolled(_ scroll: LaneScroll) -> Bool {
        guard laneWidth > 0 else { return false }
        switch scroll {
        case .sideways(let points):
            guard snapshot.review != nil, !zoom.fitsAll else { return false }
            zoom.pan(by: -points / laneWidth)
        case .zoom(let points, let x):
            if let length = snapshot.review?.lengthMillis {
                zoom.zoom(by: exp(points / 200), around: laneAnchor(x), length: length)
            } else if let window = snapshot.waveformWindowSecs {
                let target = Double(window) * exp(points / 200)
                setWindow(points > 0 ? max(UInt64(target.rounded(.up)), window + 1) : min(UInt64(target), window - 1))
            } else {
                return false
            }
        }
        return true
    }

    private func laneAnchor(_ x: CGFloat) -> Double {
        guard laneWidth > 0 else { return 0.5 }
        return min(max((x - headerWidth - 1) / laneWidth, 0), 1)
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
            }
        }
        .padding(.horizontal, 10)
    }
}

/// What the lanes span: the inputs' recent past, or a stretch of the
/// recording once it's done, in milliseconds.
enum LaneSpan {
    case live(windowSecs: UInt64)
    case stretch(ClosedRange<UInt64>)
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
    private var stretch: ClosedRange<UInt64>?
    private var frame: TrackFrame?

    func frame(
        from engine: AppEngine, snapshot: Snapshot, stretch: ClosedRange<UInt64>?,
        columns: UInt32, at date: Date
    ) -> TrackFrame? {
        if let stretch {
            if columns != self.columns || snapshot != self.snapshot || stretch != self.stretch {
                frame = engine.reviewTracks(
                    columns: columns, startMillis: stretch.lowerBound, endMillis: stretch.upperBound
                ).map {
                    TrackFrame(span: .stretch(stretch), lanes: $0.lanes, markers: $0.markers, takes: $0.takes)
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
        self.stretch = stretch
        return frame
    }
}

/// Where the ruler marks fall along `width`: seconds ago live, about
/// every 80 points of a recording in review. The lanes' grid lines run
/// down from the same places.
private func rulerMarks(_ span: LaneSpan, width: CGFloat) -> [(x: CGFloat, label: String)] {
    switch span {
    case .live(let window):
        let step = max(window / 5, 1)
        return (1...4).map { i in
            let ago = step * UInt64(i)
            return (width * (1 - CGFloat(ago) / CGFloat(max(window, 1))), "−\(windowLabel(ago))")
        }
    case .stretch(let stretch):
        let from = CGFloat(stretch.lowerBound) / 1000
        let secs = CGFloat(stretch.upperBound - stretch.lowerBound) / 1000
        guard secs > 0, width > 0 else { return [] }
        let steps: [UInt64] = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600]
        let step = steps.first { width * CGFloat($0) / secs >= 80 } ?? 3600
        var marks: [(x: CGFloat, label: String)] = []
        var at = (UInt64(from) / step + 1) * step
        while CGFloat(at) < from + secs {
            marks.append((width * (CGFloat(at) - from) / secs, clock(at)))
            at += step
        }
        return marks
    }
}

/// Where the playhead sits along `width`, in review, while it's in view.
private func playheadX(_ span: LaneSpan?, millis: UInt64, width: CGFloat) -> CGFloat? {
    guard case .stretch(let stretch)? = span, stretch.contains(millis) else { return nil }
    let into = CGFloat(millis - stretch.lowerBound)
    return width * into / CGFloat(stretch.upperBound - stretch.lowerBound)
}

private func columns(for laneWidth: CGFloat) -> UInt32 {
    UInt32(max(laneWidth, 0) / columnWidth)
}

struct TrackHeader: View {
    let channel: Channel
    let armable: Bool
    let rolling: Bool
    let twoLines: Bool
    let toggle: () -> Void

    var body: some View {
        if twoLines {
            HStack(spacing: 10) {
                number
                VStack(alignment: .leading, spacing: 0) {
                    name.frame(height: 20)
                    HStack(spacing: 6) {
                        if armable { armButton }
                        Spacer()
                    }
                    .frame(height: 20)
                }
            }
            .padding(.leading, 10)
        } else {
            HStack(spacing: 10) {
                number
                name
                Spacer(minLength: 4)
                if armable { armButton }
                Color.clear.frame(width: meterWidth)
            }
            .padding(.horizontal, 10)
        }
    }

    private var number: some View {
        Text("\(channel.number)")
            .font(.system(size: 13).monospacedDigit())
            .foregroundStyle(.secondary)
            .frame(width: 24, alignment: .trailing)
    }

    private var name: some View {
        Text(channel.label ?? "Input \(channel.number)")
            .font(.system(size: 14, weight: .medium))
            .lineLimit(1)
            .foregroundStyle(channel.armed || !armable ? .primary : .secondary)
    }

    private var armButton: some View {
        Button(action: toggle) {
                Text("R")
                    .font(.system(size: 11, weight: .semibold))
                    .frame(width: 20, height: 18)
                    .foregroundStyle(channel.armed ? Color.white : Pro.controlInk)
                    .background(
                        channel.armed ? Pro.record : Pro.control,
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
    let stretch: ClosedRange<UInt64>?
    let heights: [CGFloat]

    private var reviewing: Bool { snapshot.review != nil }

    var body: some View {
        TimelineView(.animation) { frame in
            let meters = engine.meters()
            let playhead = reviewing ? engine.clockMillis() : 0
            Canvas { [date = frame.date] context, size in
                let columns = columns(for: size.width - headerWidth - 1)
                let tracks = frames.frame(from: engine, snapshot: snapshot, stretch: stretch, columns: columns, at: date)
                let drawn = CGFloat(columns) * columnWidth
                if let span = tracks?.span {
                    for mark in rulerMarks(span, width: drawn) {
                        let line = CGRect(x: headerWidth + 1 + mark.x, y: 0, width: 1, height: size.height)
                        context.fill(Path(line), with: .color(Pro.grid))
                    }
                }
                var top: CGFloat = 0
                for (row, channel) in rows.enumerated() {
                    let height = row < heights.count ? heights[row] : 60
                    let meter = row < meters.count ? meters[row] : Meter(level: 0, peakHold: 0)
                    let lane = tracks.flatMap { row < $0.lanes.count ? $0.lanes[row] : nil }
                    let rect = CGRect(x: 0, y: top, width: size.width, height: height)
                    drawRow(channel, meter, lane, in: rect, on: &context)
                    top += height
                }
                guard let tracks else { return }
                drawMarkers(tracks.markers, height: size.height, on: &context)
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

    /// The header's meter, the row's dividing line, and its lane. The
    /// backgrounds and grid are drawn under every row first.
    private func drawRow(
        _ channel: Channel, _ meter: Meter, _ lane: Lane?,
        in rect: CGRect, on context: inout GraphicsContext
    ) {
        let (top, width, rowHeight) = (rect.minY, rect.width, rect.height)
        let laneRect = CGRect(x: headerWidth + 1, y: top, width: width - headerWidth - 1, height: rowHeight)
        let lit = channel.armed || reviewing
        context.fill(Path(CGRect(x: 0, y: top + rowHeight - 1, width: width, height: 1)), with: .color(Pro.rowLine))

        let meterRect = meterRect(in: rect)
        var strip = context
        strip.opacity = lit ? 1 : 0.5
        drawMeter(meter, in: meterRect, on: &strip)

        if let lane {
            drawLane(lane, region: region(for: channel), in: laneRect.insetBy(dx: 0, dy: 3), on: &context)
        }
    }

    /// Under the name, after the record-arm key, on a tall row; at the
    /// header's end on a short one. Matches `TrackHeader`'s layout.
    private func meterRect(in row: CGRect) -> CGRect {
        guard row.height >= twoLineHeight else {
            return CGRect(x: headerWidth - 10 - meterWidth, y: row.midY - 3, width: meterWidth, height: 6)
        }
        let x = nameInset + (reviewing ? 0 : 26)
        return CGRect(x: x, y: row.midY + 6, width: headerWidth - 14 - x, height: 8)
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
        let count = min(lane.levels.count, lane.recorded.count)
        let recorded = { (column: Int) in armed && lane.recorded[column] }
        for run in runs(count, where: recorded) {
            let region = CGRect(
                x: rect.minX + CGFloat(run.lowerBound) * columnWidth, y: rect.minY,
                width: CGFloat(run.count) * columnWidth, height: rect.height
            )
            let shape = Path(roundedRect: region, cornerRadius: 4)
            context.fill(shape, with: .color((color ?? .red).opacity(0.55)))
            context.stroke(shape, with: .color((color ?? .red).opacity(0.9)), lineWidth: 1)
        }
        let heard = { (column: Int) in lane.levels[column] >= 0 }
        var recordedWave = Path()
        var listeningWave = Path()
        for run in runs(count, where: heard) {
            for part in runs(in: run, where: recorded) {
                recordedWave.addPath(wave(lane.levels, part, in: rect))
            }
            for part in runs(in: run, where: { !recorded($0) }) {
                listeningWave.addPath(wave(lane.levels, part, in: rect))
            }
        }
        context.fill(listeningWave, with: .color(.white.opacity(armed ? 0.4 : 0.18)))
        context.fill(recordedWave, with: .color(.white.opacity(0.9)))
    }

    /// The outline of `columns` of a lane, curved through each column's
    /// level and mirrored about the middle.
    private func wave(_ levels: [Float], _ columns: Range<Int>, in rect: CGRect) -> Path {
        let reach = rect.height / 2 - 2
        let points = [columns.lowerBound] + Array(columns) + [columns.upperBound - 1]
        let xs = [rect.minX + CGFloat(columns.lowerBound) * columnWidth]
            + columns.map { rect.minX + (CGFloat($0) + 0.5) * columnWidth }
            + [rect.minX + CGFloat(columns.upperBound) * columnWidth]
        let halves = points.map { max(reach * meterFraction(levels[$0]), 0.5) }
        var path = Path()
        path.move(to: CGPoint(x: xs[0], y: rect.midY - halves[0]))
        curve(&path, through: zip(xs, halves).map { CGPoint(x: $0, y: rect.midY - $1) })
        curve(&path, through: zip(xs, halves).reversed().map { CGPoint(x: $0, y: rect.midY + $1) })
        path.closeSubpath()
        return path
    }

    /// Smooths through `points` by curving to each midpoint, with the
    /// point itself as the control.
    private func curve(_ path: inout Path, through points: [CGPoint]) {
        guard let first = points.first else { return }
        path.addLine(to: first)
        for (point, next) in zip(points, points.dropFirst()) {
            path.addQuadCurve(
                to: CGPoint(x: (point.x + next.x) / 2, y: (point.y + next.y) / 2),
                control: point
            )
        }
        if let last = points.last {
            path.addLine(to: last)
        }
    }

    private func runs(_ count: Int, where test: (Int) -> Bool) -> [Range<Int>] {
        runs(in: 0..<count, where: test)
    }

    /// The stretches of `columns` that pass `test`.
    private func runs(in columns: Range<Int>, where test: (Int) -> Bool) -> [Range<Int>] {
        var found: [Range<Int>] = []
        var start: Int?
        for column in columns {
            if test(column) {
                start = start ?? column
            } else if let from = start {
                found.append(from..<column)
                start = nil
            }
        }
        if let from = start {
            found.append(from..<columns.upperBound)
        }
        return found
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
    let stretch: ClosedRange<UInt64>?
    let rename: (String, String) -> Void
    @State private var takeBlocks = DrawnTakes()
    @State private var renaming: DrawnTakes.Block?

    var body: some View {
        TimelineView(.animation) { frame in
            let playhead = snapshot.review != nil ? engine.clockMillis() : 0
            Canvas { [date = frame.date] context, size in
                context.fill(Path(CGRect(origin: .zero, size: size)), with: .color(Pro.ruler))
                let columns = columns(for: size.width)
                guard let tracks = frames.frame(
                    from: engine, snapshot: snapshot, stretch: stretch, columns: columns, at: date
                ) else { return }
                let drawn = CGFloat(columns) * columnWidth
                for mark in rulerMarks(tracks.span, width: drawn) {
                    context.fill(Path(CGRect(x: mark.x, y: size.height - 7, width: 1, height: 7)), with: .color(.white.opacity(0.28)))
                    context.draw(
                        Text(mark.label).font(.system(size: 10).monospacedDigit()).foregroundStyle(Pro.rulerInk),
                        at: CGPoint(x: mark.x + 3, y: size.height - 2), anchor: .bottomLeading
                    )
                }
                takeBlocks.blocks = drawTakes(tracks.takes, in: size, on: &context)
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
        .simultaneousGesture(SpatialTapGesture(count: 2).onEnded { tap in
            renaming = takeBlocks.blocks.last { $0.rect.contains(tap.location) }
        })
        .popover(item: $renaming, attachmentAnchor: .rect(.rect(renaming?.rect ?? .zero)), arrowEdge: .bottom) { block in
            TakeNamer(name: block.name) { rename(block.id, $0) }
        }
    }

    private func drawTakes(_ takes: [TakeSpan], in size: CGSize, on context: inout GraphicsContext) -> [DrawnTakes.Block] {
        takes.map { take in
            DrawnTakes.Block(id: take.id, name: take.name, rect: drawTake(take, in: size, on: &context))
        }
    }

    private func drawTake(_ take: TakeSpan, in size: CGSize, on context: inout GraphicsContext) -> CGRect {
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
        return block
    }

    private func bounceSuffix(_ bounce: Bounce) -> String {
        switch bounce {
        case .pending, .bouncing: " · bouncing"
        case .done: ""
        case .failed: " · bounce failed"
        }
    }
}

/// Where the ruler last drew each take, to find the one double-clicked.
/// A plain class, so drawing it doesn't redraw the view.
private final class DrawnTakes {
    struct Block: Identifiable {
        let id: String
        let name: String
        let rect: CGRect
    }

    var blocks: [Block] = []
}

/// The lower edge of a track's header: drag it to make the track taller
/// or shorter, command-drag to size every track, or shift-drag to put
/// every track back to the shared height.
private struct RowResizer: View {
    let channel: Channel
    let zoom: LaneZoom
    @State private var dragStart: CGFloat?

    private var name: String { channel.label ?? "Input \(channel.number)" }

    var body: some View {
        Color.clear
            .frame(height: 6)
            .contentShape(Rectangle())
            .pointerStyle(.frameResize(position: .bottom))
            .gesture(
                DragGesture(minimumDistance: 1, coordinateSpace: .global)
                    .onChanged { drag in
                        let from = dragStart ?? zoom.height(of: channel.index)
                        dragStart = from
                        let height = from + drag.translation.height
                        let keys = NSEvent.modifierFlags
                        if keys.contains(.shift) {
                            zoom.forgetTrackHeights()
                        } else if keys.contains(.command) {
                            zoom.resizeAll(to: height)
                        } else {
                            zoom.resize(channel.index, to: height)
                        }
                    }
                    .onEnded { _ in dragStart = nil }
            )
            .accessibilityElement()
            .accessibilityLabel("Height of \(name)")
            .accessibilityValue("\(Int(zoom.height(of: channel.index))) points")
            .accessibilityAdjustableAction { direction in
                let step: CGFloat = direction == .increment ? 12 : -12
                zoom.resize(channel.index, to: zoom.height(of: channel.index) + step)
            }
    }
}
