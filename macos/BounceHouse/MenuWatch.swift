import AppKit

/// Says when a context menu opens, from a right-click or Control-click,
/// and when it closes, so whatever it opened on can be marked meanwhile.
@MainActor
final class MenuWatch {
    private var monitor: Any?
    private var observer: (any NSObjectProtocol)?

    func watch(opened: @escaping @MainActor () -> Void, closed: @escaping @MainActor () -> Void) {
        stop()
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.rightMouseDown, .leftMouseDown]) { event in
            if event.type == .rightMouseDown || event.modifierFlags.contains(.control) {
                MainActor.assumeIsolated { opened() }
            }
            return event
        }
        observer = NotificationCenter.default.addObserver(
            forName: NSMenu.didEndTrackingNotification, object: nil, queue: .main
        ) { _ in
            MainActor.assumeIsolated { closed() }
        }
    }

    func stop() {
        if let monitor {
            NSEvent.removeMonitor(monitor)
        }
        if let observer {
            NotificationCenter.default.removeObserver(observer)
        }
        monitor = nil
        observer = nil
    }
}
