import AppKit
import SwiftUI

/// A scroll over the lanes worth more than scrolling the rows.
enum LaneScroll {
    /// Points sideways, from a swipe or a shift-scroll.
    case sideways(CGFloat)
    /// Points of option-scroll, and where along the view it happened.
    case zoom(CGFloat, x: CGFloat)
}

/// Watches scrolls over the view it backs, since SwiftUI has no
/// scroll-wheel events. Ones `scrolled` takes don't reach the scroll
/// view underneath; it never takes clicks.
struct ScrollCatcher: NSViewRepresentable {
    let leftInset: CGFloat
    let scrolled: (LaneScroll) -> Bool

    func makeNSView(context: Context) -> CatcherView {
        CatcherView()
    }

    func updateNSView(_ view: CatcherView, context: Context) {
        view.leftInset = leftInset
        view.scrolled = scrolled
    }

    static func dismantleNSView(_ view: CatcherView, coordinator: ()) {
        view.stopWatching()
    }

    final class CatcherView: NSView {
        var leftInset: CGFloat = 0
        var scrolled: (LaneScroll) -> Bool = { _ in false }
        private var monitor: Any?

        override func hitTest(_ point: NSPoint) -> NSView? { nil }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            stopWatching()
            guard window != nil else { return }
            monitor = NSEvent.addLocalMonitorForEvents(matching: .scrollWheel) { [weak self] event in
                let delta = (event.scrollingDeltaX, event.scrollingDeltaY, event.hasPreciseScrollingDeltas)
                let place = (event.window, event.locationInWindow, event.modifierFlags)
                let taken = MainActor.assumeIsolated {
                    guard let self, let scroll = self.scroll(delta: delta, at: place) else { return false }
                    return self.scrolled(scroll)
                }
                return taken ? nil : event
            }
        }

        func stopWatching() {
            if let monitor {
                NSEvent.removeMonitor(monitor)
            }
            monitor = nil
        }

        private func scroll(
            delta: (CGFloat, CGFloat, Bool),
            at place: (NSWindow?, NSPoint, NSEvent.ModifierFlags)
        ) -> LaneScroll? {
            guard place.0 === window else { return nil }
            let point = convert(place.1, from: nil)
            guard bounds.contains(point), point.x > leftInset else { return nil }
            let scale: CGFloat = delta.2 ? 1 : 10
            let dx = delta.0 * scale
            let dy = delta.1 * scale
            if place.2.contains(.option) {
                return .zoom(-dy, x: point.x)
            }
            guard abs(dx) > abs(dy) else { return nil }
            return .sideways(dx)
        }
    }
}
