import SwiftUI

@main
struct BounceHouseApp: App {
    @NSApplicationDelegateAdaptor private var delegate: AppDelegate

    var body: some Scene {
        Window("Bounce House", id: "main") {
            ContentView()
                .frame(minWidth: 1000, minHeight: 600)
                .environment(delegate.model)
        }
        .defaultSize(width: 1200, height: 760)
        .commands {
            CommandMenu("Transport") {
                Button("Record") { delegate.model.record() }
                    .keyboardShortcut("r")
                Button("Stop") { delegate.model.confirmingStop = true }
                    .keyboardShortcut(".")
            }
        }
    }
}

/// Closing the window leaves a recording running; quitting asks first.
@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    let model = EngineModel()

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
