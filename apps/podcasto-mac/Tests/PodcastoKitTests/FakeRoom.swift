import Foundation
@testable import PodcastoKit

final class FakeLiveAudio: LiveAudioAPI, @unchecked Sendable {
    var started = false
    var stopped = false
    var startError: Error?
    var muted = false
    var peak: Float = 0.5
    var echoCancelled = true
    func start() throws {
        if let startError { throw startError }
        started = true
    }
    func stop() { stopped = true }
    func takeInputPeak() -> Float { peak }
    var peerPeaks: [UInt32: Float] = [:]
    func takePeerPeaks() -> [UInt32: Float] { peerPeaks }
}

final class FakeHostRoom: HostRoomAPI, @unchecked Sendable {
    var info = HostRoomInfo(roomId: "r1", port: 4000, addrs: ["192.168.1.5:4000"], link: "podcasto://join?a=192.168.1.5:4000")
    var calls: [String] = []
    var pending: [HostRoomEvent] = []
    var participants: [ParticipantInfo] = []
    var closed = false
    func admit(_ pid: UInt32) throws { calls.append("admit \(pid)") }
    func reject(_ pid: UInt32) throws { calls.append("reject \(pid)") }
    func remove(_ pid: UInt32) throws { calls.append("remove \(pid)") }
    func mute(_ pid: UInt32) throws { calls.append("mute \(pid)") }
    var lastStartDir: URL?
    var lastVideoMax: VideoPreset?
    func startRecording(sessionId: String, dir: URL?, videoMax: VideoPreset?) throws -> UInt64 {
        calls.append("start \(sessionId)")
        lastStartDir = dir
        lastVideoMax = videoMax
        return 42
    }
    func stopRecording() throws { calls.append("stop") }
    func marker(_ label: String) throws { calls.append("marker \(label)") }
    func invite(addrs: [String]) throws -> String {
        calls.append("invite \(addrs.joined(separator: ","))")
        return "podcasto://join?a=\(addrs.joined(separator: "&a="))"
    }
    func poll() throws -> (events: [HostRoomEvent], participants: [ParticipantInfo]) {
        defer { pending = [] }
        return (pending, participants)
    }
    func close() { closed = true }
    func sendAudio(seq: UInt32, _ data: Data) {}
    func receiveAudio() -> (sender: UInt32, seq: UInt32, data: Data)? { nil }
}

final class FakeGuestRoom: GuestRoomAPI, @unchecked Sendable {
    let invite = InviteInfo(roomId: "r1", title: "Bölüm 9", addrs: ["192.168.1.5:4000"])
    var calls: [String] = []
    var next = GuestPoll(events: [], recording: nil, transfer: nil, pending: false, muted: false, participantId: 1, clock: nil)
    var closed = false
    func setMuted(_ muted: Bool) throws {
        calls.append("muted \(muted)")
        next.muted = muted
    }
    func stopRecording() throws { calls.append("stop") }
    func leave() throws { calls.append("leave") }
    func setVideo(_ enabled: Bool) throws { calls.append("video \(enabled)") }
    func videoStatus(_ text: String?) throws { calls.append("videoStatus \(text ?? "-")") }
    func poll() throws -> GuestPoll {
        defer { next.events = [] }
        return next
    }
    func close() { closed = true }
    func sendAudio(seq: UInt32, _ data: Data) {}
    func receiveAudio() -> (sender: UInt32, seq: UInt32, data: Data)? { nil }
}

final class FakeRoomFactory: RoomFactory, @unchecked Sendable {
    let host = FakeHostRoom()
    let guest = FakeGuestRoom()
    var openedTitle: String?
    var joinConfig: JoinConfig?
    func openRoom(title: String, port: UInt16?) throws -> any HostRoomAPI {
        openedTitle = title
        return host
    }
    func parseInvite(_ link: String) throws -> InviteInfo {
        guard link.hasPrefix("podcasto://join") else { throw EngineError.engine("bu bir Podcasto davet bağlantısı değil") }
        return guest.invite
    }
    func join(_ config: JoinConfig) throws -> any GuestRoomAPI {
        joinConfig = config
        return guest
    }
}
