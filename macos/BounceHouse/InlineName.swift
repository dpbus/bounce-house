import SwiftUI

/// A name that a double-click turns into a field to rename it in place.
/// Return keeps what's typed; Escape, or clicking anywhere else, keeps
/// nothing. The field floats over the name, so the row keeps its
/// height. A single click, if it does something, waits to be sure it
/// isn't the first of two.
struct InlineName: View {
    let shown: String
    let offered: String
    let prompt: String
    @Binding var editing: Bool
    var editable = true
    let commit: (String) -> Void
    var tapped: (() -> Void)?
    @State private var typed = ""
    @State private var clicks = ClicksElsewhere()
    @FocusState private var focused: Bool

    var body: some View {
        Text(shown)
            .opacity(editing ? 0 : 1)
            .frame(maxWidth: editing ? .infinity : nil, alignment: .leading)
            .onTapGesture(count: 2) {
                if editable { editing = true }
            }
            .onTapGesture { tapped?() }
            .overlay {
                if editing {
                    field
                }
            }
    }

    private var field: some View {
        TextField(prompt, text: $typed)
            .textFieldStyle(.roundedBorder)
            .padding(.leading, -6)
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
