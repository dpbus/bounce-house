import SwiftUI

/// The neutral dark grays of a pro audio app.
enum Pro {
    static let toolbar = Color(.sRGB, white: 39 / 255)
    static let header = Color(.sRGB, white: 0.155)
    static let lane = Color(.sRGB, white: 20 / 255)
    static let grid = Color(.sRGB, white: 0.145)
    static let rowLine = Color(.sRGB, white: 0.165)
    static let rulerInk = Color(.sRGB, white: 0.72)
    static let control = Color(.sRGB, white: 0.25)
    static let controlInk = Color(.sRGB, white: 0.78)
    static let capsule = Color(.sRGB, white: 0.21)
    static let lcd = Color(.displayP3, red: 16 / 255, green: 16 / 255, blue: 16 / 255)
    static let lcdInk = Color(.sRGB, white: 0.9)
    static let lcdDim = Color(.sRGB, white: 0.3)
    static let lcdLabel = Color(.sRGB, white: 0.5)
    static let inspector = Color(.sRGB, white: 0.15)
    static let paneEdge = Color(.displayP3, red: 53 / 255, green: 53 / 255, blue: 53 / 255)
    static let settingsWindow = Color(.displayP3, red: 30 / 255, green: 30 / 255, blue: 30 / 255)
    static let settingsBox = Color(.displayP3, red: 37 / 255, green: 37 / 255, blue: 37 / 255)
    static let settingsBorder = Color(.displayP3, red: 64 / 255, green: 64 / 255, blue: 64 / 255)
    /// Lightens what's selected or playing: a row, a track's header.
    static let selected = Color(.sRGB, white: 1, opacity: 0.09)
    static let selectedLane = Color(.sRGB, white: 1, opacity: 0.04)
    static let record = Color(red: 0.95, green: 0.23, blue: 0.2)
    static let play = Color(red: 0.2, green: 0.66, blue: 0.32)
}

extension View {
    /// A hairline of light along a pane's top, so it seems to stand a
    /// little proud of the bar above it.
    func paneEdge() -> some View {
        overlay(alignment: .top) { Pro.paneEdge.frame(height: 0.5) }
    }
}
