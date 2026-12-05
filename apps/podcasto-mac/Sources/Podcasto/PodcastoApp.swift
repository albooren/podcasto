import AppKit
import PodcastoKit
import SwiftUI

@main
struct PodcastoApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate
    @StateObject private var model = StudioModel(synthetic: PodcastoApp.syntheticChannels)
    @StateObject private var room = RoomModel()
    @StateObject private var join = JoinModel(sessionsRoot: FileManager.default.homeDirectoryForCurrentUser)
    @StateObject private var merge = MergeModel()
    @StateObject private var updates = UpdateController()

    /// `PODCASTO_SYNTHETIC=2` records a test tone instead of a microphone (demos, testing).
    static var syntheticChannels: Int? {
        ProcessInfo.processInfo.environment["PODCASTO_SYNTHETIC"].flatMap(Int.init).flatMap { $0 > 0 ? $0 : nil }
    }

    var body: some Scene {
        Window("Podcasto", id: "studio") {
            StudioView(model: model, room: room, merge: merge)
                .frame(minWidth: 820, minHeight: 560)
                .onAppear {
                    appDelegate.model = model
                    appDelegate.room = room
                    appDelegate.join = join
                    // The models live as long as the app, so the closure may hold them.
                    let (studio, room, join, merge) = (model, room, join, merge)
                    updates.activity = {
                        UpdatePolicy.Activity(
                            recording: studio.isRecording,
                            guestSession: UpdatePolicy.isGuestSession(join.phase),
                            roomOpen: room.isOpen,
                            transfersPending: room.hasPendingTransfers || join.hasPendingTransfer,
                            merging: merge.isRunning
                        )
                    }
                }
                .background(OpenJoinBridge(delegate: appDelegate))
        }
        .windowStyle(.hiddenTitleBar)
        .commands {
            CommandGroup(after: .appInfo) {
                Button("Güncellemeleri denetle…") { updates.checkForUpdates() }
            }
            CommandGroup(replacing: .newItem) {
                OpenJoinButton()
            }
            CommandMenu("Kayıt") {
                Button("İşaret ekle") { model.addMarker() }
                    .keyboardShortcut("m", modifiers: .command)
                    .disabled(!model.isRecording)
                Button("Kayıt klasörünü göster") { reveal(model.sessionDir ?? model.sessionsRoot) }
                    .keyboardShortcut("r", modifiers: [.command, .shift])
            }
        }

        Window("Davete katıl", id: "join") {
            JoinView(join: join, studio: model)
        }
        .windowResizability(.contentSize)

        Settings {
            SettingsView(model: model, merge: merge, updates: updates)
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

private struct OpenJoinButton: View {
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Button("Davete katıl…") { openWindow(id: "join") }
            .keyboardShortcut("j", modifiers: .command)
    }
}

/// Gives the app delegate a way to open the join window when a link arrives.
private struct OpenJoinBridge: View {
    let delegate: AppDelegate
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Color.clear.onAppear { delegate.openJoin = { openWindow(id: "join") } }
    }
}

/// Quitting during a recording asks first, and then stops the recording cleanly so the
/// files are finalized.
@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    weak var model: StudioModel?
    weak var room: RoomModel?
    weak var join: JoinModel?
    var openJoin: (() -> Void)?
    /// A link that arrived before the window was ready.
    private var pendingLink: String?

    /// `podcasto://join?…` links (clicked in a browser, Messages, …).
    func application(_ application: NSApplication, open urls: [URL]) {
        guard let url = urls.first(where: { $0.scheme == "podcasto" }) else { return }
        if let join, join.phase == .greenRoom {
            join.link = url.absoluteString
        } else if join == nil {
            pendingLink = url.absoluteString
        }
        openJoin?()
        NSApp.activate()
    }

    func applicationDidBecomeActive(_ notification: Notification) {
        if let link = pendingLink, let join {
            pendingLink = nil
            if join.phase == .greenRoom { join.link = link }
            openJoin?()
        }
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        if let model, model.isRecording {
            let alert = NSAlert()
            alert.messageText = "Kayıt sürüyor"
            alert.informativeText = "Çıkarsanız kayıt durdurulur ve dosyalar kapatılır."
            alert.addButton(withTitle: "Vazgeç")
            alert.addButton(withTitle: "Durdur ve çık")
            alert.alertStyle = .warning
            guard alert.runModal() == .alertSecondButtonReturn else { return .terminateCancel }
            model.stop()
        }
        if join?.hasPendingTransfer == true || room?.hasPendingTransfers == true {
            let alert = NSAlert()
            alert.messageText = "Aktarım sürüyor"
            alert.informativeText = join?.hasPendingTransfer == true
                ? join?.leaveWarning ?? ""
                : "Konuk kayıtları henüz tamamen gönderilmedi. Çıkarsanız aktarım yarım kalır; dosyalar konuğun Mac'inde durur."
            alert.addButton(withTitle: "Vazgeç")
            alert.addButton(withTitle: "Yine de çık")
            alert.alertStyle = .warning
            guard alert.runModal() == .alertSecondButtonReturn else { return .terminateCancel }
        }
        // Leaving finalizes a guest's local recording; closing the room tells guests.
        join?.leave(force: true)
        room?.close()
        // The open video segment is finished and renamed before the app goes.
        let (model, join) = (self.model, self.join)
        Task { @MainActor in
            await model?.settleVideo()
            await join?.settleVideo()
            NSApp.reply(toApplicationShouldTerminate: true)
        }
        return .terminateLater
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        // The recording keeps going if the window is closed; the Dock icon brings it back.
        false
    }
}
