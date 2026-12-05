import CPodcasto
import Foundation

// MARK: - Models

public struct HostRoomInfo: Codable, Equatable, Sendable {
    public var roomId: String
    public var port: UInt16
    public var addrs: [String]
    public var link: String
}

public struct InviteInfo: Codable, Equatable, Sendable {
    public var roomId: String
    public var title: String
    public var addrs: [String]
}

public struct ParticipantInfo: Codable, Equatable, Sendable, Identifiable {
    public var participantId: UInt32
    public var name: String
    /// `waiting`, `admitted` or `disconnected`.
    public var state: String
    public var muted: Bool
    public var id: UInt32 { participantId }
}

/// A guest's local recording as last reported to the host.
public struct GuestRecordingStatus: Codable, Equatable, Sendable {
    public var sessionId: String
    public var elapsedFrames: UInt64
    public var droppedFrames: UInt64
    public var failure: String?
    /// `recording`, `finished` or `failed`.
    public var state: String
    /// The guest app's video state ("kaydediyor 1080p", "kapattı 00:23:10"), as sent.
    public var video: String? = nil
}

/// A guest's files for a take as the host receives them.
public struct GuestTransferStatus: Codable, Equatable, Sendable {
    public var sessionId: String
    public var receivedBytes: UInt64
    public var filesDone: UInt32
    public var filesTotal: UInt32
    /// `receiving`, `audio_done` (video still coming), `done` or `refused`.
    public var state: String
    public var message: String?
}

/// The guest's upload of a take.
public struct TransferProgress: Codable, Equatable, Sendable {
    public var sessionId: String
    public var ackedBytes: UInt64
    public var totalBytes: UInt64
    public var done: Bool
    public var failure: String?
    /// The audio and `session.json` are at the host; video may still be on its way.
    public var audioDone: Bool
    public var videoAckedBytes: UInt64
    public var videoTotalBytes: UInt64

    public init(sessionId: String, ackedBytes: UInt64, totalBytes: UInt64, done: Bool, failure: String?,
                audioDone: Bool = false, videoAckedBytes: UInt64 = 0, videoTotalBytes: UInt64 = 0) {
        self.sessionId = sessionId
        self.ackedBytes = ackedBytes
        self.totalBytes = totalBytes
        self.done = done
        self.failure = failure
        self.audioDone = audioDone || done
        self.videoAckedBytes = videoAckedBytes
        self.videoTotalBytes = videoTotalBytes
    }
}

public enum HostRoomEvent: Equatable, Sendable {
    case guestWaiting(UInt32, name: String)
    case guestAdmitted(UInt32)
    case guestLeft(UInt32)
    case guestDisconnected(UInt32)
    case guestReconnected(UInt32)
    case guestMuted(UInt32, muted: Bool)
    case guestStatus(UInt32, GuestRecordingStatus)
    case guestTransfer(UInt32, GuestTransferStatus)
    case unknown(String)
}

public enum GuestRoomEvent: Equatable, Sendable {
    case connected(UInt32)
    case waiting
    case admitted
    case rejected(String)
    case removed
    case muted
    case participants([ParticipantInfo])
    case startRecording(sessionId: String, title: String)
    case stopRecording(sessionId: String)
    case marker(String)
    case disconnected(String)
    /// `video`: this take promised video (the guest had consented); `videoMax`: the
    /// host's quality cap (`4k`, `1080p`, `off`).
    case recordingStarted(sessionId: String, dir: String, videoMax: String?, video: Bool)
    case recordingStopped(sessionId: String, dir: String, summary: SessionSummary?)
    case recordingError(sessionId: String, message: String)
    case transferProgress(TransferProgress)
    case unknown(String)
}

/// The guest's local recording while it runs.
public struct GuestRecording: Codable, Equatable, Sendable {
    public var sessionId: String
    public var dir: String
    public var status: RecorderStatus
    public var videoMax: String? = nil
    public var video: Bool? = nil
}

public struct ClockOffset: Codable, Equatable, Sendable {
    public var offsetNs: Int64
    public var rttNs: UInt64
}

public struct GuestPoll: Equatable, Sendable {
    public var events: [GuestRoomEvent]
    public var recording: GuestRecording?
    public var transfer: TransferProgress?
    /// Something still has to reach the host.
    public var pending: Bool
    public var muted: Bool
    public var participantId: UInt32?
    public var clock: ClockOffset?
}

public struct JoinConfig: Encodable, Equatable, Sendable {
    public var link: String
    public var name: String
    public var sessionsRoot: String
    public var device: String?
    public var synthetic: Int?

    public init(link: String, name: String, sessionsRoot: String, device: String? = nil, synthetic: Int? = nil) {
        self.link = link
        self.name = name
        self.sessionsRoot = sessionsRoot
        self.device = device
        self.synthetic = synthetic
    }
}

// MARK: - Event decoding

private struct RawEvent: Decodable {
    var type: String
    var participantId: UInt32?
    var name: String?
    var muted: Bool?
    var sessionId: String?
    var elapsedFrames: UInt64?
    var droppedFrames: UInt64?
    var failure: String?
    var state: String?
    var reason: String?
    var title: String?
    var label: String?
    var list: [ParticipantInfo]?
    var dir: String?
    var message: String?
    var summary: SessionSummary?
    var receivedBytes: UInt64?
    var filesDone: UInt32?
    var filesTotal: UInt32?
    var ackedBytes: UInt64?
    var totalBytes: UInt64?
    var done: Bool?
    var video: VideoField?
    var videoMax: String?
    var audioDone: Bool?
    var videoAckedBytes: UInt64?
    var videoTotalBytes: UInt64?
}

/// `video` is a bool in `recording_started` and a text in `guest_status`.
private enum VideoField: Decodable {
    case flag(Bool)
    case text(String)

    init(from decoder: Decoder) throws {
        let c = try decoder.singleValueContainer()
        if let b = try? c.decode(Bool.self) { self = .flag(b) } else { self = .text(try c.decode(String.self)) }
    }

    var flag: Bool { if case .flag(let b) = self { b } else { false } }
    var text: String? { if case .text(let t) = self { t } else { nil } }
}

extension HostRoomEvent {
    fileprivate init(_ e: RawEvent) {
        let pid = e.participantId ?? 0
        switch e.type {
        case "guest_waiting": self = .guestWaiting(pid, name: e.name ?? "")
        case "guest_admitted": self = .guestAdmitted(pid)
        case "guest_left": self = .guestLeft(pid)
        case "guest_disconnected": self = .guestDisconnected(pid)
        case "guest_reconnected": self = .guestReconnected(pid)
        case "guest_muted": self = .guestMuted(pid, muted: e.muted ?? false)
        case "guest_status":
            self = .guestStatus(pid, GuestRecordingStatus(
                sessionId: e.sessionId ?? "", elapsedFrames: e.elapsedFrames ?? 0,
                droppedFrames: e.droppedFrames ?? 0, failure: e.failure, state: e.state ?? "",
                video: e.video?.text))
        case "guest_transfer":
            self = .guestTransfer(pid, GuestTransferStatus(
                sessionId: e.sessionId ?? "", receivedBytes: e.receivedBytes ?? 0, filesDone: e.filesDone ?? 0,
                filesTotal: e.filesTotal ?? 0, state: e.state ?? "", message: e.message))
        default: self = .unknown(e.type)
        }
    }
}

extension GuestRoomEvent {
    fileprivate init(_ e: RawEvent) {
        let sid = e.sessionId ?? ""
        switch e.type {
        case "connected": self = .connected(e.participantId ?? 0)
        case "waiting": self = .waiting
        case "admitted": self = .admitted
        case "rejected": self = .rejected(e.reason ?? "")
        case "removed": self = .removed
        case "muted": self = .muted
        case "participants": self = .participants(e.list ?? [])
        case "start_recording": self = .startRecording(sessionId: sid, title: e.title ?? "")
        case "stop_recording": self = .stopRecording(sessionId: sid)
        case "marker": self = .marker(e.label ?? "")
        case "disconnected": self = .disconnected(e.reason ?? "")
        case "recording_started":
            self = .recordingStarted(sessionId: sid, dir: e.dir ?? "", videoMax: e.videoMax,
                                     video: e.video?.flag ?? false)
        case "recording_stopped":
            // A failed stop carries {"error"} instead of a summary.
            self = .recordingStopped(sessionId: sid, dir: e.dir ?? "", summary: e.summary)
        case "recording_error": self = .recordingError(sessionId: sid, message: e.message ?? "")
        case "transfer_progress":
            self = .transferProgress(TransferProgress(
                sessionId: sid, ackedBytes: e.ackedBytes ?? 0, totalBytes: e.totalBytes ?? 0,
                done: e.done ?? false, failure: e.failure, audioDone: e.audioDone ?? false,
                videoAckedBytes: e.videoAckedBytes ?? 0, videoTotalBytes: e.videoTotalBytes ?? 0))
        default: self = .unknown(e.type)
        }
    }
}

// MARK: - APIs (protocols so models can be tested with fakes)

public protocol HostRoomAPI: RoomAudioTransport {
    var info: HostRoomInfo { get }
    func admit(_ participantId: UInt32) throws
    func reject(_ participantId: UInt32) throws
    func remove(_ participantId: UInt32) throws
    func mute(_ participantId: UInt32) throws
    /// Returns the host clock value sent to guests. Guest files for the take go to
    /// `dir/konuklar/`; `videoMax` caps the guests' video quality.
    func startRecording(sessionId: String, dir: URL?, videoMax: VideoPreset?) throws -> UInt64
    func stopRecording() throws
    func marker(_ label: String) throws
    func invite(addrs: [String]) throws -> String
    func poll() throws -> (events: [HostRoomEvent], participants: [ParticipantInfo])
    /// Frees the room. Stop the live audio first.
    func close()
}

public protocol GuestRoomAPI: RoomAudioTransport {
    var invite: InviteInfo { get }
    func setMuted(_ muted: Bool) throws
    func stopRecording() throws
    func leave() throws
    /// The guest's video consent; takes started after this promise video or not.
    func setVideo(_ enabled: Bool) throws
    /// The video state shown in the host's guest list.
    func videoStatus(_ text: String?) throws
    func poll() throws -> GuestPoll
    /// Leaves, finalizes a running local recording and frees the handle.
    func close()
}

public protocol RoomFactory: Sendable {
    func openRoom(title: String, port: UInt16?) throws -> any HostRoomAPI
    func parseInvite(_ link: String) throws -> InviteInfo
    func join(_ config: JoinConfig) throws -> any GuestRoomAPI
}

// MARK: - FFI implementation

private let decoder: JSONDecoder = {
    let d = JSONDecoder()
    d.keyDecodingStrategy = .convertFromSnakeCase
    return d
}()

private let encoder: JSONEncoder = {
    let e = JSONEncoder()
    e.keyEncodingStrategy = .convertToSnakeCase
    return e
}()

private struct ErrorEnvelope: Decodable { var error: String? }

private func takeJSON<T: Decodable>(_ type: T.Type, _ pointer: UnsafeMutablePointer<CChar>?) throws -> T {
    guard let pointer else { throw EngineError.malformed("null") }
    let data = Data(String(cString: pointer).utf8)
    podcasto_string_free(pointer)
    if let message = (try? decoder.decode(ErrorEnvelope.self, from: data))?.error {
        throw EngineError.engine(message)
    }
    do {
        return try decoder.decode(T.self, from: data)
    } catch {
        throw EngineError.malformed(String(decoding: data.prefix(200), as: UTF8.self))
    }
}

private struct Empty: Decodable {}
private struct StartedAt: Decodable { var hostStartNs: UInt64 }
private struct Link: Decodable { var link: String }
private struct HostPoll: Decodable {
    var events: [RawEvent]
    var participants: [ParticipantInfo]
}
private struct RawGuestPoll: Decodable {
    var events: [RawEvent]
    var recording: GuestRecording?
    var transfer: TransferProgress?
    var pending: Bool
    var muted: Bool
    var participantId: UInt32?
    var clock: ClockOffset?
}

private func json(_ object: [String: Any]) -> String {
    let data = (try? JSONSerialization.data(withJSONObject: object)) ?? Data("{}".utf8)
    return String(decoding: data, as: UTF8.self)
}

private func receive(
    _ call: (UnsafeMutablePointer<UInt8>, Int, UnsafeMutablePointer<UInt32>, UnsafeMutablePointer<UInt32>) -> Int32
) -> (sender: UInt32, seq: UInt32, data: Data)? {
    var buffer = [UInt8](repeating: 0, count: 1500)
    var sender: UInt32 = 0
    var seq: UInt32 = 0
    while true {
        let n = buffer.withUnsafeMutableBufferPointer { call($0.baseAddress!, $0.count, &sender, &seq) }
        if n >= 0 { return (sender, seq, Data(buffer[0..<Int(n)])) }
        if n == -1 { return nil }
        // -2: an oversized packet was dropped; look at the next one.
    }
}

public struct FFIRoomFactory: RoomFactory {
    public init() {}

    public func openRoom(title: String, port: UInt16?) throws -> any HostRoomAPI {
        var config: [String: Any] = ["title": title]
        if let port { config["port"] = port }
        var out: UnsafeMutablePointer<CChar>?
        let handle = podcasto_room_host_start(json(config), &out)
        guard let handle else {
            _ = try takeJSON(Empty.self, out)
            throw EngineError.malformed("no room handle")
        }
        do {
            return FFIHostRoom(handle, info: try takeJSON(HostRoomInfo.self, out))
        } catch {
            podcasto_room_host_close(handle)
            throw error
        }
    }

    public func parseInvite(_ link: String) throws -> InviteInfo {
        try takeJSON(InviteInfo.self, podcasto_invite_parse(link))
    }

    public func join(_ config: JoinConfig) throws -> any GuestRoomAPI {
        let text = String(decoding: try encoder.encode(config), as: UTF8.self)
        var out: UnsafeMutablePointer<CChar>?
        let handle = podcasto_room_guest_join(text, &out)
        guard let handle else {
            _ = try takeJSON(Empty.self, out)
            throw EngineError.malformed("no guest handle")
        }
        do {
            return FFIGuestRoom(handle, invite: try takeJSON(InviteInfo.self, out))
        } catch {
            podcasto_room_guest_close(handle)
            throw error
        }
    }
}

/// Room handle; the Rust side is thread-safe, and `close` happens once under a lock.
final class FFIHostRoom: HostRoomAPI, @unchecked Sendable {
    private let lock = NSLock()
    private var handle: OpaquePointer?
    let info: HostRoomInfo

    init(_ handle: OpaquePointer, info: HostRoomInfo) {
        self.handle = handle
        self.info = info
    }

    deinit { close() }

    private func live() throws -> OpaquePointer {
        guard let handle else { throw EngineError.stopped }
        return handle
    }

    private func command(_ cmd: [String: Any]) throws {
        lock.lock()
        defer { lock.unlock() }
        _ = try takeJSON(Empty.self, podcasto_room_host_command(try live(), json(cmd)))
    }

    func admit(_ pid: UInt32) throws { try command(["cmd": "admit", "participant_id": pid]) }
    func reject(_ pid: UInt32) throws { try command(["cmd": "reject", "participant_id": pid]) }
    func remove(_ pid: UInt32) throws { try command(["cmd": "remove", "participant_id": pid]) }
    func mute(_ pid: UInt32) throws { try command(["cmd": "mute", "participant_id": pid]) }
    func stopRecording() throws { try command(["cmd": "stop_recording"]) }
    func marker(_ label: String) throws { try command(["cmd": "marker", "label": label]) }

    func startRecording(sessionId: String, dir: URL?, videoMax: VideoPreset?) throws -> UInt64 {
        lock.lock()
        defer { lock.unlock() }
        var command: [String: Any] = ["cmd": "start_recording", "session_id": sessionId]
        if let dir { command["dir"] = dir.path }
        if let videoMax { command["video_max"] = videoMax.rawValue }
        let cmd = json(command)
        return try takeJSON(StartedAt.self, podcasto_room_host_command(try live(), cmd)).hostStartNs
    }

    func invite(addrs: [String]) throws -> String {
        lock.lock()
        defer { lock.unlock() }
        return try takeJSON(Link.self, podcasto_room_host_command(try live(), json(["cmd": "invite", "addrs": addrs]))).link
    }

    func poll() throws -> (events: [HostRoomEvent], participants: [ParticipantInfo]) {
        lock.lock()
        defer { lock.unlock() }
        let p = try takeJSON(HostPoll.self, podcasto_room_host_events(try live()))
        return (p.events.map(HostRoomEvent.init), p.participants)
    }

    func sendAudio(seq: UInt32, _ data: Data) {
        lock.lock()
        defer { lock.unlock() }
        guard let handle else { return }
        data.withUnsafeBytes { podcasto_room_host_send_audio(handle, seq, $0.bindMemory(to: UInt8.self).baseAddress, data.count) }
    }

    func receiveAudio() -> (sender: UInt32, seq: UInt32, data: Data)? {
        lock.lock()
        defer { lock.unlock() }
        guard let handle else { return nil }
        return receive { podcasto_room_host_recv_audio(handle, $0, $1, $2, $3) }
    }

    func close() {
        lock.lock()
        defer { lock.unlock() }
        if let handle { podcasto_room_host_close(handle) }
        handle = nil
    }
}

final class FFIGuestRoom: GuestRoomAPI, @unchecked Sendable {
    private let lock = NSLock()
    private var handle: OpaquePointer?
    let invite: InviteInfo

    init(_ handle: OpaquePointer, invite: InviteInfo) {
        self.handle = handle
        self.invite = invite
    }

    deinit { close() }

    private func live() throws -> OpaquePointer {
        guard let handle else { throw EngineError.stopped }
        return handle
    }

    private func command(_ cmd: [String: Any]) throws {
        lock.lock()
        defer { lock.unlock() }
        _ = try takeJSON(Empty.self, podcasto_room_guest_command(try live(), json(cmd)))
    }

    func setMuted(_ muted: Bool) throws { try command(["cmd": "set_muted", "muted": muted]) }
    func stopRecording() throws { try command(["cmd": "stop_recording"]) }
    func leave() throws { try command(["cmd": "leave"]) }
    func setVideo(_ enabled: Bool) throws { try command(["cmd": "set_video", "enabled": enabled]) }
    func videoStatus(_ text: String?) throws {
        try command(text.map { ["cmd": "video_status", "text": $0] } ?? ["cmd": "video_status"])
    }

    func poll() throws -> GuestPoll {
        lock.lock()
        defer { lock.unlock() }
        let p = try takeJSON(RawGuestPoll.self, podcasto_room_guest_events(try live()))
        return GuestPoll(events: p.events.map(GuestRoomEvent.init), recording: p.recording, transfer: p.transfer,
                         pending: p.pending, muted: p.muted, participantId: p.participantId, clock: p.clock)
    }

    func sendAudio(seq: UInt32, _ data: Data) {
        lock.lock()
        defer { lock.unlock() }
        guard let handle else { return }
        data.withUnsafeBytes { podcasto_room_guest_send_audio(handle, seq, $0.bindMemory(to: UInt8.self).baseAddress, data.count) }
    }

    func receiveAudio() -> (sender: UInt32, seq: UInt32, data: Data)? {
        lock.lock()
        defer { lock.unlock() }
        guard let handle else { return nil }
        return receive { podcasto_room_guest_recv_audio(handle, $0, $1, $2, $3) }
    }

    func close() {
        lock.lock()
        defer { lock.unlock() }
        if let handle { podcasto_room_guest_close(handle) }
        handle = nil
    }
}
