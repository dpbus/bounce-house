import AppKit
import UniformTypeIdentifiers
import AVFoundation
import Observation

/// The app's handle on the engine. Changes go through here, and
/// `snapshot` is what views observe. Meters change every frame, so the
/// one view that draws them reads `engine.meters()` itself instead.
@MainActor
@Observable
final class EngineModel {
    private(set) var engine: AppEngine?
    private(set) var startupError: String?
    private(set) var inputs: [Input] = []
    /// While the devices are being asked what they are, which a stalled
    /// one can stretch out.
    private(set) var findingInputs = false
    let zoom = LaneZoom()
    /// The takes list beside the tracks, which L toggles as in the TUI.
    var showingTakes = true
    /// The sheet of every input, to add or name, on the TUI's C.
    var choosingChannels = false
    /// The take or segment whose name is being asked for.
    var naming: NamingTarget?
    private(set) var snapshot: Snapshot?
    private(set) var recentSessions: [PastSession] = []
    var selectedInput: String?
    private(set) var templates: [TemplateInfo] = []
    /// The template a new session starts from, by key; none starts it
    /// empty.
    var selectedTemplate: String?
    /// The template the last session changed, by name, until it's
    /// updated or put off.
    private(set) var templateOffer: String?
    var savingTemplate = false
    var renamingSession = false
    var message: String?
    var confirmingStop = false

    /// Held while recording so App Nap and idle sleep leave it alone.
    private var activity: NSObjectProtocol?

    init() {
        do {
            engine = try AppEngine()
            refreshInputs()
            Task { await keepRefreshing() }
        } catch {
            startupError = describe(error)
        }
    }

    /// Picks up what the engine changed on its own: the clock, bounces
    /// finishing, a device going away.
    private func keepRefreshing() async {
        while !Task.isCancelled {
            refresh()
            try? await Task.sleep(for: .milliseconds(100))
        }
    }

    private func refresh() {
        guard let fresh = engine?.snapshot() else { return }
        if fresh.session != snapshot?.session {
            zoom.reset()
        }
        if fresh != snapshot {
            snapshot = fresh
        }
        if fresh.transport == .playing {
            followPlayhead()
        }
    }

    /// Pages the lanes to keep the playhead in view, in review.
    private func followPlayhead() {
        if let review = snapshot?.review, let engine {
            zoom.follow(engine.clockMillis(), length: review.lengthMillis)
        }
    }

    /// Asked fresh rather than from `snapshot`, which can be a tenth of
    /// a second old.
    var isRolling: Bool {
        switch engine?.snapshot().transport {
        case .recording, .paused: true
        default: false
        }
    }

    var bouncesInFlight: UInt32 {
        engine?.snapshot().bouncesInFlight ?? 0
    }

    /// Asks the devices off the main thread, so one that doesn't answer
    /// can't freeze the app.
    func refreshInputs() {
        guard let engine, !findingInputs else { return }
        findingInputs = true
        Task {
            let (found, last) = await Task.detached { (engine.inputs(), engine.lastInput()) }.value
            inputs = found
            if !found.contains(where: { $0.name == selectedInput }) {
                selectedInput = found.first { $0.name == last }?.name ?? found.first?.name
            }
            findingInputs = false
        }
    }

    /// Opens a session on the chosen input, saying whether it did.
    func startSession() async -> Bool {
        guard let engine, let input = selectedInput else { return false }
        let template = selectedTemplate
        if needsMicrophone(input), await !AVCaptureDevice.requestAccess(for: .audio) {
            message = "Bounce House can't hear your inputs without microphone access. Turn it on in System Settings › Privacy & Security › Microphone."
            return false
        }
        defer { refresh() }
        do {
            try await Task.detached { try engine.startSession(input: input, template: template) }.value
            templateOffer = nil
            message = nil
            refresh()
            choosingChannels = snapshot?.channels.contains(where: \.armed) == false
            return true
        } catch let EngineError.InputUnavailable(why) {
            message = "Couldn't open \(input): \(why)."
            refreshInputs()
        } catch {
            message = describe(error)
        }
        return false
    }

    /// Reads the templates folder again, offering the template the last
    /// session started from.
    func refreshTemplates() {
        guard let engine else { return }
        listTemplates()
        selectedTemplate = engine.lastTemplate()
        templateOffer = engine.templateOffer()
    }

    func listTemplates() {
        templates = engine?.templates() ?? []
    }

    /// Saves the session's setup as a template, saying whether it did.
    func saveTemplate(as name: String) -> Bool {
        let done = perform { try engine?.saveTemplate(name: name.trimmingCharacters(in: .whitespaces)) }
        if done {
            listTemplates()
        }
        return done
    }

    func updateTemplate() {
        if perform({ try engine?.updateTemplate() }) {
            templateOffer = nil
            listTemplates()
        }
    }

    /// Leaves the template as it was. Starting a session drops the offer
    /// for good.
    func putOffTemplateUpdate() {
        templateOffer = nil
    }

    /// Closes the session to choose an input again, saying whether it
    /// did. Refused while recording.
    func goHome() -> Bool {
        let done = perform { try engine?.goHome() }
        if done {
            refreshInputs()
        }
        return done
    }

    /// Where sessions, bounces and templates go, for the settings window.
    private(set) var folders: Folders?

    func refreshFolders() {
        folders = engine?.folders()
    }

    /// Throws, rather than showing a message in the session window, so
    /// the settings window can say what went wrong itself.
    func setFolders(_ new: Folders) throws {
        try engine?.setFolders(folders: new)
        refreshFolders()
        refreshRecentSessions()
        listTemplates()
    }

    func refreshRecentSessions() {
        do {
            recentSessions = try engine?.recentSessions() ?? []
        } catch {
            recentSessions = []
            message = describe(error)
        }
    }

    /// Opens a saved session for review, saying whether it did.
    func openSession(_ path: String) -> Bool {
        perform { try engine?.openSession(path: path) }
    }

    /// Opens the session a `.bhsession` file, or its folder, belongs to.
    func openSession(at url: URL) -> Bool {
        let folder = url.pathExtension == UTType.session.preferredFilenameExtension ? url.deletingLastPathComponent() : url
        return openSession(folder.path)
    }

    func togglePlayback() {
        if snapshot?.transport != .playing {
            zoom.resumeFollowing()
        }
        perform { try engine?.togglePlayback() }
    }

    /// Pages the lanes to wherever the playhead lands, as playing does.
    func seek(_ to: Seek) {
        perform { try engine?.seek(to: to) }
        zoom.resumeFollowing()
        followPlayhead()
    }

    /// Live, before recording: the only time the channels can change.
    var canChooseChannels: Bool {
        guard let snapshot, snapshot.session != nil, snapshot.review == nil else { return false }
        return snapshot.transport == .idle
    }

    func toggleArmed(_ channel: UInt16) {
        perform { try engine?.toggleArmed(channel: channel) }
    }

    /// In review: moves the track's recording to the Trash.
    var canRenameSession: Bool {
        snapshot?.session != nil && !isRolling
    }

    func renameSession(_ name: String) {
        perform { try engine?.renameSession(name: name) }
    }

    /// Renames a session in the recent list.
    func renameSavedSession(_ path: String, _ name: String) {
        perform { try engine?.renameSavedSession(path: path, name: name) }
        refreshRecentSessions()
    }

    func deleteTrack(_ channel: UInt16) {
        perform { try engine?.removeTrack(channel: channel) }
    }

    func setLabel(_ channel: UInt16, _ label: String) {
        let name = label.trimmingCharacters(in: .whitespaces)
        perform { try engine?.setLabel(channel: channel, label: name.isEmpty ? nil : name) }
    }

    func record() {
        guard perform({ try engine?.startRecording() }) else { return }
        activity = ProcessInfo.processInfo.beginActivity(
            options: .userInitiated,
            reason: "Recording"
        )
    }

    func stop() {
        perform { try engine?.stopRecording() }
        if let activity {
            ProcessInfo.processInfo.endActivity(activity)
        }
        activity = nil
    }


    /// Zooms review in or out, or live steps to a shorter or longer
    /// window.
    func zoomLanes(in zoomingIn: Bool) {
        guard let snapshot else { return }
        if let review = snapshot.review {
            let anchor = zoom.anchor(at: engine?.clockMillis() ?? 0, length: review.lengthMillis)
            zoom.zoom(by: zoomingIn ? 0.5 : 2, around: anchor, length: review.lengthMillis)
        } else if let window = snapshot.waveformWindowSecs {
            setWaveformWindow(zoomingIn ? window / 2 : window * 2)
        }
    }

    func setWaveformWindow(_ secs: UInt64) {
        perform { try engine?.setWaveformWindow(secs: secs) }
    }

    func togglePause() {
        if snapshot?.transport == .paused {
            perform { try engine?.resume() }
        } else {
            perform { try engine?.pause() }
        }
    }

    /// Marks a take with a stand-in name and asks for a real one.
    func markTake() {
        guard perform({ try engine?.markTake() }) else { return }
        naming = engine?.markedTarget()
    }

    /// Asks for a name for the segment you're on, as the TUI's N does.
    func nameSegmentHere() {
        naming = engine?.namingTarget()
    }

    func name(_ target: NamingTarget, as name: String) {
        if let take = target.takeId {
            renameTake(take, to: name)
        } else {
            nameSegment(target.segment, as: name)
        }
    }

    func nameSegment(_ segment: UInt64, as name: String) {
        perform { try engine?.nameSegment(segment: segment, name: name) }
    }

    func dropMarker() {
        perform { try engine?.dropMarker() }
    }

    func deleteMarker() {
        perform { try engine?.deleteMarker() }
    }

    func mergePreview(_ segment: UInt64, into direction: MergeDirection) -> MergePreview? {
        engine?.mergePreview(segment: segment, direction: direction)
    }

    func merge(_ segment: UInt64, into direction: MergeDirection) {
        perform { try engine?.mergeSegments(segment: segment, direction: direction) }
    }

    /// Whether the session has bounces to show, from what's on hand
    /// rather than asking the disk on every redraw. Every take bounces.
    var hasBounces: Bool {
        !(snapshot?.takes.isEmpty ?? true)
    }

    /// In review, once a take's bounce has finished or failed. Takes
    /// still bouncing are already reading the tracks as they are now.
    var canBounceAllAgain: Bool {
        guard let snapshot, snapshot.review != nil else { return false }
        return snapshot.takes.contains { $0.bounce == .done || $0.bounce == .failed }
    }

    /// Bounces the take again from the tracks as they are now.
    func bounceAgain(take: String) {
        perform { try engine?.rebounceTake(id: take) }
    }

    func bounceAllAgain() {
        perform { try engine?.rebounceAll() }
    }

    func showBouncesInFinder() {
        if let folder = engine?.bouncesFolder() {
            NSWorkspace.shared.open(URL(fileURLWithPath: folder, isDirectory: true))
        }
    }

    func showInFinder(take: String) {
        if let file = engine?.bounceFile(id: take) {
            NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: file)])
        }
    }

    func deleteTake(_ id: String) {
        perform { try engine?.deleteTake(id: id) }
    }

    func renameTake(_ id: String, to name: String) {
        perform { try engine?.renameTake(id: id, name: name) }
    }

    @discardableResult
    private func perform(_ change: () throws -> Void) -> Bool {
        defer { refresh() }
        do {
            try change()
            message = nil
            return true
        } catch {
            message = describe(error)
            return false
        }
    }

    private func needsMicrophone(_ input: String) -> Bool {
        #if DEBUG
        return !input.hasPrefix("Fake (")
        #else
        return true
        #endif
    }
}
