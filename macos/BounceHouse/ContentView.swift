import SwiftUI

struct ContentView: View {
    @Environment(EngineModel.self) private var model

    var body: some View {
        Group {
            if let error = model.startupError {
                ContentUnavailableView(
                    "Couldn't Start",
                    systemImage: "exclamationmark.triangle",
                    description: Text(error)
                )
            } else if let snapshot = model.snapshot, snapshot.session != nil {
                SessionView(snapshot: snapshot)
            } else {
                SetupView()
            }
        }
        .frame(minWidth: 640, minHeight: 460)
        .preferredColorScheme(.dark)
    }
}

struct SetupView: View {
    @Environment(EngineModel.self) private var model

    var body: some View {
        @Bindable var model = model
        Form {
            Picker("Input", selection: $model.selectedInput) {
                ForEach(model.inputs, id: \.name) { input in
                    Text("\(input.name) · \(input.channels) in · \(input.sampleRate / 1000) kHz")
                        .tag(Optional(input.name))
                }
            }
            HStack {
                Button("Refresh") { model.refreshInputs() }
                Spacer()
                Button("Start Session") {
                    Task { await model.startSession() }
                }
                .keyboardShortcut(.defaultAction)
                .disabled(model.selectedInput == nil)
            }
            if let message = model.message {
                Text(message).foregroundStyle(.red)
            }
        }
        .formStyle(.grouped)
        .frame(maxWidth: 520)
        .padding()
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
            if let engine = model.engine, !snapshot.channels.isEmpty {
                TracksView(
                    engine: engine,
                    snapshot: snapshot,
                    rolling: rolling,
                    toggleArmed: model.toggleArmed,
                    setWindow: model.setWaveformWindow,
                    windows: model.waveformWindows
                )
            } else {
                ContentUnavailableView(
                    "Recorded",
                    systemImage: "checkmark.circle",
                    description: Text("Reviewing a recording comes next. Your takes are in the list.")
                )
            }
            if let message = model.message {
                MessageBar(message: message) { model.message = nil }
            }
        }
        .navigationTitle(snapshot.session ?? "Bounce House")
        .navigationSubtitle(snapshot.input ?? "Reviewing")
        .toolbar {
            ToolbarItem(placement: .principal) {
                StopKey(rolling: rolling)
            }
            .sharedBackgroundVisibility(.hidden)
            ToolbarItem(placement: .principal) {
                PauseKey(snapshot: snapshot, rolling: rolling)
            }
            .sharedBackgroundVisibility(.hidden)
            ToolbarItem(placement: .principal) {
                RecordKey(snapshot: snapshot)
            }
            .sharedBackgroundVisibility(.hidden)
            ToolbarItem(placement: .principal) {
                ControlDisplay(engine: model.engine, snapshot: snapshot)
                    .padding(.leading, 10)
            }
            .sharedBackgroundVisibility(.hidden)
            ToolbarItemGroup(placement: .primaryAction) {
                TextField("Take name", text: $takeName)
                    .frame(width: 160)
                    .onSubmit(markTake)
                    .disabled(!rolling)
                Button("Mark Take", systemImage: "flag", action: markTake)
                    .disabled(!rolling || takeName.trimmingCharacters(in: .whitespaces).isEmpty)
                    .help("End a take here, named as typed")
                Button("Takes", systemImage: "sidebar.right") { showingTakes.toggle() }
                    .help(showingTakes ? "Hide takes" : "Show takes")
            }
        }
        .inspector(isPresented: $showingTakes) {
            TakesList(takes: snapshot.takes)
                .inspectorColumnWidth(min: 220, ideal: 260, max: 360)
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
