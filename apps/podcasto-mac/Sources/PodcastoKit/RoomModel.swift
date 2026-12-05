import Combine
import Foundation

/// What the room models need from the live call (fakes in tests).
public protocol LiveAudioAPI: AnyObject {
    func start() throws
    func stop()
    var muted: Bool { get set }
    func takeInputPeak() -> Float
    /// Everyone else's loudest sample since the last call, by participant id.
    func takePeerPeaks() -> [UInt32: Float]
    /// False when the call runs without echo cancellation.
    var echoCancelled: Bool { get }
}

/// Said next to the call when it runs without echo cancellation.
public enum LiveAudioNote {
    public static let noEchoCancellation =
        "Yankı engelleme bu Mac'te açılamadı; canlı ses onsuz çalışıyor. Kulaklık kullanın, yoksa karşı taraf kendi sesini yankı olarak duyar."
}

extension LiveAudio: LiveAudioAPI {}

public typealias LiveAudioMaker = (any RoomAudioTransport) -> any LiveAudioAPI

/// What the studio tells the room about its own recording.
@MainActor
public protocol RoomRecordingLink: AnyObject {
    func recordingStarted(sessionId: String, dir: URL?, videoMax: VideoPreset?)
    func recordingStopped()
    func markerAdded(label: String)
}

/// A guest as the host sees them.
public struct GuestRow: Identifiable, Equatable, Sendable {
    public enum Badge: Equatable, Sendable {
        case waiting
        case connected
        case recording(elapsed: String)
        case finished
        case failed(String)
        case offline(since: Date)
    }

    public enum Transfer: Equatable, Sendable {
        case receiving(bytes: UInt64)
        /// The audio is verified; promised video is still arriving.
        case audioDone(bytes: UInt64)
        /// The audio is verified, but the guest left before their video arrived.
        case videoMissing(bytes: UInt64)
        case done
        case refused(String)
    }

    public var id: UInt32
    public var name: String
    public var muted: Bool
    public var badge: Badge
    /// This take's files arriving from the guest; nil before any arrive.
    public var transfer: Transfer?
    /// The guest's video state as they report it; nil when they never sent one.
    public var video: String? = nil
    /// Their live audio level (0…1) as heard here.
    public var level: Float = 0

    /// Their name, or "Konuk N" when they gave none.
    public var displayName: String {
        name.trimmingCharacters(in: .whitespaces).isEmpty ? "Konuk \(id)" : name
    }
}

/// The host's room: invite link, guests and their controls. Polled ~20 times a second.
@MainActor
public final class RoomModel: ObservableObject, RoomRecordingLink {
    @Published public private(set) var isOpen = false
    @Published public private(set) var link = ""
    /// The address put in the link (editable: e.g. a Tailscale or public address).
    @Published public var address = ""
    @Published public private(set) var guests: [GuestRow] = []
    @Published public var errorMessage: String?
    /// Shown with the call when it runs without echo cancellation.
    @Published public private(set) var liveAudioNote: String?

    private let factory: any RoomFactory
    private let makeAudio: LiveAudioMaker
    private var room: (any HostRoomAPI)?
    private var audio: (any LiveAudioAPI)?
    private var peerLevels = PeerLevels()
    private var statuses: [UInt32: GuestRecordingStatus] = [:]
    /// Guests in the room now (admitted); only they can still send their video.
    private var present: Set<UInt32> = []
    private var offlineSince: [UInt32: Date] = [:]
    /// Per guest, per take: a take can still be arriving while the next one records.
    private var transfers: [UInt32: [String: GuestTransferStatus]] = [:]
    /// Takes in the order they started, to show the oldest one still arriving.
    private var sessionOrder: [String] = []
    /// Guest names seen in this room, kept after a guest leaves.
    private var names: [UInt32: String] = [:]

    public init(factory: any RoomFactory = FFIRoomFactory(),
                makeAudio: @escaping LiveAudioMaker = { LiveAudio(transport: $0) }) {
        self.factory = factory
        self.makeAudio = makeAudio
    }

    public func open(title: String, port: UInt16? = nil) {
        guard room == nil else { return }
        errorMessage = nil
        do {
            let room = try factory.openRoom(title: title, port: port)
            self.room = room
            link = room.info.link
            address = room.info.addrs.first ?? ""
            isOpen = true
            let audio = makeAudio(room)
            self.audio = audio
            do {
                try audio.start()
                liveAudioNote = audio.echoCancelled ? nil : LiveAudioNote.noEchoCancellation
            } catch {
                errorMessage = "Canlı ses açılamadı: \(error.localizedDescription)"
            }
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func close() {
        peerLevels = PeerLevels()
        audio?.stop()
        audio = nil
        liveAudioNote = nil
        room?.close()
        room = nil
        isOpen = false
        link = ""
        guests = []
        statuses = [:]
        offlineSince = [:]
        transfers = [:]
        names = [:]
        sessionOrder = []
    }

    /// Guests with a take whose audio has not all arrived, including ones who left.
    /// (Video still arriving does not keep the audio out of a merge.)
    public var pendingTransferNames: [String] {
        transfers.filter { $0.value.values.contains { !["done", "audio_done"].contains($0.state) } }
            .keys.sorted()
            .map { names[$0] ?? "Konuk \($0)" }
    }

    /// Some guest's files for the current take have not all been verified yet.
    public var hasPendingTransfers: Bool {
        transfers.contains { id, takes in
            takes.values.contains { $0.state != "done" && ($0.state != "audio_done" || present.contains(id)) }
        }
    }

    public func applyAddress() {
        let addrs = address.split(whereSeparator: { $0 == "," || $0.isWhitespace }).map(String.init)
        guard let room, !addrs.isEmpty else { return }
        perform { link = try room.invite(addrs: addrs) }
    }

    public func admit(_ id: UInt32) { perform { try room?.admit(id) } }
    public func reject(_ id: UInt32) { perform { try room?.reject(id) } }
    public func remove(_ id: UInt32) { perform { try room?.remove(id) } }
    public func mute(_ id: UInt32) { perform { try room?.mute(id) } }

    public func recordingStarted(sessionId: String, dir: URL?, videoMax: VideoPreset? = nil) {
        if !sessionOrder.contains(sessionId) { sessionOrder.append(sessionId) }
        perform { _ = try room?.startRecording(sessionId: sessionId, dir: dir, videoMax: videoMax) }
    }
    public func recordingStopped() { perform { try room?.stopRecording() } }
    public func markerAdded(label: String) { perform { try room?.marker(label) } }

    private func perform(_ action: () throws -> Void) {
        do {
            try action()
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func tick(now: Date) {
        guard let room else { return }
        do {
            let (events, participants) = try room.poll()
            for event in events {
                switch event {
                case .guestStatus(let id, let status): statuses[id] = status
                case .guestTransfer(let id, let status):
                    if sessionOrder.contains(status.sessionId) {
                        transfers[id, default: [:]][status.sessionId] = status
                    }
                case .guestDisconnected(let id): offlineSince[id] = now
                case .guestReconnected(let id), .guestAdmitted(let id): offlineSince[id] = nil
                case .guestLeft(let id):
                    statuses[id] = nil
                    offlineSince[id] = nil
                default: break
                }
            }
            for p in participants { names[p.participantId] = p.name }
            present = Set(participants.filter { $0.state == "admitted" }.map(\.participantId))
            peerLevels.update(audio?.takePeerPeaks() ?? [:])
            guests = participants.map { p in
                var r = row(p, now: now)
                r.level = peerLevels.values[p.participantId] ?? 0
                return r
            }
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    private func row(_ p: ParticipantInfo, now: Date) -> GuestRow {
        let badge: GuestRow.Badge
        if p.state == "waiting" {
            badge = .waiting
        } else if p.state == "disconnected" {
            badge = .offline(since: offlineSince[p.participantId] ?? now)
        } else if let s = statuses[p.participantId] {
            switch s.state {
            case "recording": badge = s.failure.map { .failed($0) } ?? .recording(elapsed: formatElapsed(frames: s.elapsedFrames))
            case "finished": badge = .finished
            default: badge = .failed(s.failure ?? "Kayıt başarısız")
            }
        } else {
            badge = .connected
        }
        let takes = sessionOrder.compactMap { transfers[p.participantId]?[$0] }
        let shown = takes.first { $0.state != "done" } ?? takes.last
        let transfer: GuestRow.Transfer? = shown.map { t in
            switch t.state {
            case "done": .done
            case "audio_done" where p.state == "admitted": .audioDone(bytes: t.receivedBytes)
            case "audio_done": .videoMissing(bytes: t.receivedBytes)
            case "refused": .refused(t.message ?? "Aktarım reddedildi.")
            default: .receiving(bytes: t.receivedBytes)
            }
        }
        return GuestRow(id: p.participantId, name: p.name, muted: p.muted, badge: badge, transfer: transfer,
                        video: statuses[p.participantId]?.video)
    }
}
