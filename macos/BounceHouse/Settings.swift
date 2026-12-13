import SwiftUI
import UniformTypeIdentifiers

/// Where sessions, bounces and templates go, as the TUI's settings
/// screen has them. Changing a folder moves nothing: what's in the old
/// one stays there, and a session keeps bouncing where it started.
struct SettingsView: View {
    let model: EngineModel
    @State private var choosing = false
    @State private var target: Folder = \.bounces
    @State private var problem: String?
    @State private var free: [Folder: UInt64] = [:]
    /// Sessions left in the folder recording moved away from.
    @State private var leftBehind: (count: Int, folder: String)?

    /// One of the three folders, as its place in `Folders`.
    typealias Folder = WritableKeyPath<Folders, String>

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Grid(alignment: .leading, horizontalSpacing: 8, verticalSpacing: 18) {
                row(\.sessions, "Sessions:", "Where recordings are kept")
                row(\.bounces, "Bounces:", "Where new sessions bounce their takes")
                row(\.templates, "Templates:", "Where templates are saved and found")
                GridRow {
                    Color.clear.gridCellUnsizedAxes([.horizontal, .vertical])
                    footer
                }
            }
            .padding(.horizontal, 24)
            .padding(.vertical, 22)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Pro.settingsBox, in: box)
            .overlay(box.strokeBorder(Pro.settingsBorder, lineWidth: 0.5))
        }
        .padding(20)
        .frame(width: 590)
        .background(Pro.settingsWindow)
        .onAppear {
            model.refreshFolders()
            measure()
        }
        .fileImporter(isPresented: $choosing, allowedContentTypes: [.folder]) { result in
            if case .success(let url) = result {
                set(target, to: url.path)
            }
        }
        .fileDialogDefaultDirectory(url(of: target))
    }

    private var box: RoundedRectangle {
        RoundedRectangle(cornerRadius: 6)
    }

    @ViewBuilder
    private var footer: some View {
        if let problem {
            Text(problem).foregroundStyle(.red)
        } else if let leftBehind {
            Text(leftBehind.count == 1 ? "1 session stays in \(leftBehind.folder)" : "\(leftBehind.count) sessions stay in \(leftBehind.folder)")
                .foregroundStyle(.yellow)
        } else {
            Text("Sessions started from now on use these.").foregroundStyle(.secondary)
        }
    }

    private func row(_ folder: Folder, _ title: String, _ note: String) -> some View {
        GridRow(alignment: .firstTextBaseline) {
            Text(title)
                .gridColumnAlignment(.trailing)
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 8) {
                    shownPath(folder)
                    Button("Choose…") {
                        target = folder
                        choosing = true
                    }
                }
                .fixedSize()
                Text(room(folder).map { "\(note) · \($0) free" } ?? note)
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
        }
    }

    /// The folder, in a read-only well with a Finder arrow to open it.
    private func shownPath(_ folder: Folder) -> some View {
        HStack(spacing: 6) {
            Text(path(of: folder))
                .lineLimit(1)
                .truncationMode(.middle)
                .frame(maxWidth: .infinity, alignment: .leading)
            Button("Show in Finder", systemImage: "arrow.right.circle.fill") {
                if let url = url(of: folder) {
                    NSWorkspace.shared.open(url)
                }
            }
            .labelStyle(.iconOnly)
            .buttonStyle(.plain)
            .foregroundStyle(.secondary)
            .help("Show in Finder")
        }
        .padding(.horizontal, 10)
        .frame(width: 330, height: 24)
        .background(.white.opacity(0.06), in: RoundedRectangle(cornerRadius: 5))
    }

    /// The disks holding sessions and bounces, where the audio goes,
    /// asked off the main thread since a sleeping drive is slow to answer.
    private func measure() {
        let sessions = path(of: \.sessions)
        let bounces = path(of: \.bounces)
        Task {
            let room = await Task.detached {
                (freeBytes(folder: sessions), freeBytes(folder: bounces))
            }.value
            free[\.sessions] = room.0
            free[\.bounces] = room.1
        }
    }

    private func room(_ folder: Folder) -> String? {
        free[folder].map(diskSize)
    }

    private func path(of folder: Folder) -> String {
        model.folders?[keyPath: folder] ?? ""
    }

    private func url(of folder: Folder) -> URL? {
        let path = path(of: folder)
        guard !path.isEmpty else { return nil }
        return URL(fileURLWithPath: (path as NSString).expandingTildeInPath, isDirectory: true)
    }

    private func set(_ folder: Folder, to path: String) {
        guard var folders = model.folders else { return }
        folders[keyPath: folder] = path
        let before = model.folders?.sessions
        let recorded = model.recentSessions.count
        do {
            try model.setFolders(folders)
            problem = nil
            if folder == \.sessions, let before, before != model.folders?.sessions, recorded > 0 {
                leftBehind = (recorded, before)
            }
            measure()
        } catch {
            problem = describe(error)
        }
    }
}

/// As the TUI shows it: whole gigabytes, then terabytes to one place.
private func diskSize(_ bytes: UInt64) -> String {
    let gigabytes = Double(bytes) / 1_000_000_000
    return gigabytes >= 1000
        ? String(format: "%.1f TB", gigabytes / 1000)
        : String(format: "%.0f GB", gigabytes)
}
