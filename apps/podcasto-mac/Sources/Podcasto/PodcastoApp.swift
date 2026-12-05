import AppKit
import PodcastoKit
import SwiftUI

@main
struct PodcastoApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate
    @StateObject private var model = StudioModel(synthetic: PodcastoApp.syntheticChannels)

    /// `PODCASTO_SYNTHETIC=2` records a test tone instead of a microphone (demos, testing).
    static var syntheticChannels: Int? {
        ProcessInfo.processInfo.environment["PODCASTO_SYNTHETIC"].flatMap(Int.init).flatMap { $0 > 0 ? $0 : nil }
    }

    var body: some Scene {
        Window("Podcasto", id: "studio") {
            StudioView(model: model)
                .frame(minWidth: 820, minHeight: 560)
                .onAppear { appDelegate.model = model }
        }
        .windowStyle(.hiddenTitleBar)
        .commands {
            CommandGroup(replacing: .newItem) {}
            CommandMenu("Kayıt") {
                Button("İşaret ekle") { model.addMarker() }
                    .keyboardShortcut("m", modifiers: .command)
                    .disabled(!model.isRecording)
                Button("Kayıt klasörünü göster") { reveal(model.sessionDir ?? model.sessionsRoot) }
                    .keyboardShortcut("r", modifiers: [.command, .shift])
            }
        }

        Settings {
            SettingsView(model: model)
        }
    }
}

func reveal(_ url: URL) {
    if FileManager.default.fileExists(atPath: url.path) {
        NSWorkspace.shared.activateFileViewerSelecting([url])
    } else {
        NSWorkspace.shared.open(url.deletingLastPathComponent())
    }
}

/// Quitting during a recording asks first, and then stops the recording cleanly so the
/// files are finalized.
@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    weak var model: StudioModel?

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard let model, model.isRecording else { return .terminateNow }
        let alert = NSAlert()
        alert.messageText = "Kayıt sürüyor"
        alert.informativeText = "Çıkarsanız kayıt durdurulur ve dosyalar kapatılır."
        alert.addButton(withTitle: "Vazgeç")
        alert.addButton(withTitle: "Durdur ve çık")
        alert.alertStyle = .warning
        guard alert.runModal() == .alertSecondButtonReturn else { return .terminateCancel }
        model.stop()
        return .terminateNow
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        // The recording keeps going if the window is closed; the Dock icon brings it back.
        false
    }
}
