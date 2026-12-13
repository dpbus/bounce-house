import SwiftUI

/// The session's window. Closing it once nothing is recording closes
/// the session and goes back to the welcome window.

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
                        takes: snapshot.takes, unnamed: snapshot.unnamed, rename: model.renameTake, name: model.nameSegment,
                        seek: snapshot.review == nil ? nil : { model.seek(.sample(sample: $0)) }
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
                Text(windowTitle)
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, minHeight: titleStripHeight, alignment: .leading)
                    .padding(.leading, 84)
                    .allowsHitTesting(false)
            }
            .background(Pro.toolbar)
        .overlay(alignment: .bottom) {
            Color.black.frame(height: 2)
        }
    }

    /// The session, and whether it's recording or being reviewed.
    private var windowTitle: String {
        guard let session = snapshot.session else { return "" }
        return "\(session) - \(snapshot.review == nil ? "Recording" : "Reviewing")"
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
                        TakeNamer(name: target.name) { model.name(target, as: $0) }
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
        Binding { model.naming != nil } set: { if !$0 { model.naming = nil } }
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
    let rename: (String, String) -> Void
    let name: (UInt64, String) -> Void
    /// Jumps to where a row starts, in samples, once there's a
    /// recording to jump around.
    let seek: ((UInt64) -> Void)?
    @State private var naming: UInt64?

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
                ForEach(rows) { row in
                    rowView(row)
                }
            }
            .padding(.vertical, 6)
        }
        .overlay {
            if rows.isEmpty {
                empty
            }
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
        .padding(.horizontal, 12)
        .padding(.vertical, 5)
        .contentShape(Rectangle())
        .onTapGesture { seek?(row.id) }
        .contextMenu {
            Button("Name…") { naming = row.id }
        }
    }

    private func editing(_ row: UInt64) -> Binding<Bool> {
        Binding { naming == row } set: { naming = $0 ? row : nil }
    }

    private func takeRow(_ take: TakeRow) -> some View {
        HStack {
            RoundedRectangle(cornerRadius: 2).fill(takeColor(take.color)).frame(width: 4, height: 28)
            VStack(alignment: .leading, spacing: 2) {
                RowName(shown: take.name, offered: take.name, editing: editing(take.segment)) {
                    rename(take.id, $0)
                } tapped: {
                    seek?(take.segment)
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
                RowName(shown: "Unnamed", offered: segment.suggestedName, editing: editing(segment.segment)) {
                    name(segment.segment, $0)
                } tapped: {
                    seek?(segment.segment)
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

/// A row's name, which a double-click on it turns into a field to
/// rename in place. Return keeps what's typed; Escape, or clicking
/// anywhere else, keeps nothing. The field floats over the name, so
/// the row keeps its height. A single click waits to be sure it isn't
/// the first of two.
private struct RowName: View {
    let shown: String
    let offered: String
    @Binding var editing: Bool
    let commit: (String) -> Void
    let tapped: () -> Void
    @State private var typed = ""
    @State private var clicks = ClicksElsewhere()
    @FocusState private var focused: Bool

    var body: some View {
        Text(shown)
            .opacity(editing ? 0 : 1)
            .frame(maxWidth: editing ? .infinity : nil, alignment: .leading)
            .onTapGesture(count: 2) { editing = true }
            .onTapGesture(perform: tapped)
            .overlay {
                if editing {
                    field
                }
            }
    }

    private var field: some View {
        TextField("Take name", text: $typed)
            .textFieldStyle(.roundedBorder)
            .padding(.leading, -6)
            .padding(.trailing, -4)
            .focused($focused)
            .onAppear {
                typed = offered
                clicks.watch { editing = false }
            }
            .onDisappear { clicks.stop() }
            .task { focused = true }
            .onSubmit {
                editing = false
                commit(typed)
            }
            .onExitCommand { editing = false }
            .onChange(of: focused) {
                if !focused { editing = false }
            }
    }
}

/// Calls back on any click in the window that doesn't land in a text
/// field, which is to say anywhere but the one being typed in.
@MainActor
private final class ClicksElsewhere {
    private var monitor: Any?

    func watch(_ clicked: @escaping @MainActor () -> Void) {
        stop()
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown]) { event in
            MainActor.assumeIsolated {
                if !Self.inTextField(event) {
                    clicked()
                }
            }
            return event
        }
    }

    func stop() {
        if let monitor {
            NSEvent.removeMonitor(monitor)
        }
        monitor = nil
    }

    private static func inTextField(_ event: NSEvent) -> Bool {
        var view = event.window?.contentView?.hitTest(event.locationInWindow)
        while let current = view {
            if current is NSTextField || current is NSTextView {
                return true
            }
            view = current.superview
        }
        return false
    }
}

/// Asks for a name. Return keeps what's typed, even the name offered;
/// clicking away keeps it only if it was changed; Escape keeps nothing.
struct TakeNamer: View {
    let name: String
    var prompt = "Take name"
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
