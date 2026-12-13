import SwiftUI

let headerWidth: CGFloat = 250
let rulerHeight: CGFloat = 40
/// The ruler's top band, for the time; the takes sit in the band under it.
private let timeBand: CGFloat = 16
private let columnWidth: CGFloat = 2
/// Columns fetched past the live view's right edge, kept out of sight
/// while their audio is still arriving.
private let unsettledColumns: UInt32 = 2
private let meterWidth: CGFloat = 64
/// Rows at least this tall put the meter on a line under the name.
private let twoLineHeight: CGFloat = 46
private let nameInset: CGFloat = 44

private let separator = Color.black.opacity(0.7)
/// A region's fill: a deep red while it records, blue once recorded.
private let recordingRegion = Color(.displayP3, red: 107 / 255, green: 34 / 255, blue: 29 / 255)
private let recordedRegion = Color(.displayP3, red: 69 / 255, green: 109 / 255, blue: 166 / 255)

/// One row per added input: its header (number, name, meter) and a lane
/// of its waveform, under a ruler of the takes in view. Live, the lanes
/// scroll through the inputs' recent past; once recorded, they
/// hold the whole recording, with a playhead to click anywhere along.
/// Everything that moves is drawn by two canvases; the controls on top
/// of them never redraw per frame.
struct TracksView: View {
    let engine: AppEngine
    let snapshot: Snapshot
    let rolling: Bool
    /// Opens the channels sheet, while they can still change.
    let addChannels: (() -> Void)?
    let remove: (UInt16) -> Void
    /// Deletes a recorded track, in review.
    let delete: (UInt16) -> Void
    let setLabel: (UInt16, String) -> Void
    let setWindow: (UInt64) -> Void
    let seek: (Seek) -> Void
    let zoom: LaneZoom

    @State private var frames = FrameSource()
    @State private var laneWidth: CGFloat = 0
    /// The track picked by clicking its header or lane, in review.
    @State private var selected: UInt16?
    @State private var hovered: UInt16?
    @State private var menus = MenuWatch()
    /// The span in review, or the window's seconds live, as a pinch
    /// began.
    @State private var pinchStart: Double?

    /// Live, an input is in the session once added, which arms it.
    private var rows: [Channel] { snapshot.review?.tracks ?? snapshot.channels.filter(\.armed) }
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
                    .background(Pro.header)
                    .paneEdge()
                Rectangle().fill(separator).frame(width: 1)
                TakeRuler(
                    engine: engine, frames: frames, snapshot: snapshot, stretch: stretch,
                    seekToX: seek(toX:), seekToSample: seek(toSample:)
                )
            }
            .frame(height: rulerHeight)
            Rectangle().fill(separator).frame(height: 1)
            ScrollView(.vertical) {
                ZStack(alignment: .topLeading) {
                    TrackCanvas(
                        engine: engine, frames: frames, snapshot: snapshot, rows: rows, stretch: stretch, heights: heights,
                        selected: snapshot.review == nil ? nil : selected
                    )
                    .frame(height: heights.reduce(0, +))
                    .onTapGesture { location in
                        seek(toX: location.x - headerWidth - 1)
                        select(track(at: location.y))
                    }
                    VStack(spacing: 0) {
                        ForEach(rows, id: \.index) { channel in
                            TrackHeader(
                                channel: channel,
                                editable: snapshot.review == nil && !rolling,
                                twoLines: zoom.height(of: channel.index) >= twoLineHeight,
                                remove: { remove(channel.index) },
                                delete: snapshot.review == nil ? nil : { delete(channel.index) },
                                rename: { setLabel(channel.index, $0) }
                            )
                            .frame(width: headerWidth, height: zoom.height(of: channel.index))
                            .simultaneousGesture(TapGesture().onEnded { select(channel.index) })
                            .onHover { inside in
                                if inside {
                                    hovered = channel.index
                                } else if hovered == channel.index {
                                    hovered = nil
                                }
                            }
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
        .onChange(of: snapshot.session) { selected = nil }
        .onAppear {
            menus.watch { select(hovered) } closed: {}
        }
        .onDisappear { menus.stop() }
        .simultaneousGesture(pinch)
        .background(ScrollCatcher(leftInset: headerWidth + 1, scrolled: scrolled))
    }

    /// Picks a track, in review; before recording there's nothing to
    /// pick one for.
    private func select(_ track: UInt16?) {
        if snapshot.review != nil, let track {
            selected = track
        }
    }

    /// The track whose row `y` falls in, down the lanes.
    private func track(at y: CGFloat) -> UInt16? {
        var bottom: CGFloat = 0
        for channel in rows {
            bottom += zoom.height(of: channel.index)
            if y < bottom {
                return channel.index
            }
        }
        return nil
    }

    /// Moves the playhead to where `x` falls along the lanes, in review.
    private func seek(toX x: CGFloat) {
        guard let stretch else { return }
        let drawn = CGFloat(columns(for: laneWidth)) * columnWidth
        guard drawn > 0, x >= 0 else { return }
        let span = CGFloat(stretch.upperBound - stretch.lowerBound)
        seek(.millis(millis: stretch.lowerBound + UInt64(min(x / drawn, 1) * span)))
    }

    private func seek(toSample sample: UInt64) {
        guard snapshot.review != nil else { return }
        seek(.sample(sample: sample))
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

    /// The + for new tracks, at the left over the headers.
    private var rulerCorner: some View {
        HStack {
            if let addChannels {
                Button("Add Channels", systemImage: "plus", action: addChannels)
                    .buttonStyle(HeaderKey())
                    .help("Add channels (C)")
            }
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
    /// How far left of their columns to draw the lanes, markers and
    /// takes, so the live view scrolls by less than a column.
    var shift: CGFloat = 0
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
            frame = engine.liveTracks(
                columns: columns + 1 + unsettledColumns, frameSecs: date.timeIntervalSinceReferenceDate
            ).map {
                TrackFrame(
                    span: .live(windowSecs: $0.windowSecs), shift: CGFloat($0.phase) * columnWidth,
                    lanes: $0.lanes, markers: $0.markers, takes: $0.takes
                )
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

/// Renamed in place or removed until recording starts, from its menu
/// or by double-clicking the name. Once recorded, its menu deletes it.
struct TrackHeader: View {
    let channel: Channel
    let editable: Bool
    let twoLines: Bool
    let remove: () -> Void
    let delete: (() -> Void)?
    let rename: (String) -> Void
    @State private var renaming = false
    @State private var deleting = false

    var body: some View {
        layout
            .contentShape(Rectangle())
            .contextMenu {
                if editable {
                    Button("Rename…") { renaming = true }
                    Button("Remove") { remove() }
                } else if delete != nil {
                    Button("Delete Track…") { deleting = true }
                }
            }
            .confirmationDialog("Delete \(quoted(title))?", isPresented: $deleting) {
                Button("Delete", role: .destructive) { delete?() }
            } message: {
                Text("Its recording moves to the Trash. Bounces already made keep it in their mix.")
            }
    }

    private var title: String {
        channel.label ?? "Input \(channel.number)"
    }

    @ViewBuilder
    private var layout: some View {
        if twoLines {
            HStack(spacing: 10) {
                number
                VStack(alignment: .leading, spacing: 0) {
                    name.frame(height: 20)
                    Color.clear.frame(height: 20)
                }
            }
            .padding(.horizontal, 10)
        } else {
            HStack(spacing: 10) {
                number
                name
                Spacer(minLength: 4)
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
        InlineName(
            shown: title, offered: channel.label ?? "",
            prompt: "Input \(channel.number)", editing: $renaming, editable: editable, commit: rename
        )
        .font(.system(size: 14, weight: .medium))
        .lineLimit(1)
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
    let selected: UInt16?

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
                    let source = reviewing ? row : Int(channel.index)
                    let meter = source < meters.count ? meters[source] : Meter(level: 0, peakHold: 0)
                    let lane = tracks.flatMap { source < $0.lanes.count ? $0.lanes[source] : nil }
                    let rect = CGRect(x: 0, y: top, width: size.width, height: height)
                    if channel.index == selected {
                        context.fill(Path(CGRect(x: 0, y: top, width: headerWidth, height: height)), with: .color(Pro.selected))
                        let lane = CGRect(x: headerWidth + 1, y: top, width: size.width - headerWidth - 1, height: height)
                        context.fill(Path(lane), with: .color(Pro.selectedLane))
                    }
                    drawRow(meter, lane, shift: tracks?.shift ?? 0, drawn: drawn, in: rect, on: &context)
                    top += height
                }
                guard let tracks else { return }
                drawMarkers(tracks.markers, shift: tracks.shift, drawn: drawn, height: size.height, on: context)
                if let x = playheadX(tracks.span, millis: playhead, width: drawn) {
                    let line = CGRect(x: headerWidth + 1 + x - 0.5, y: 0, width: 1, height: size.height)
                    context.fill(Path(line), with: .color(.white.opacity(0.9)))
                }
            }
        }
        .accessibilityHidden(true)
    }

    /// The header's meter, the row's dividing line, and its lane. The
    /// backgrounds and grid are drawn under every row first.
    private func drawRow(
        _ meter: Meter, _ lane: Lane?, shift: CGFloat, drawn: CGFloat, in rect: CGRect, on context: inout GraphicsContext
    ) {
        let (top, width, rowHeight) = (rect.minY, rect.width, rect.height)
        let laneRect = CGRect(x: headerWidth + 1, y: top, width: width - headerWidth - 1, height: rowHeight)
        context.fill(Path(CGRect(x: 0, y: top + rowHeight - 1, width: width, height: 1)), with: .color(Pro.rowLine))

        drawMeter(meter, in: meterRect(in: rect), on: &context)

        if let lane {
            var clipped = context
            clipped.clip(to: Path(CGRect(x: laneRect.minX, y: top, width: drawn, height: rowHeight)))
            drawLane(lane, in: laneRect.insetBy(dx: 0, dy: 3).offsetBy(dx: -shift, dy: 0), on: &clipped)
        }
    }

    /// Under the name on a tall row; at the header's end on a short one.
    /// Matches `TrackHeader`'s layout.
    private func meterRect(in row: CGRect) -> CGRect {
        guard row.height >= twoLineHeight else {
            return CGRect(x: headerWidth - 10 - meterWidth, y: row.midY - 3, width: meterWidth, height: 6)
        }
        let x = nameInset
        return CGRect(x: x, y: row.midY + 6, width: headerWidth - 14 - x, height: 8)
    }

    /// Recorded stretches sit in a colored region, like a take being
    /// cut; what's only being listened to is drawn gray with no region.
    private func drawLane(_ lane: Lane, in rect: CGRect, on context: inout GraphicsContext) {
        let fill = reviewing ? recordedRegion : recordingRegion
        let count = min(lane.levels.count, lane.recorded.count)
        let recorded = { (column: Int) in lane.recorded[column] }
        for run in runs(count, where: recorded) {
            let region = CGRect(
                x: rect.minX + CGFloat(run.lowerBound) * columnWidth, y: rect.minY,
                width: CGFloat(run.count) * columnWidth, height: rect.height
            )
            context.fill(Path(roundedRect: region, cornerRadius: 1), with: .color(fill))
            context.stroke(Path(roundedRect: region.insetBy(dx: 0.5, dy: 0.5), cornerRadius: 1), with: .color(.black), lineWidth: 1)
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
        context.fill(listeningWave, with: .color(.white.opacity(0.4)))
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

    private func drawMarkers(_ markers: [WaveMarker], shift: CGFloat, drawn: CGFloat, height: CGFloat, on context: GraphicsContext) {
        var context = context
        context.clip(to: Path(CGRect(x: headerWidth + 1, y: 0, width: drawn, height: height)))
        for marker in markers {
            let x = headerWidth + 1 + CGFloat(marker.column) * columnWidth - shift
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
    let seekToX: (CGFloat) -> Void
    let seekToSample: (UInt64) -> Void
    @State private var hits = RulerHits()
    /// Whether the drag under way caught the playhead, decided when it
    /// starts. Gesture state, so a cancelled drag clears it too.
    @GestureState private var grabbed: Bool?

    var body: some View {
        TimelineView(.animation) { frame in
            let playhead = snapshot.review != nil ? engine.clockMillis() : 0
            Canvas { [date = frame.date] context, size in
                context.fill(Path(CGRect(origin: .zero, size: size)), with: .color(Pro.lane))
                let columns = columns(for: size.width)
                guard let tracks = frames.frame(
                    from: engine, snapshot: snapshot, stretch: stretch, columns: columns, at: date
                ) else { return }
                let drawn = CGFloat(columns) * columnWidth
                drawTime(rulerMarks(tracks.span, width: drawn), width: size.width, on: &context)
                hits.takes = drawTakes(tracks.takes, shift: tracks.shift, drawn: drawn, in: size, on: context)
                hits.playheadX = playheadX(tracks.span, millis: playhead, width: drawn)
                hits.width = drawn
                if let x = hits.playheadX {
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
        .gesture(scrub)
        .onTapGesture { location in
            if let take = hits.takes.last(where: { $0.rect.contains(location) }) {
                seekToSample(take.start)
            } else {
                seekToX(location.x)
            }
        }
    }

    /// Dragging the playhead's handle moves it along with the pointer,
    /// kept within the lanes in view.
    private var scrub: some Gesture {
        DragGesture(minimumDistance: 2)
            .updating($grabbed) { value, grabbed, _ in
                if grabbed == nil {
                    grabbed = hits.playheadX.map { abs(value.startLocation.x - $0) <= handleReach } ?? false
                }
                if grabbed == true {
                    seekToX(min(max(value.location.x, 0), hits.width))
                }
            }
    }

    /// How far either side of the playhead a drag can start and still
    /// catch it: the handle's half-width and a little more.
    private let handleReach: CGFloat = 9

    /// The ruler: a tall tick at each time with its number beside
    /// it, short ones between, and a line under the band.
    private func drawTime(_ marks: [(x: CGFloat, label: String)], width: CGFloat, on context: inout GraphicsContext) {
        context.fill(Path(CGRect(x: 0, y: timeBand, width: width, height: 1)), with: .color(Pro.rowLine))
        if marks.count >= 2, case let step = abs(marks[1].x - marks[0].x) / 4, step >= 4 {
            var x = marks[0].x.truncatingRemainder(dividingBy: step * 4)
            while x < width {
                context.fill(Path(CGRect(x: x, y: timeBand - 4, width: 1, height: 4)), with: .color(.white.opacity(0.2)))
                x += step
            }
        }
        for mark in marks {
            context.fill(Path(CGRect(x: mark.x, y: 2, width: 1, height: timeBand - 2)), with: .color(.white.opacity(0.4)))
            context.draw(
                Text(mark.label).font(.system(size: 10).monospacedDigit()).foregroundStyle(Pro.rulerInk),
                at: CGPoint(x: mark.x + 4, y: 2), anchor: .topLeading
            )
        }
    }

    private func drawTakes(
        _ takes: [TakeSpan], shift: CGFloat, drawn: CGFloat, in size: CGSize, on context: GraphicsContext
    ) -> [RulerHits.Take] {
        var context = context
        context.clip(to: Path(CGRect(x: 0, y: 0, width: drawn, height: size.height)))
        return takes.map { take in
            RulerHits.Take(start: take.segment, rect: drawTake(take, shift: shift, in: size, on: &context))
        }
    }

    private func drawTake(_ take: TakeSpan, shift: CGFloat, in size: CGSize, on context: inout GraphicsContext) -> CGRect {
        let start = CGFloat(take.startColumn) * columnWidth - shift
        let end = CGFloat(take.endColumn + 1) * columnWidth - shift
        let block = CGRect(x: start, y: timeBand + 2, width: max(end - start, 2), height: size.height - timeBand - 5)
        let color = takeColor(take.color)
        let current = take.segment == snapshot.playheadSegment
        context.fill(Path(roundedRect: block, cornerRadius: 3), with: .color(color.opacity(current ? 1 : 0.85)))
        if current {
            context.stroke(Path(roundedRect: block.insetBy(dx: 0.75, dy: 0.75), cornerRadius: 3), with: .color(.white), lineWidth: 1.5)
        }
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

/// Where the ruler last drew each take and the playhead, to find what
/// was clicked or grabbed. A plain class, so drawing it doesn't redraw
/// the view.
private final class RulerHits {
    struct Take {
        /// Where the take starts, in samples.
        let start: UInt64
        let rect: CGRect
    }

    var takes: [Take] = []
    var playheadX: CGFloat?
    var width: CGFloat = 0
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

/// A small square key over the track headers.
private struct HeaderKey: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        Key(configuration: configuration)
    }

    private struct Key: View {
        let configuration: Configuration
        @State private var hovering = false

        var body: some View {
            configuration.label
                .labelStyle(.iconOnly)
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(Pro.controlInk)
                .frame(width: 28, height: 24)
                .background(RoundedRectangle(cornerRadius: 5).fill(fill))
                .contentShape(RoundedRectangle(cornerRadius: 5))
                .onHover { hovering = $0 }
        }

        private var fill: Color {
            if configuration.isPressed { return .white.opacity(0.3) }
            return hovering ? .white.opacity(0.22) : Pro.control
        }
    }
}
