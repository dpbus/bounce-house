import SwiftUI

/// Every input on the interface, to add to the session or name, as the
/// TUI's channel picker does. Adding an input arms it. A removed input
/// keeps its name, and a template saves the names of all of them.
struct ChannelsSheet: View {
    let model: EngineModel
    @State private var meters = MeterFeed()
    @Environment(\.dismiss) private var dismiss

    private var channels: [Channel] { model.snapshot?.channels ?? [] }

    /// The input, and the template the session started from, if any.
    private var source: String? {
        let parts = [model.snapshot?.input, model.snapshot?.template.map { "from \(quoted($0))" }].compactMap { $0 }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack(alignment: .firstTextBaseline) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Channels").font(.headline)
                    if let source {
                        Text(source).font(.callout).foregroundStyle(.secondary)
                    }
                }
                Spacer()
                Text("\(channels.filter(\.armed).count) of \(channels.count) added")
                    .foregroundStyle(.secondary)
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 12)
            Divider()
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(channels, id: \.index) { channel in
                        ChannelRow(
                            channel: channel,
                            meters: meters,
                            toggle: { model.toggleArmed(channel.index) },
                            rename: { model.setLabel(channel.index, $0) }
                        )
                    }
                }
                .padding(.vertical, 4)
            }
            .frame(height: min(CGFloat(channels.count) * 34 + 8, 440))
            Divider()
            HStack {
                Spacer()
                Button("Done") { dismiss() }
                    .keyboardShortcut(.defaultAction)
            }
            .padding(12)
        }
        .frame(width: 480)
        .onAppear { meters.engine = model.engine }
        .onChange(of: model.canChooseChannels) {
            if !model.canChooseChannels { dismiss() }
        }
    }
}

private struct ChannelRow: View {
    let channel: Channel
    let meters: MeterFeed
    let toggle: () -> Void
    let rename: (String) -> Void
    @State private var typed: String
    @FocusState private var focused: Bool

    init(channel: Channel, meters: MeterFeed, toggle: @escaping () -> Void, rename: @escaping (String) -> Void) {
        self.channel = channel
        self.meters = meters
        self.toggle = toggle
        self.rename = rename
        _typed = State(initialValue: channel.label ?? "")
    }

    var body: some View {
        HStack(spacing: 10) {
            Toggle("Add \(channel.label ?? "Input \(channel.number)")", isOn: Binding { channel.armed } set: { _ in toggle() })
                .labelsHidden()
            Text("\(channel.number)")
                .font(.system(size: 13).monospacedDigit())
                .foregroundStyle(.secondary)
                .frame(width: 24, alignment: .trailing)
            TextField("Input \(channel.number)", text: $typed)
                .textFieldStyle(.roundedBorder)
                .focused($focused)
                .onSubmit(commit)
                .onChange(of: focused) {
                    if !focused { commit() }
                }
                .onDisappear(perform: commit)
            TimelineView(.animation) { frame in
                let meter = meters.meter(channel.index, at: frame.date)
                Canvas { context, size in
                    drawMeter(meter, in: CGRect(x: 0, y: size.height / 2 - 3, width: size.width, height: 6), on: &context)
                }
            }
            .frame(width: 120, height: 20)
            .accessibilityHidden(true)
        }
        .padding(.horizontal, 16)
        .frame(height: 34)
        .onChange(of: channel.label) {
            if !focused { typed = channel.label ?? "" }
        }
    }

    private func commit() {
        if typed.trimmingCharacters(in: .whitespaces) != (channel.label ?? "") {
            rename(typed)
        }
    }
}

/// Every input's meter, fetched once a frame however many rows draw one.
@MainActor
final class MeterFeed {
    var engine: AppEngine?
    private var fetched: [Meter] = []
    private var at = Date.distantPast

    func meter(_ index: UInt16, at date: Date) -> Meter {
        if abs(date.timeIntervalSince(at)) > 1 / 120 {
            fetched = engine?.meters() ?? []
            at = date
        }
        let i = Int(index)
        return i < fetched.count ? fetched[i] : Meter(level: 0, peakHold: 0)
    }
}

/// Names the session's setup to save as a template: which inputs are
/// added, and every input's name.
struct TemplateSaver: View {
    let model: EngineModel
    @State private var name: String
    @Environment(\.dismiss) private var dismiss

    init(model: EngineModel, name: String) {
        self.model = model
        _name = State(initialValue: name)
    }

    private var trimmed: String { name.trimmingCharacters(in: .whitespaces) }
    private var replacing: Bool { model.templates.contains { $0.name == trimmed } }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Save as Template").font(.headline)
            Text("Saves which inputs are added and what every input is called, to start sessions from.")
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            TextField("Name", text: $name)
                .textFieldStyle(.roundedBorder)
            Text(replacing ? "Replaces the template \u{201c}\(trimmed)\u{201d}." : " ")
                .font(.caption)
                .foregroundStyle(.secondary)
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button(replacing ? "Replace" : "Save") {
                    if model.saveTemplate(as: trimmed) { dismiss() }
                }
                .keyboardShortcut(.defaultAction)
                .disabled(trimmed.isEmpty)
            }
        }
        .padding(20)
        .frame(width: 380)
        .onAppear { model.listTemplates() }
    }
}
