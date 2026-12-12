import SwiftUI

@main
struct BounceHouseApp: App {
    @State private var model = EngineModel()

    var body: some Scene {
        Window("Bounce House", id: "main") {
            ContentView()
                .environment(model)
        }
        .commands {
            CommandMenu("Transport") {
                Button("Record") { model.record() }
                    .keyboardShortcut("r")
                Button("Stop") { model.confirmingStop = true }
                    .keyboardShortcut(".")
            }
        }
    }
}
