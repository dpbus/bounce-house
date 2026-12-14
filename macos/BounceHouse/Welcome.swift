import SwiftUI

/// The window the app opens with: pick an input and a template and
/// start a session, or open one recorded before.
struct WelcomeView: View {
    @Environment(EngineModel.self) private var model
    @Environment(\.openWindow) private var openWindow
    @Environment(\.dismissWindow) private var dismissWindow
    @State private var starting = false

    var body: some View {
        HStack(spacing: 0) {
            newSession
            if model.startupError == nil {
                RecentSessions(sessions: model.recentSessions, open: open, rename: model.renameSavedSession)
                    .frame(width: 300)
                    .overlay(alignment: .leading) { Divider().ignoresSafeArea() }
            }
        }
        .frame(height: 540)
        .containerBackground(.thickMaterial, for: .window)
        .onAppear {
            model.refreshRecentSessions()
            model.refreshTemplates()
        }
        // A session file opened from Finder comes here when this is the
        // only window, as on launch.
        .onOpenURL { url in
            if model.openSession(at: url) {
                openWindow(id: WindowID.session)
            }
        }
        // This window is for when no session is open, however one
        // opens. Closing waits a turn, as one closed while the app is
        // still launching stays open.
        .onChange(of: model.snapshot?.session) { _, session in
            if session != nil {
                Task { dismissWindow(id: WindowID.welcome) }
            }
        }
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
            Text("Template")
                .font(.caption.weight(.semibold))
                .foregroundStyle(.secondary)
                .padding(.top, 10)
            Picker("Template", selection: $model.selectedTemplate) {
                Text("None").tag(String?.none)
                if !model.templates.isEmpty {
                    Divider()
                }
                ForEach(model.templates, id: \.key) { template in
                    Text(template.name).tag(Optional(template.key))
                }
            }
            .labelsHidden()
            .fixedSize()
            Text(templateDetails)
                .font(.caption)
                .foregroundStyle(.secondary)
            if let offer = model.templateOffer {
                TemplateOffer(name: offer, update: model.updateTemplate, putOff: model.putOffTemplateUpdate)
                    .padding(.top, 8)
            }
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

    private var templateDetails: String {
        guard let template = model.templates.first(where: { $0.key == model.selectedTemplate }) else {
            return "Starts empty, to add the inputs you want."
        }
        let adds = template.channels == 1 ? "Adds 1 input" : "Adds \(template.channels) inputs"
        guard template.deviceName != model.selectedInput else { return adds }
        return "\(adds) · made on \(template.deviceName)"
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

/// How the engine names a session for when it started, until it's
/// renamed.
private let startedName: DateFormatter = {
    let format = DateFormatter()
    format.locale = Locale(identifier: "en_US_POSIX")
    format.dateFormat = "yyyy-MM-dd-HHmmss"
    return format
}()

/// The last session changed the inputs its template adds or their
/// names; saving them back is offered once, as the TUI does.
private struct TemplateOffer: View {
    let name: String
    let update: () -> Void
    let putOff: () -> Void

    var body: some View {
        HStack(spacing: 6) {
            Text("The last session changed \u{201c}\(name)\u{201d}.")
                .font(.caption)
                .lineLimit(2)
            Spacer(minLength: 4)
            Button("Update", action: update)
                .controlSize(.small)
                .help("Save the last session's inputs and names into \u{201c}\(name)\u{201d}")
            Button("Not Now", systemImage: "xmark", action: putOff)
                .labelStyle(.iconOnly)
                .buttonStyle(.borderless)
                .help("Leave the template as it is")
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .background(.quaternary, in: RoundedRectangle(cornerRadius: 8))
    }
}

/// Sessions recorded before, newest first. Double-click one to open it.
struct RecentSessions: View {
    let sessions: [PastSession]
    let open: (PastSession) -> Void
    let rename: (_ path: String, _ name: String) -> Void
    @State private var selection: String?
    @State private var renaming: PastSession?
    @State private var newName = ""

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
                Button("Rename…") {
                    newName = session.name
                    renaming = session
                }
            }
        } primaryAction: { paths in
            if let session = session(paths.first) {
                open(session)
            }
        }
        .alert("Rename Session", isPresented: Binding(present: $renaming)) {
            TextField("Session name", text: $newName)
            Button("Rename") {
                if let session = renaming { rename(session.path, newName) }
            }
            Button("Cancel", role: .cancel) {}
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

    /// A session still named for when it started reads as that time;
    /// one renamed, by its name, with the day it was recorded below.
    private func title(_ session: PastSession) -> String {
        guard let started = started(session), isUnnamed(session) else { return session.name }
        return started.formatted(date: .abbreviated, time: .shortened)
    }

    private func details(_ session: PastSession) -> String {
        let takes = session.takes == 1 ? "1 take" : "\(session.takes) takes"
        let tracks = session.tracks == 1 ? "1 track" : "\(session.tracks) tracks"
        let facts = "\(clock(session.lengthSecs)) · \(takes) · \(tracks)"
        guard let started = started(session), !isUnnamed(session) else { return facts }
        return "\(started.formatted(date: .abbreviated, time: .omitted)) · \(facts)"
    }

    private func started(_ session: PastSession) -> Date? {
        session.started.map { Date(timeIntervalSince1970: TimeInterval($0)) }
    }

    private func isUnnamed(_ session: PastSession) -> Bool {
        startedName.date(from: session.name) != nil
    }
}

/// The app's icon, as the system draws it.
struct AppMark: View {
    var body: some View {
        Image(nsImage: NSApp.applicationIconImage)
            .resizable()
            .frame(width: 112, height: 112)
            .accessibilityHidden(true)
    }
}
