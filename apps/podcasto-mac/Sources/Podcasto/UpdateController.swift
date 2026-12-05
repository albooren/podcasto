import AppKit
import Combine
import PodcastoKit
import Sparkle

/// Automatic updates via Sparkle: checks the appcast once a day, downloads and verifies
/// (EdDSA + Developer ID) a new version in the background and installs it when the app
/// quits. Nothing is checked or downloaded while recording, in a call or merging
/// (`UpdatePolicy`); a check held back that way runs once the app is idle again.
@MainActor
final class UpdateController: NSObject, ObservableObject {
    /// Mirrors Sparkle's persisted "check + download automatically" pair for the settings toggle.
    @Published var automaticallyUpdates: Bool {
        didSet {
            updater.automaticallyChecksForUpdates = automaticallyUpdates
            updater.automaticallyDownloadsUpdates = automaticallyUpdates
        }
    }

    /// What the app is doing now; set once the models exist.
    var activity: () -> UpdatePolicy.Activity = { UpdatePolicy.Activity() }

    // Created after super.init(): the controller needs `self` as its delegate.
    private var controller: SPUStandardUpdaterController!
    private var updater: SPUUpdater { controller.updater }
    /// A scheduled check was held back; run it once the app is idle.
    private var retryWhenIdle = false
    private var idleTimer: Timer?

    /// The running version, for display ("0.3.0").
    static var currentVersion: String {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "?"
    }

    override init() {
        automaticallyUpdates = true
        super.init()
        controller = SPUStandardUpdaterController(startingUpdater: true, updaterDelegate: self,
                                                  userDriverDelegate: nil)
        // Sparkle persists the user's choice; Info.plist only sets the default.
        automaticallyUpdates = updater.automaticallyChecksForUpdates && updater.automaticallyDownloadsUpdates
        idleTimer = Timer.scheduledTimer(withTimeInterval: 60, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.retryIfIdle() }
        }
    }

    /// "Güncellemeleri denetle…": a check the user asked for, with Sparkle's standard UI.
    func checkForUpdates() {
        controller.checkForUpdates(nil)
    }

    private func retryIfIdle() {
        guard retryWhenIdle, automaticallyUpdates, UpdatePolicy.blocker(activity()) == nil else { return }
        retryWhenIdle = false
        updater.checkForUpdatesInBackground()
    }
}

extension UpdateController: SPUUpdaterDelegate {
    /// No check (and so no download or Sparkle window) while the app is busy.
    nonisolated func updater(_ updater: SPUUpdater, mayPerform updateCheck: SPUUpdateCheck) throws {
        let reason = MainActor.assumeIsolated { () -> String? in
            guard let reason = UpdatePolicy.blocker(activity()) else { return nil }
            if updateCheck != .updates { retryWhenIdle = true }
            return reason
        }
        guard let reason else { return }
        throw NSError(domain: "Podcasto.Update", code: 1, userInfo: [NSLocalizedDescriptionKey: reason])
    }
}
