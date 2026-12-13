import Observation
import SwiftUI

/// How far in the lanes are zoomed: which stretch of a
/// recording is in view, and how tall the rows are.
@MainActor
@Observable
final class LaneZoom {
    static let rowHeights: ClosedRange<CGFloat> = 28...240
    /// Peaks are kept a tenth of a second apart; closer than this they
    /// only get blockier.
    static let shortestSpanMillis: Double = 2_000

    /// Where the view starts and how much it shows, as shares of the
    /// recording.
    private(set) var start: Double = 0
    private(set) var span: Double = 1
    /// Every track's height, unless dragged to its own.
    private(set) var rowHeight: CGFloat = 60
    private var heights: [UInt16: CGFloat] = [:]
    /// Off once the view is scrolled or zoomed by hand, so playing
    /// doesn't undo it.
    @ObservationIgnored private var following = true

    var fitsAll: Bool { span >= 1 }

    func reset() {
        start = 0
        span = 1
        following = true
    }

    /// Where in the view, from 0 to 1, a moment falls; the middle if
    /// it's out of view.
    func anchor(at millis: UInt64, length: UInt64) -> Double {
        let at = share(millis, of: length)
        guard at >= start, at <= start + span else { return 0.5 }
        return (at - start) / span
    }

    /// Scales the span by `factor`, keeping what's at `anchor` (0 to 1
    /// across the view) where it is.
    func zoom(by factor: Double, around anchor: Double, length: UInt64) {
        let shortest = min(Self.shortestSpanMillis / Double(max(length, 1)), 1)
        let focus = start + span * anchor
        span = min(max(span * factor, shortest), 1)
        place(focus - span * anchor)
        following = false
    }

    /// Moves the view by `views` of itself.
    func pan(by views: Double) {
        place(start + span * views)
        following = false
    }

    /// Pages to keep the playhead in view while playing. After the
    /// view was moved by hand, waits for the playhead to come into view.
    func follow(_ millis: UInt64, length: UInt64) {
        let at = share(millis, of: length)
        if at >= start, at <= start + span {
            following = true
        } else if following {
            place(at)
        }
    }

    /// Follows the playhead again wherever it is, as when it's moved
    /// or set playing.
    func resumeFollowing() {
        following = true
    }

    func height(of track: UInt16) -> CGFloat {
        heights[track] ?? rowHeight
    }

    func resize(_ track: UInt16, to height: CGFloat) {
        heights[track] = clamped(height)
    }

    /// Puts every track back to the shared height.
    func forgetTrackHeights() {
        heights = [:]
    }

    func resizeAll(to height: CGFloat) {
        rowHeight = clamped(height)
        heights = [:]
    }

    func taller(_ taller: Bool) {
        resizeAll(to: rowHeight * (taller ? 1.4 : 1 / 1.4))
    }

    private func clamped(_ height: CGFloat) -> CGFloat {
        min(max(height, Self.rowHeights.lowerBound), Self.rowHeights.upperBound)
    }

    private func place(_ from: Double) {
        start = min(max(from, 0), 1 - span)
    }

    private func share(_ millis: UInt64, of length: UInt64) -> Double {
        length > 0 ? Double(millis) / Double(length) : 0
    }
}
