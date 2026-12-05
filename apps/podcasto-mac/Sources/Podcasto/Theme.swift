import SwiftUI

/// Colours from the studio design (claudedocs/ux-tasarim.html). Red is used only for
/// "recording" and the top of the level meters.
enum Theme {
    static let window = Color(hex: 0x1B1C1F)
    static let panel = Color(hex: 0x232428)
    static let control = Color(hex: 0x2E3035)
    static let track = Color(hex: 0x3A3C42)
    static let text = Color(hex: 0xE9E9EB)
    static let muted = Color(hex: 0x9A9CA3)
    static let record = Color(hex: 0xE5262B)
    static let ok = Color(hex: 0x3FC07C)
    static let warn = Color(hex: 0xF0A830)
    static let meterMid = Color(hex: 0xF0C040)
    static let live = Color(hex: 0x6D95FF)
}

extension Color {
    init(hex: UInt32) {
        self.init(
            red: Double((hex >> 16) & 0xFF) / 255,
            green: Double((hex >> 8) & 0xFF) / 255,
            blue: Double(hex & 0xFF) / 255
        )
    }
}

struct PanelStyle: ViewModifier {
    func body(content: Content) -> some View {
        content
            .padding(14)
            .background(Theme.panel, in: RoundedRectangle(cornerRadius: 10))
            .overlay(RoundedRectangle(cornerRadius: 10).stroke(.white.opacity(0.06)))
    }
}

extension View {
    func panel() -> some View { modifier(PanelStyle()) }
}

struct SectionTitle: View {
    let text: String
    var body: some View {
        Text(text.uppercased(with: Locale(identifier: "tr_TR")))
            .font(.system(size: 11, weight: .semibold))
            .tracking(0.6)
            .foregroundStyle(Theme.muted)
    }
}

/// The red record button of the design; keeps its colour when the window is inactive.
struct RecordButtonStyle: ButtonStyle {
    @Environment(\.isEnabled) private var isEnabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 13, weight: .bold))
            .padding(.horizontal, 14)
            .padding(.vertical, 7)
            .background(Theme.record.opacity(configuration.isPressed ? 0.8 : 1), in: RoundedRectangle(cornerRadius: 8))
            .foregroundStyle(.white)
            .opacity(isEnabled ? 1 : 0.4)
    }
}
