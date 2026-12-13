import SwiftUI

/// The window the app opens with: pick an input and start a session.
struct WelcomeView: View {
    @Environment(EngineModel.self) private var model
    @Environment(\.openWindow) private var openWindow
    @Environment(\.dismissWindow) private var dismissWindow
    @State private var starting = false

    var body: some View {
        VStack(spacing: 0) {
            VStack(spacing: 8) {
                AppMark()
                    .padding(.bottom, 6)
                Text("Bounce House")
                    .font(.system(size: 30, weight: .semibold))
                Text("Record every input. Name the takes as you go.")
                    .foregroundStyle(.secondary)
            }
            .padding(.top, 40)
            .padding(.bottom, 30)

            if let error = model.startupError {
                ContentUnavailableView(
                    "Couldn't Start",
                    systemImage: "exclamationmark.triangle",
                    description: Text(error)
                )
            } else {
                chooser
            }
        }
        .padding(.bottom, 36)
        .frame(width: 460)
        .fixedSize(horizontal: false, vertical: true)
        .containerBackground(.thickMaterial, for: .window)
    }

    private var chooser: some View {
        @Bindable var model = model
        return VStack(alignment: .leading, spacing: 6) {
            Text("Input")
                .font(.caption.weight(.semibold))
                .foregroundStyle(.secondary)
            HStack {
                Picker("Input", selection: $model.selectedInput) {
                    ForEach(model.inputs, id: \.name) { input in
                        Text(input.name).tag(Optional(input.name))
                    }
                }
                .labelsHidden()
                .fixedSize()
                Button("Refresh Inputs", systemImage: "arrow.clockwise") { model.refreshInputs() }
                    .labelStyle(.iconOnly)
                    .buttonStyle(.borderless)
                    .help("Look for inputs again")
            }
            Text(details)
                .font(.caption)
                .foregroundStyle(.secondary)
            if let message = model.message {
                Text(message)
                    .font(.callout)
                    .foregroundStyle(.red)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.top, 4)
            }
            Button(action: start) {
                Text("Start Session").frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent)
            .controlSize(.large)
            .keyboardShortcut(.defaultAction)
            .disabled(model.selectedInput == nil || starting)
            .padding(.top, 18)
        }
        .frame(width: 340)
    }

    private var details: String {
        guard let input = model.inputs.first(where: { $0.name == model.selectedInput }) else {
            return "No inputs found. Connect an interface and refresh."
        }
        return "\(input.channels) inputs · \(input.sampleRate / 1000) kHz"
    }

    private func start() {
        starting = true
        Task {
            if await model.startSession() {
                openWindow(id: WindowID.session)
                dismissWindow(id: WindowID.welcome)
            }
            starting = false
        }
    }
}

/// A stand-in for the app icon until there is one.
struct AppMark: View {
    var body: some View {
        RoundedRectangle(cornerRadius: 22)
            .fill(LinearGradient(
                colors: [Color(red: 0.95, green: 0.3, blue: 0.25), Color(red: 0.55, green: 0.1, blue: 0.2)],
                startPoint: .top,
                endPoint: .bottom
            ))
            .frame(width: 96, height: 96)
            .overlay {
                Image(systemName: "waveform")
                    .font(.system(size: 46, weight: .semibold))
                    .foregroundStyle(.white)
            }
            .shadow(color: .black.opacity(0.35), radius: 8, y: 4)
            .accessibilityHidden(true)
    }
}
