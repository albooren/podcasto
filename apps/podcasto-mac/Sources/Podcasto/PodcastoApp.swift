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
    @StateObject private var nav = NavigationModel()
    @StateObject private var recordings = RecordingsModel()

    /// `PODCASTO_SYNTHETIC=2` records a test tone instead of a microphone (demos, testing).
    static var syntheticChannels: Int? {
        ProcessInfo.processInfo.environment["PODCASTO_SYNTHETIC"].flatMap(Int.init).flatMap { $0 > 0 ? $0 : nil }
    }

    var body: some Scene {
        Window("Podcasto", id: "studio") {
            MainView(model: model, room: room, join: join, merge: merge, nav: nav, recordings: recordings)
                .frame(minWidth: 1000, minHeight: 600)
                .background(OpenMainWindowBridge(delegate: appDelegate))
                .onAppear {
                    appDelegate.model = model
                    appDelegate.room = room
                    appDelegate.join = join
                    appDelegate.nav = nav
                    appDelegate.startPolling(studio: model, room: room, join: join)
                    appDelegate.openPendingLink()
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
        }
        .windowStyle(.hiddenTitleBar)
        .commands {
            CommandGroup(after: .appInfo) {
                Button("Güncellemeleri denetle…") { updates.checkForUpdates() }
            }
            CommandGroup(replacing: .newItem) {
                OpenJoinPageButton(nav: nav)
            }
            CommandMenu("Kayıt") {
                Button("İşaret ekle") { model.addMarker() }
                    .keyboardShortcut("m", modifiers: .command)
                    .disabled(!model.isRecording)
                Button("Kayıt klasörünü göster") { reveal(model.sessionDir ?? model.sessionsRoot) }
                    .keyboardShortcut("r", modifiers: [.command, .shift])
            }
        }

        Settings {
            SettingsView(model: model, merge: merge, updates: updates)
        }
    }
}

/// ⌘J: the join page, reopening the window if it was closed.
private struct OpenJoinPageButton: View {
    let nav: NavigationModel
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Button("Davete katıl…") {
            nav.page = .join
            openWindow(id: "studio")
        }
        .keyboardShortcut("j", modifiers: .command)
    }
}

/// Gives the app delegate a way to reopen the main window when a link arrives.
private struct OpenMainWindowBridge: View {
    let delegate: AppDelegate
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Color.clear.onAppear { delegate.openMainWindow = { openWindow(id: "studio") } }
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
    weak var room: RoomModel?
    weak var join: JoinModel?
    weak var nav: NavigationModel?
    /// Reopens the main window after it was closed.
    var openMainWindow: (() -> Void)?
    /// A link that arrived before the window was ready.
    private var pendingLink: String?
    private var polling: Task<Void, Never>?

    /// Polls the recorder, the room and the guest session for as long as the app runs, so
    /// they keep going with the window closed or on any page.
    func startPolling(studio: StudioModel, room: RoomModel, join: JoinModel) {
        guard polling == nil else { return }
        polling = Task {
            while !Task.isCancelled {
                if studio.isRecording { studio.tick(now: Date()) }
                if room.isOpen { room.tick(now: Date()) }
                if studio.isRecording {
                    studio.recordHistory(guests: room.guests.filter { $0.badge != .waiting }.map { ($0.id, $0.displayName, $0.level) })
                }
                join.tick()
                try? await Task.sleep(for: .milliseconds(50))
            }
        }
    }

    /// `podcasto://join?…` links (clicked in a browser, Messages, …).
    func application(_ application: NSApplication, open urls: [URL]) {
        guard let url = urls.first(where: { $0.scheme == "podcasto" }) else { return }
        pendingLink = url.absoluteString
        openPendingLink()
        openMainWindow?()
        NSApp.activate()
    }

    /// Shows a link that arrived (maybe before the window existed) on the join page.
    func openPendingLink() {
        guard let link = pendingLink, let nav, let join else { return }
        pendingLink = nil
        nav.openJoin(link: link, join: join)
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
