import Foundation

/// When automatic updates may run. Checking downloads the next version in the
/// background, and installing relaunches the app: neither may compete with a
/// recording, a live call or a merge, so they wait until the app is idle.
public enum UpdatePolicy {
    /// What the app is doing right now.
    public struct Activity: Equatable, Sendable {
        public var recording: Bool
        /// Joined a host's room as a guest (connecting, waiting or in the call).
        public var guestSession: Bool
        public var roomOpen: Bool
        public var transfersPending: Bool
        public var merging: Bool

        public init(recording: Bool = false, guestSession: Bool = false, roomOpen: Bool = false,
                    transfersPending: Bool = false, merging: Bool = false) {
            self.recording = recording
            self.guestSession = guestSession
            self.roomOpen = roomOpen
            self.transfersPending = transfersPending
            self.merging = merging
        }
    }

    /// Why updates must wait, or nil when they may go ahead.
    public static func blocker(_ activity: Activity) -> String? {
        if activity.recording { return "Kayıt sürerken güncelleme denetlenmez; kayıt bitince denenir." }
        if activity.guestSession { return "Görüşme sürerken güncelleme denetlenmez; görüşme bitince denenir." }
        if activity.roomOpen { return "Oda açıkken güncelleme denetlenmez; oda kapanınca denenir." }
        if activity.transfersPending {
            return "Konuk dosyaları aktarılırken güncelleme denetlenmez; aktarım bitince denenir."
        }
        if activity.merging { return "Birleştirme sürerken güncelleme denetlenmez; bitince denenir." }
        return nil
    }

    /// A guest is in a host's session from connecting until it ends.
    public static func isGuestSession(_ phase: JoinModel.Phase) -> Bool {
        switch phase {
        case .connecting, .waiting, .inCall: true
        case .greenRoom, .ended: false
        }
    }
}
