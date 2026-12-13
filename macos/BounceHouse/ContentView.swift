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

struct SessionView: View {
    let snapshot: Snapshot
    @Environment(EngineModel.self) private var model
    @State private var takeName = ""
    @State private var showingTakes = true

    private var rolling: Bool {
        switch snapshot.transport {
        case .recording, .paused: true
        case .idle, .playing: false
        }
    }

    var body: some View {
        @Bindable var model = model
        VStack(spacing: 0) {
            controlBar
            tracks
                .inspector(isPresented: $showingTakes) {
                    TakesList(takes: snapshot.takes)
                        .inspectorColumnWidth(min: 220, ideal: 260, max: 360)
                }
        }
        .navigationTitle(snapshot.session ?? "Bounce House")
        .navigationSubtitle(subtitle)
        .toolbarBackgroundVisibility(.hidden, for: .windowToolbar)
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Button("Takes", systemImage: "sidebar.right") { showingTakes.toggle() }
                    .help(showingTakes ? "Hide takes" : "Show takes")
            }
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
                    toggleArmed: model.toggleArmed,
                    setWindow: model.setWaveformWindow,
                    seek: { model.seek(.millis(millis: $0)) },
                    zoom: model.zoom
                )
            }
            if let message = model.message {
                MessageBar(message: message) { model.message = nil }
            }
        }
    }

    /// The control bar: the transport, the display in the exact
    /// middle of the window, and the take being named. The two sides
    /// share the width left over equally, which is what centers it.
    private var controlBar: some View {
        HStack(spacing: 14) {
            HStack {
                Spacer(minLength: 0)
                transport
            }
            .frame(maxWidth: .infinity)
            ControlDisplay(engine: model.engine, snapshot: snapshot)
            HStack(spacing: 8) {
                if snapshot.review == nil {
                    TextField("Take name", text: $takeName)
                        .textFieldStyle(.plain)
                        .padding(.horizontal, 14)
                        .frame(width: 200, height: 32)
                        .background(Pro.capsule, in: Capsule())
                        .onSubmit(markTake)
                        .disabled(!rolling)
                        .accessibilityLabel("Take name")
                    Button("Mark Take", systemImage: "flag.fill", action: markTake)
                        .transportKey()
                        .disabled(!rolling || takeName.trimmingCharacters(in: .whitespaces).isEmpty)
                        .help("End a take here, named as typed")
                }
                Spacer(minLength: 0)
            }
            .frame(maxWidth: .infinity)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(Pro.toolbar)
        .overlay(alignment: .bottom) {
            Color.black.opacity(0.7).frame(height: 1)
        }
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

    private var subtitle: String {
        guard let review = snapshot.review else { return snapshot.input ?? "" }
        let tracks = review.tracks.count == 1 ? "1 track" : "\(review.tracks.count) tracks"
        return "\(clock(review.lengthMillis / 1000)) · \(tracks)"
    }

    private func markTake() {
        guard rolling, !takeName.trimmingCharacters(in: .whitespaces).isEmpty else { return }
        model.markTake(takeName)
        takeName = ""
    }
}

struct TakesList: View {
    let takes: [TakeRow]

    var body: some View {
        List(takes, id: \.startSecs) { take in
            HStack {
                RoundedRectangle(cornerRadius: 2).fill(takeColor(take.color)).frame(width: 4, height: 28)
                VStack(alignment: .leading, spacing: 2) {
                    Text(take.name)
                    Text("\(clock(take.startSecs)) – \(clock(take.endSecs))")
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                Spacer()
                BounceBadge(bounce: take.bounce)
            }
        }
        .overlay {
            if takes.isEmpty {
                ContentUnavailableView(
                    "No Takes",
                    systemImage: "flag",
                    description: Text("While recording, name a take and mark where it ends.")
                )
            }
        }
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
