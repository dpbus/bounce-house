import SwiftUI

/// A name in curly quotes, as dialogs and labels show one.
func quoted(_ name: String) -> String {
    "\u{201C}\(name)\u{201D}"
}

@MainActor
extension Binding where Value == Bool {
    /// True while `value` holds something; setting false clears it.
    init<T>(present value: Binding<T?>) {
        self.init { value.wrappedValue != nil } set: { if !$0 { value.wrappedValue = nil } }
    }
}

func describe(_ error: Error) -> String {
    switch error {
    case let EngineError.Refused(reason): reason.text
    case let EngineError.InputUnavailable(message): "Couldn't open the input: \(message)."
    case let EngineError.SessionUnreadable(message): "Couldn't read that session: \(message)."
    case let EngineError.Failed(message): message
    default: error.localizedDescription
    }
}

extension Refusal {
    var text: String {
        switch self {
        case .notWhileRecording: "Stop recording first."
        case .notWhilePlaying: "Stop playback first."
        case .notRecording: "Not recording."
        case .paused: "Recording is paused."
        case .notPaused: "Recording isn't paused."
        case .alreadyRecorded: "This session is already recorded. Start a new session to record again."
        case .nothingArmed: "Add a channel to record."
        case .noSegments: "Mark a take first."
        case .noMarkerToRemove: "There's no marker to remove."
        case .notOnMarker: "The playhead isn't on a marker."
        case .insideTake: "That's inside a take. Rename or merge the take instead."
        case .takeBoundary: "A take starts or ends here."
        case .nothingRecorded: "Nothing has been recorded yet."
        case .noOutputDevice: "There's no output device to play through."
        case let .outputRateUnsupported(rate): "The output device can't play \(rate / 1000) kHz audio."
        case .noSession: "No session is open."
        case .bouncing: "Wait for the takes to finish bouncing."
        case .lastTrack: "A session keeps at least one track."
        }
    }
}
