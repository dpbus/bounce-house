import SwiftUI

/// The window the app opens with: pick an input and start a session,
/// or open one recorded before.
struct WelcomeView: View {
    @Environment(EngineModel.self) private var model
    @Environment(\.openWindow) private var openWindow
    @Environment(\.dismissWindow) private var dismissWindow
    @State private var starting = false

    var body: some View {
        HStack(spacing: 0) {
            newSession
            if model.startupError == nil {
                RecentSessions(sessions: model.recentSessions, open: open)
                    .frame(width: 300)
                    .overlay(alignment: .leading) { Divider().ignoresSafeArea() }
            }
        }
        .frame(height: 440)
        .containerBackground(.thickMaterial, for: .window)
        .onAppear { model.refreshRecentSessions() }
    }

    private var newSession: some View {
        VStack(spacing: 0) {
            VStack(spacing: 8) {
                AppMark()
                    .padding(.bottom, 6)
                Text("Bounce House")
                    .font(.system(size: 30, weight: .semibold))
                Text("Record every input. Name the takes as you go.")
                    .foregroundStyle(.secondary)
            }
            .padding(.top, 40)
            .padding(.bottom, 30)

            if let error = model.startupError {
                ContentUnavailableView(
                    "Couldn't Start",
                    systemImage: "exclamationmark.triangle",
                    description: Text(error)
                )
            } else {
                chooser
            }
        }
        .frame(width: 460)
        .frame(maxHeight: .infinity, alignment: .top)
    }

    private var chooser: some View {
        @Bindable var model = model
        return VStack(alignment: .leading, spacing: 6) {
            Text("Input")
                .font(.caption.weight(.semibold))
                .foregroundStyle(.secondary)
            HStack {
                Picker("Input", selection: $model.selectedInput) {
                    ForEach(model.inputs, id: \.name) { input in
                        Text(input.name).tag(Optional(input.name))
                    }
                }
                .labelsHidden()
                .fixedSize()
                if model.findingInputs {
                    ProgressView().controlSize(.small)
                } else {
                    Button("Refresh Inputs", systemImage: "arrow.clockwise") { model.refreshInputs() }
                        .labelStyle(.iconOnly)
                        .buttonStyle(.borderless)
                        .help("Look for inputs again")
                }
            }
            Text(details)
                .font(.caption)
                .foregroundStyle(.secondary)
            if let message = model.message {
                Text(message)
                    .font(.callout)
                    .foregroundStyle(.red)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.top, 4)
            }
            Button(action: start) {
                Text("Start Session").frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent)
            .controlSize(.large)
            .keyboardShortcut(.defaultAction)
            .disabled(model.selectedInput == nil || starting || model.findingInputs)
            .padding(.top, 18)
        }
        .frame(width: 340)
    }

    private var details: String {
        if model.findingInputs, model.inputs.isEmpty {
            return "Looking for inputs…"
        }
        guard let input = model.inputs.first(where: { $0.name == model.selectedInput }) else {
            return "No inputs found. Connect an interface and refresh."
        }
        return "\(input.channels) inputs · \(input.sampleRate / 1000) kHz"
    }

    private func open(_ session: PastSession) {
        if model.openSession(session.path) {
            openWindow(id: WindowID.session)
            dismissWindow(id: WindowID.welcome)
        }
    }

    private func start() {
        starting = true
        Task {
            if await model.startSession() {
                openWindow(id: WindowID.session)
                dismissWindow(id: WindowID.welcome)
            }
            starting = false
        }
    }
}

/// Sessions recorded before, newest first. Double-click one to open it.
struct RecentSessions: View {
    let sessions: [PastSession]
    let open: (PastSession) -> Void
    @State private var selection: String?

    var body: some View {
        List(sessions, id: \.path, selection: $selection) { session in
            VStack(alignment: .leading, spacing: 2) {
                Text(title(session)).lineLimit(1)
                Text(details(session))
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)
            }
            .padding(.vertical, 3)
        }
        .contextMenu(forSelectionType: String.self) { paths in
            if let session = session(paths.first) {
                Button("Open") { open(session) }
            }
        } primaryAction: { paths in
            if let session = session(paths.first) {
                open(session)
            }
        }
        .scrollContentBackground(.hidden)
        .background(.black.opacity(0.12))
        .overlay {
            if sessions.isEmpty {
                ContentUnavailableView(
                    "No Recordings Yet",
                    systemImage: "clock",
                    description: Text("Sessions you record show up here.")
                )
            }
        }
        .accessibilityLabel("Recent sessions")
    }

    private func session(_ path: String?) -> PastSession? {
        sessions.first { $0.path == path }
    }

    private func title(_ session: PastSession) -> String {
        guard let started = session.started else { return session.name }
        return Date(timeIntervalSince1970: TimeInterval(started))
            .formatted(date: .abbreviated, time: .shortened)
    }

    private func details(_ session: PastSession) -> String {
        let takes = session.takes == 1 ? "1 take" : "\(session.takes) takes"
        let tracks = session.tracks == 1 ? "1 track" : "\(session.tracks) tracks"
        return "\(clock(session.lengthSecs)) · \(takes) · \(tracks)"
    }
}

/// A stand-in for the app icon until there is one.
struct AppMark: View {
    var body: some View {
        RoundedRectangle(cornerRadius: 22)
            .fill(LinearGradient(
                colors: [Color(red: 0.95, green: 0.3, blue: 0.25), Color(red: 0.55, green: 0.1, blue: 0.2)],
                startPoint: .top,
                endPoint: .bottom
            ))
            .frame(width: 96, height: 96)
            .overlay {
                Image(systemName: "waveform")
                    .font(.system(size: 46, weight: .semibold))
                    .foregroundStyle(.white)
            }
            .shadow(color: .black.opacity(0.35), radius: 8, y: 4)
            .accessibilityHidden(true)
    }
}
