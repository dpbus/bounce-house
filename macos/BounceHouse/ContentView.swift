import SwiftUI

/// The session's window. Closing it once nothing is recording closes
/// the session and goes back to the welcome window. A session file
/// opened from Finder comes here once this window has been open.
struct SessionWindow: View {
    @Environment(EngineModel.self) private var model
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Group {
            if let snapshot = model.snapshot, snapshot.session != nil {
                SessionView(snapshot: snapshot)
            } else {
                ContentUnavailableView {
                    Label("No Session", systemImage: "waveform")
                } actions: {
                    Button("New Session…") { openWindow(id: WindowID.welcome) }
                }
            }
        }
        .onDisappear {
            guard model.snapshot?.session != nil, !model.isRolling, model.goHome() else { return }
            openWindow(id: WindowID.welcome)
        }
        .onOpenURL { url in
            _ = model.openSession(at: url)
        }
    }
}

extension EngineModel {
    func toggleTakes() {
        withAnimation(.easeInOut(duration: 0.2)) { showingTakes.toggle() }
    }
}

private let takesWidth: CGFloat = 260
/// The strip along the top the window's buttons and the session's
/// name sit in, in the control bar's color.
private let titleStripHeight: CGFloat = 32

struct SessionView: View {
    let snapshot: Snapshot
    @Environment(EngineModel.self) private var model

    private var rolling: Bool {
        switch snapshot.transport {
        case .recording, .paused: true
        case .idle, .playing: false
        }
    }

    /// The takes list sits in a column of our own rather than an
    /// inspector, whose slide moves the tracks aside whole instead of
    /// narrowing them, carrying the headers off the window's left edge.
    var body: some View {
        @Bindable var model = model
        VStack(spacing: 0) {
            controlBar
            HStack(spacing: 0) {
                tracks
                if model.showingTakes {
                    TakesList(
                        takes: snapshot.takes, unnamed: snapshot.unnamed, reviewing: snapshot.review != nil,
                        current: snapshot.playheadSegment
                    )
                    .background(Pro.inspector)
                    .paneEdge()
                    .frame(width: takesWidth)
                    .overlay(alignment: .leading) { Color.black.opacity(0.7).frame(width: 1) }
                    .transition(.move(edge: .trailing))
                }
            }
            .clipped()
        }
        .ignoresSafeArea(.container, edges: .top)
        .navigationTitle(snapshot.session ?? "Bounce House")
        .sheet(isPresented: $model.choosingChannels) {
            ChannelsSheet(model: model)
        }
        .sheet(isPresented: $model.savingTemplate) {
            TemplateSaver(model: model, name: snapshot.template ?? "")
        }
        .confirmationDialog(
            "Stop recording?",
            isPresented: $model.confirmingStop
        ) {
            Button("Stop", role: .destructive) { model.stop() }
        } message: {
            Text("A session records once. To record again, start a new session.")
        }
    }

    private var tracks: some View {
        VStack(spacing: 0) {
            if let engine = model.engine, !snapshot.channels.isEmpty || snapshot.review != nil {
                TracksView(
                    engine: engine,
                    snapshot: snapshot,
                    rolling: rolling,
                    addChannels: model.canChooseChannels ? { model.choosingChannels = true } : nil,
                    remove: model.toggleArmed,
                    delete: model.deleteTrack,
                    setLabel: model.setLabel,
                    setWindow: model.setWaveformWindow,
                    seek: model.seek,
                    zoom: model.zoom
                )
                .overlay {
                    if snapshot.review == nil, !snapshot.channels.contains(where: \.armed) {
                        noChannels
                            .padding(.leading, headerWidth + 1)
                            .padding(.top, rulerHeight + 1)
                    }
                }
            }
            if let message = model.message {
                MessageBar(message: message) { model.message = nil }
            }
        }
    }

    private var noChannels: some View {
        ContentUnavailableView {
            Label("No Channels", systemImage: "waveform")
        } description: {
            Text("Add the inputs you want to record.")
        } actions: {
            Button("Add Channels…") { model.choosingChannels = true }
        }
    }

    /// The control bar: the transport, the display in the exact
    /// middle of the window, and the take being named. The two sides
    /// share the width left over equally, which is what centers it.
    private var controlBar: some View {
        controls
            .padding(.horizontal, 12)
            .padding(.top, 26)
            .padding(.bottom, 13)
            .overlay(alignment: .top) {
                title
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, minHeight: titleStripHeight, alignment: .leading)
                    .padding(.leading, 84)
            }
            .background(Pro.toolbar)
            .overlay(alignment: .bottom) {
                Color.black.frame(height: 2)
            }
    }

    /// The session, which a click renames as in a document's title bar,
    /// and whether it's recording or being reviewed. The rest of the
    /// strip still drags the window.
    @ViewBuilder private var title: some View {
        @Bindable var model = model
        if let session = snapshot.session {
            HStack(spacing: 0) {
                Button(session) { model.renamingSession = true }
                    .buttonStyle(.plain)
                    .allowsHitTesting(model.canRenameSession)
                    .help("Rename the session")
                    .popover(isPresented: $model.renamingSession, arrowEdge: .bottom) {
                        NamePopover(name: session, prompt: "Session name", commit: model.renameSession)
                    }
                Text(" - \(snapshot.review == nil ? "Recording" : "Reviewing")")
                    .allowsHitTesting(false)
            }
        }
    }

    private var controls: some View {
        HStack(spacing: 14) {
            HStack {
                Spacer(minLength: 0)
                transport
            }
            .frame(maxWidth: .infinity)
            ControlDisplay(engine: model.engine, snapshot: snapshot)
                .popover(isPresented: naming, arrowEdge: .bottom) {
                    if let target = model.naming {
                        NamePopover(name: target.name) { model.name(target, as: $0) }
                            .id(target)
                    }
                }
            HStack(spacing: 8) {
                if snapshot.review == nil {
                    markKey
                }
                Spacer(minLength: 0)
                takesKey
            }
            .frame(maxWidth: .infinity)
        }
    }

    private var takesKey: some View {
        Button("Takes", systemImage: "sidebar.right") { model.toggleTakes() }
            .transportKey(lit: model.showingTakes ? .white.opacity(0.22) : nil)
            .padding(transportKeyGap)
            .background(Pro.capsule, in: Capsule())
            .help(model.showingTakes ? "Hide takes (L)" : "Show takes (L)")
    }

    /// The transport, in its own capsule.
    private var transport: some View {
        HStack(spacing: transportKeyGap) {
            if snapshot.review != nil {
                SeekKey(title: "Go to Start", symbol: "backward.end.fill", to: .start)
                SeekKey(title: "Previous Marker", symbol: "backward.fill", to: .previousMarker)
                PlayKey(snapshot: snapshot)
                SeekKey(title: "Next Marker", symbol: "forward.fill", to: .nextMarker)
            } else {
                StopKey(rolling: rolling)
                PauseKey(snapshot: snapshot, rolling: rolling)
                RecordKey(snapshot: snapshot)
            }
        }
        .padding(transportKeyGap)
        .background(Pro.capsule, in: Capsule())
        .accessibilityElement(children: .contain)
    }

    private var naming: Binding<Bool> {
        @Bindable var model = model
        return Binding(present: $model.naming)
    }

    /// Ends a take where recording is, then offers to name it.
    private var markKey: some View {
        Button("Mark Take", systemImage: "flag.fill") { model.markTake() }
            .transportKey()
            .disabled(snapshot.transport != .recording)
            .padding(transportKeyGap)
            .background(Pro.capsule, in: Capsule())
            .help("End a take here and name it (T)")
    }
}

/// Every stretch between markers, oldest first, as the TUI's takes
/// list has them: takes, and the unnamed ones still to be named.
/// Double-click either to name it.
struct TakesList: View {
    let takes: [TakeRow]
    let unnamed: [UnnamedSegment]
    /// Clicking a row jumps to its start once there's a recording to
    /// jump around.
    let reviewing: Bool
    /// The row the playhead is in, lit up.
    let current: UInt64?
    @Environment(EngineModel.self) private var model
    @State private var naming: UInt64?
    @State private var merging: Merging?
    @State private var deleting: TakeRow?
    @State private var hovered: UInt64?
    /// The row whose menu is open, outlined until it closes.
    @State private var menuRow: UInt64?
    @State private var menus = MenuWatch()

    /// A merge waiting on the question that says what it will do.
    private struct Merging {
        let segment: UInt64
        let direction: MergeDirection
        let preview: MergePreview
    }

    private enum Row: Identifiable {
        case take(TakeRow)
        case unnamed(UnnamedSegment)

        /// Where it starts, which stays put when it's named.
        var id: UInt64 {
            switch self {
            case .take(let take): take.segment
            case .unnamed(let segment): segment.segment
            }
        }

        var startSecs: UInt64 {
            switch self {
            case .take(let take): take.startSecs
            case .unnamed(let segment): segment.startSecs
            }
        }
    }

    private var rows: [Row] {
        (takes.map(Row.take) + unnamed.map(Row.unnamed)).sorted { $0.startSecs < $1.startSecs }
    }

    var body: some View {
        ScrollView {
            LazyVStack(spacing: 0) {
                let rows = rows
                ForEach(Array(rows.enumerated()), id: \.element.id) { index, row in
                    rowView(row)
                        .contextMenu { menu(for: row, at: index, of: rows.count) }
                }
            }
            .padding(.vertical, 6)
        }
        .overlay {
            if rows.isEmpty {
                empty
            }
        }
        .onAppear {
            menus.watch { menuRow = hovered } closed: { menuRow = nil }
        }
        .onDisappear { menus.stop() }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            if !takes.isEmpty {
                footer
            }
        }
        .confirmationDialog(
            merging.map { mergeTitle($0.preview) } ?? "", isPresented: Binding(present: $merging), presenting: merging
        ) { merging in
            Button("Merge", role: merging.preview.replaced == nil ? nil : .destructive) {
                model.merge(merging.segment, into: merging.direction)
            }
        } message: { merging in
            Text(mergeMessage(merging.preview))
        }
        .confirmationDialog(
            "Delete \(quoted(deleting?.name ?? ""))?", isPresented: Binding(present: $deleting), presenting: deleting
        ) { take in
            Button("Delete", role: .destructive) { model.deleteTake(take.id) }
        } message: { _ in
            Text("Its MP3 is deleted too. The markers stay, so the stretch can be named again.")
        }
    }

    private func mergeTitle(_ preview: MergePreview) -> String {
        if let kept = preview.kept {
            return preview.replaced == nil ? "Extend \(quoted(kept))?" : "Merge into \(quoted(kept))?"
        }
        return "Remove the marker at \(clock(preview.markerSecs))?"
    }

    /// As the TUI words it: what keeps its name, what goes, and what
    /// bounces again.
    private func mergeMessage(_ preview: MergePreview) -> String {
        let span = "\(clock(preview.startSecs)) – \(clock(preview.endSecs))"
        switch (preview.kept, preview.replaced) {
        case (let kept?, let replaced?):
            return "\(quoted(kept)) becomes \(span) and bounces again. \(quoted(replaced)) and its MP3 are deleted."
        case (let kept?, nil):
            return "\(quoted(kept)) becomes \(span) and bounces again."
        default:
            return "The two unnamed stretches become one."
        }
    }

    private func seek(_ segment: UInt64) {
        if reviewing {
            model.seek(.sample(sample: segment))
        }
    }

    /// Opens the session's bounces, as B does from anywhere.
    private var footer: some View {
        VStack(spacing: 0) {
            Color.black.opacity(0.4).frame(height: 1)
            Button(action: model.showBouncesInFinder) {
                Label("Show Bounces in Finder", systemImage: "folder")
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .foregroundStyle(.secondary)
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .help("Show this session's bounces in Finder (B)")
        }
        .background(Pro.inspector)
    }

    /// Built with every redraw, so it asks the engine nothing until a
    /// choice is made: a row's place says whether it has neighbors.
    @ViewBuilder
    private func menu(for row: Row, at index: Int, of count: Int) -> some View {
        switch row {
        case .take(let take):
            Button("Rename…") { naming = row.id }
            Button("Show in Finder") { model.showInFinder(take: take.id) }
                .disabled(take.bounce != .done)
            Button("Bounce Again") { model.bounceAgain(take: take.id) }
                .disabled(!reviewing || take.bounce == .pending || take.bounce == .bouncing)
        case .unnamed:
            Button("Name…") { naming = row.id }
        }
        Divider()
        Button("Merge with Above") { askToMerge(row, into: .above) }
            .disabled(index == 0)
        Button("Merge with Below") { askToMerge(row, into: .below) }
            .disabled(index == count - 1)
        if case .take(let take) = row {
            Divider()
            Button("Delete Take…") { deleting = take }
        }
    }

    private func askToMerge(_ row: Row, into direction: MergeDirection) {
        if let preview = model.mergePreview(row.id, into: direction) {
            merging = Merging(segment: row.id, direction: direction, preview: preview)
        }
    }

    /// Plain SwiftUI, as the rows are: `ContentUnavailableView` is drawn
    /// by AppKit too, and jumps into place ahead of the slide.
    private var empty: some View {
        VStack(spacing: 8) {
            Image(systemName: "flag")
                .font(.system(size: 30, weight: .light))
                .foregroundStyle(.secondary)
                .padding(.bottom, 4)
            Text("No Takes")
                .font(.headline)
                .foregroundStyle(.secondary)
            Text("While recording, press T where a take ends.")
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
        }
        .padding(.horizontal, 20)
    }

    /// Drawn in SwiftUI rather than a `List`, whose AppKit table jumps
    /// into place before the column slides in around it.
    private func rowView(_ row: Row) -> some View {
        Group {
            switch row {
            case .take(let take): takeRow(take)
            case .unnamed(let segment): unnamedRow(segment)
            }
        }
        .padding(.horizontal, 6)
        .padding(.vertical, 5)
        .background {
            if row.id == current {
                RoundedRectangle(cornerRadius: 6).fill(Pro.selected)
            }
        }
        .overlay {
            if row.id == menuRow {
                RoundedRectangle(cornerRadius: 6).strokeBorder(Color.accentColor, lineWidth: 2)
            }
        }
        .padding(.horizontal, 6)
        .contentShape(Rectangle())
        .onTapGesture { seek(row.id) }
        .onHover { inside in
            if inside {
                hovered = row.id
            } else if hovered == row.id {
                hovered = nil
            }
        }
    }

    private func editing(_ row: UInt64) -> Binding<Bool> {
        Binding { naming == row } set: { naming = $0 ? row : nil }
    }

    private func takeRow(_ take: TakeRow) -> some View {
        HStack {
            RoundedRectangle(cornerRadius: 2).fill(takeColor(take.color)).frame(width: 4, height: 28)
            VStack(alignment: .leading, spacing: 2) {
                InlineName(shown: take.name, offered: take.name, prompt: "Take name", editing: editing(take.segment)) {
                    model.renameTake(take.id, to: $0)
                } tapped: {
                    seek(take.segment)
                }
                times(take.startSecs, take.endSecs)
            }
            Spacer()
            BounceBadge(bounce: take.bounce)
        }
    }

    private func unnamedRow(_ segment: UnnamedSegment) -> some View {
        HStack {
            RoundedRectangle(cornerRadius: 2).strokeBorder(.secondary, lineWidth: 1).frame(width: 4, height: 28)
            VStack(alignment: .leading, spacing: 2) {
                InlineName(shown: "Unnamed", offered: segment.suggestedName, prompt: "Take name", editing: editing(segment.segment)) {
                    model.nameSegment(segment.segment, as: $0)
                } tapped: {
                    seek(segment.segment)
                }
                .foregroundStyle(.secondary)
                times(segment.startSecs, segment.endSecs)
            }
            Spacer()
        }
    }

    private func times(_ start: UInt64, _ end: UInt64) -> some View {
        Text("\(clock(start)) – \(clock(end))")
            .font(.caption.monospacedDigit())
            .foregroundStyle(.secondary)
    }
}

/// Asks for a name in a popover. Return keeps what's typed, even the
/// name offered; clicking away keeps it only if it was changed; Escape
/// keeps nothing.
struct NamePopover: View {
    let name: String
    let prompt: String
    let commit: (String) -> Void
    @State private var typed: String
    @State private var done = false
    @FocusState private var focused: Bool
    @Environment(\.dismiss) private var dismiss

    init(name: String, prompt: String = "Take name", commit: @escaping (String) -> Void) {
        self.name = name
        self.prompt = prompt
        self.commit = commit
        _typed = State(initialValue: name)
    }

    var body: some View {
        TextField(prompt, text: $typed)
            .textFieldStyle(.roundedBorder)
            .frame(width: 220)
            .focused($focused)
            .onSubmit {
                finish(keeping: true)
                dismiss()
            }
            .onExitCommand {
                finish(keeping: false)
                dismiss()
            }
            .padding(12)
            .onAppear { focused = true }
            .onDisappear { finish(keeping: typed != name) }
    }

    private func finish(keeping: Bool) {
        guard !done else { return }
        done = true
        if keeping { commit(typed) }
    }
}

struct MessageBar: View {
    let message: String
    let dismiss: () -> Void

    var body: some View {
        HStack {
            Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.yellow)
            Text(message)
            Spacer()
            Button("Dismiss", systemImage: "xmark", action: dismiss)
                .labelStyle(.iconOnly)
                .buttonStyle(.borderless)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(.bar)
    }
}

struct BounceBadge: View {
    let bounce: Bounce

    var body: some View {
        switch bounce {
        case .pending:
            Image(systemName: "clock").foregroundStyle(.secondary).help("Waiting to bounce")
        case .bouncing:
            ProgressView().controlSize(.small).help("Bouncing")
        case .done:
            Image(systemName: "checkmark.circle.fill").foregroundStyle(.green).help("Bounced")
        case .failed:
            Image(systemName: "xmark.octagon.fill").foregroundStyle(.red).help("Bounce failed")
        }
    }
}

func longClock(_ secs: UInt64) -> String {
    String(format: "%d:%02d:%02d", secs / 3600, secs / 60 % 60, secs % 60)
}

func clock(_ secs: UInt64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60)
    return h > 0
        ? String(format: "%d:%02d:%02d", h, m, s)
        : String(format: "%d:%02d", m, s)
}
