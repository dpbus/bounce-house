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

    private var rolling: Bool {
        switch snapshot.transport {
        case .recording, .paused: true
        case .idle, .playing: false
        }
    }

    var body: some View {
        @Bindable var model = model
        VStack(alignment: .leading, spacing: 16) {
            header
            waveform
            meters
            controls
            takes
            if let message = model.message {
                Text(message).foregroundStyle(.red)
            }
        }
        .padding()
        .confirmationDialog(
            "Stop recording?",
            isPresented: $model.confirmingStop
        ) {
            Button("Stop", role: .destructive) { model.stop() }
        } message: {
            Text("A session records once. To record again, start a new session.")
        }
    }

    private var header: some View {
        HStack(alignment: .firstTextBaseline) {
            VStack(alignment: .leading) {
                Text(snapshot.session ?? "").font(.headline)
                Text(snapshot.input ?? "Reviewing").foregroundStyle(.secondary)
            }
            Spacer()
            if rolling {
                Label("REC", systemImage: "record.circle.fill").foregroundStyle(.red)
            }
            Text(clock(snapshot.recordedSecs))
                .font(.system(.title, design: .monospaced))
        }
    }

    @ViewBuilder
    private var waveform: some View {
        if let engine = model.engine, let window = snapshot.waveformWindowSecs {
            VStack(alignment: .leading, spacing: 4) {
                HStack {
                    Text("Waveform").font(.subheadline.weight(.semibold))
                    Spacer()
                    Button(windowLabel(window)) { model.cycleWaveformWindow() }
                        .buttonStyle(.borderless)
                        .monospacedDigit()
                        .help("Show a longer or shorter stretch")
                        .accessibilityLabel("Waveform window: \(windowLabel(window))")
                }
                LiveWaveform(engine: engine)
                    .frame(height: 90)
            }
        }
    }

    @ViewBuilder
    private var meters: some View {
        if let engine = model.engine, !snapshot.channels.isEmpty {
            ScrollView(.horizontal) {
                VStack(alignment: .leading, spacing: 6) {
                    MeterBank(engine: engine, channels: snapshot.channels)
                    HStack(spacing: meterSpacing) {
                        ForEach(snapshot.channels, id: \.index) { channel in
                            ArmButton(channel: channel) { model.toggleArmed(channel.index) }
                                .disabled(rolling)
                        }
                    }
                }
                .padding(.bottom, 8)
            }
        }
    }

    private var controls: some View {
        HStack {
            Button("Record", systemImage: "record.circle") { model.record() }
                .disabled(snapshot.transport != .idle || snapshot.input == nil)
            Button("Stop", systemImage: "stop.fill") { model.confirmingStop = true }
                .disabled(!rolling)
            Divider().frame(height: 20)
            TextField("Take name", text: $takeName)
                .frame(maxWidth: 200)
                .onSubmit(markTake)
            Button("Mark Take", action: markTake)
                .disabled(!rolling || takeName.trimmingCharacters(in: .whitespaces).isEmpty)
        }
    }

    private var takes: some View {
        List(snapshot.takes, id: \.startSecs) { take in
            HStack {
                Circle().fill(takeColor(take.color)).frame(width: 8, height: 8)
                Text(take.name)
                Spacer()
                Text("\(clock(take.startSecs)) – \(clock(take.endSecs))")
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
                BounceBadge(bounce: take.bounce)
            }
        }
        .overlay {
            if snapshot.takes.isEmpty {
                Text("Takes you mark show up here.").foregroundStyle(.secondary)
            }
        }
    }

    private func markTake() {
        guard rolling, !takeName.trimmingCharacters(in: .whitespaces).isEmpty else { return }
        model.markTake(takeName)
        takeName = ""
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

func clock(_ secs: UInt64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60)
    return h > 0
        ? String(format: "%d:%02d:%02d", h, m, s)
        : String(format: "%d:%02d", m, s)
}
