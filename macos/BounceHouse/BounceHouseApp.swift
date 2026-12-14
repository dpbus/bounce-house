import SwiftUI
import UniformTypeIdentifiers

@main
struct BounceHouseApp: App {
    @NSApplicationDelegateAdaptor private var delegate: AppDelegate

    var body: some Scene {
        Window("Welcome to Bounce House", id: WindowID.welcome) {
            WelcomeView()
                .environment(delegate.model)
                .preferredColorScheme(.dark)
        }
        .windowStyle(.hiddenTitleBar)
        .windowResizability(.contentSize)
        .windowBackgroundDragBehavior(.enabled)
        .defaultLaunchBehavior(.presented)
        .restorationBehavior(.disabled)

        Settings {
            SettingsView(model: delegate.model)
                .preferredColorScheme(.dark)
        }

        Window("Bounce House", id: WindowID.session) {
            SessionWindow()
                .frame(minWidth: 1000, minHeight: 600)
                .environment(delegate.model)
                .preferredColorScheme(.dark)
        }
        .windowStyle(.hiddenTitleBar)
        .defaultSize(width: 1200, height: 760)
        .defaultLaunchBehavior(.suppressed)
        .restorationBehavior(.disabled)
        .commands {
            CommandGroup(replacing: .newItem) {
                NewSessionCommand(model: delegate.model)
                OpenSessionCommand(model: delegate.model)
            }
            CommandGroup(replacing: .saveItem) {
                Button("Rename…") { delegate.model.renamingSession = true }
                    .disabled(!delegate.model.canRenameSession)
                Button("Save as Template…") { delegate.model.savingTemplate = true }
                    .disabled(!delegate.model.canChooseChannels)
                Divider()
                Button("Show Bounces in Finder") { delegate.model.showBouncesInFinder() }
                    .keyboardShortcut("b", modifiers: [])
                    .disabled(!delegate.model.hasBounces)
                Button("Bounce All Takes Again") { delegate.model.bounceAllAgain() }
                    .disabled(!delegate.model.canBounceAllAgain)
            }
            CommandGroup(after: .toolbar) {
                ZoomCommands(model: delegate.model)
            }
            CommandMenu("Track") {
                Button("Add Channels…") { delegate.model.choosingChannels = true }
                    .keyboardShortcut("c", modifiers: [])
                    .disabled(!delegate.model.canChooseChannels)
            }
            CommandMenu("Transport") {
                TransportCommands(model: delegate.model)
            }
        }
    }
}

enum WindowID {
    static let welcome = "welcome"
    static let session = "session"
}

extension UTType {
    /// A session's `.bhsession` file, which opens it.
    static let session = UTType(exportedAs: "io.pixelbus.bouncehouse.session")
}

/// File › Open: a session from anywhere, by its `.bhsession` file.
struct OpenSessionCommand: View {
    let model: EngineModel
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Button("Open…") {
            model.refreshFolders()
            let panel = NSOpenPanel()
            panel.allowedContentTypes = [.session]
            panel.directoryURL = model.folders.map { URL(fileURLWithPath: ($0.sessions as NSString).expandingTildeInPath) }
            if panel.runModal() == .OK, let url = panel.url, model.openSession(at: url) {
                openWindow(id: WindowID.session)
            }
        }
        .keyboardShortcut("o")
        .disabled(model.isRolling)
    }
}

/// File › New Session: back to the welcome window once a session is
/// done with.
struct NewSessionCommand: View {
    let model: EngineModel
    @Environment(\.openWindow) private var openWindow
    @Environment(\.dismissWindow) private var dismissWindow

    var body: some View {
        Button("New Session…") {
            if model.snapshot?.session == nil || model.goHome() {
                dismissWindow(id: WindowID.session)
                openWindow(id: WindowID.welcome)
            }
        }
        .keyboardShortcut("n")
        .disabled(rolling)
    }

    private var rolling: Bool {
        switch model.snapshot?.transport {
        case .recording, .paused: true
        default: false
        }
    }
}

/// Recording keys while a session records, and playing ones once it's
/// recorded.
/// The Transport menu, on the TUI's keys where a Mac doesn't already
/// have a habit.
struct TransportCommands: View {
    let model: EngineModel

    private var reviewing: Bool { model.snapshot?.review != nil }
    private var transport: Transport? { model.snapshot?.transport }
    private var rolling: Bool { transport == .recording || transport == .paused }
    private var hasSegments: Bool {
        guard let snapshot = model.snapshot else { return false }
        return !snapshot.takes.isEmpty || !snapshot.unnamed.isEmpty
    }

    var body: some View {
        if rolling {
            Button("Drop Marker") { model.dropMarker() }
                .keyboardShortcut(.space, modifiers: [])
                .disabled(transport != .recording)
        } else {
            Button(transport == .playing ? "Pause" : "Play") { model.togglePlayback() }
                .keyboardShortcut(.space, modifiers: [])
                .disabled(!reviewing)
        }
        Button("Go to Start") { model.seek(.start) }
            .keyboardShortcut(.return, modifiers: [])
            .disabled(!reviewing)
        Button("Back 5 Seconds") { model.seek(.by(secs: -5)) }
            .keyboardShortcut(.leftArrow, modifiers: [])
            .disabled(!reviewing)
        Button("Forward 5 Seconds") { model.seek(.by(secs: 5)) }
            .keyboardShortcut(.rightArrow, modifiers: [])
            .disabled(!reviewing)
        Button("Back 30 Seconds") { model.seek(.by(secs: -30)) }
            .keyboardShortcut(.leftArrow, modifiers: .shift)
            .disabled(!reviewing)
        Button("Forward 30 Seconds") { model.seek(.by(secs: 30)) }
            .keyboardShortcut(.rightArrow, modifiers: .shift)
            .disabled(!reviewing)
        Button("Previous Marker") { model.seek(.previousMarker) }
            .keyboardShortcut(.leftArrow, modifiers: .option)
            .disabled(!reviewing)
        Button("Next Marker") { model.seek(.nextMarker) }
            .keyboardShortcut(.rightArrow, modifiers: .option)
            .disabled(!reviewing)
        Divider()
        Button("Record") { model.record() }
            .keyboardShortcut("r", modifiers: [])
            .disabled(reviewing || rolling)
        Button(transport == .paused ? "Resume" : "Pause Recording") { model.togglePause() }
            .keyboardShortcut("p", modifiers: [])
            .disabled(!rolling)
        Button("Stop") { model.confirmingStop = true }
            .keyboardShortcut(".")
            .disabled(!rolling)
        Divider()
        Button("Mark Take") { model.markTake() }
            .keyboardShortcut("t", modifiers: [])
            .disabled(transport != .recording && !reviewing)
        Button("Name Take…") { model.nameSegmentHere() }
            .keyboardShortcut("n", modifiers: [])
            .disabled(!hasSegments)
        if !rolling {
            Button("Add Marker") { model.dropMarker() }
                .keyboardShortcut("m", modifiers: [])
                .disabled(!reviewing)
        }
        Button("Delete Marker") { model.deleteMarker() }
            .keyboardShortcut(.delete, modifiers: [])
            .disabled(!(rolling || reviewing))
    }
}

/// The View menu's takes list, on the TUI's L, and zoom.
struct ZoomCommands: View {
    let model: EngineModel

    private var inSession: Bool { model.snapshot?.session != nil }

    var body: some View {
        Divider()
        Button(model.showingTakes ? "Hide Takes" : "Show Takes") { model.toggleTakes() }
            .keyboardShortcut("l", modifiers: [])
            .disabled(!inSession)
        Divider()
        Button("Zoom In") { model.zoomLanes(in: true) }
            .keyboardShortcut(.rightArrow, modifiers: .command)
            .disabled(!inSession)
        Button("Zoom Out") { model.zoomLanes(in: false) }
            .keyboardShortcut(.leftArrow, modifiers: .command)
            .disabled(!inSession)
        Button("Zoom to Fit") { model.zoom.reset() }
            .keyboardShortcut("z", modifiers: [])
            .disabled(model.snapshot?.review == nil || model.zoom.fitsAll)
        Button("Taller Tracks") { model.zoom.taller(true) }
            .keyboardShortcut(.downArrow, modifiers: .command)
            .disabled(!inSession)
        Button("Shorter Tracks") { model.zoom.taller(false) }
            .keyboardShortcut(.upArrow, modifiers: .command)
            .disabled(!inSession)
        Divider()
    }
}

/// Closing the window leaves a recording running; quitting asks first.
@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    let model = EngineModel()
    private var keyMonitor: Any?

    /// Single keys like Space and T are transport commands, as in a DAW,
    /// so the menu hears them before whatever view has focus, which might
    /// otherwise scroll or select with them. A field being typed in, or a
    /// dialog, keeps its keys.
    func applicationDidFinishLaunching(_ notification: Notification) {
        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            let held = event.modifierFlags.intersection([.command, .option, .control])
            let taken = MainActor.assumeIsolated {
                guard held.isEmpty, let window = event.window, !window.isSheet,
                      window.attachedSheet == nil, !(window.firstResponder is NSText)
                else { return false }
                return NSApp.mainMenu?.performKeyEquivalent(with: event) ?? false
            }
            return taken ? nil : event
        }
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        if model.isRolling {
            guard confirm(
                "You're recording.",
                detail: "Quitting stops the recording, and a session only records once.",
                keep: "Keep Recording",
                quit: "Stop and Quit"
            ) else { return .terminateCancel }
            model.stop()
        }
        let bounces = model.bouncesInFlight
        if bounces > 0 {
            guard confirm(
                bounces == 1 ? "A bounce is still running." : "\(bounces) bounces are still running.",
                detail: "Unfinished bounces start again the next time the session is opened.",
                keep: "Cancel",
                quit: "Quit Anyway"
            ) else { return .terminateCancel }
        }
        return .terminateNow
    }

    private func confirm(_ message: String, detail: String, keep: String, quit: String) -> Bool {
        let alert = NSAlert()
        alert.messageText = message
        alert.informativeText = detail
        alert.addButton(withTitle: keep)
        alert.addButton(withTitle: quit).hasDestructiveAction = true
        return alert.runModal() == .alertSecondButtonReturn
    }
}
