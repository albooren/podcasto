import Combine
import Foundation

/// Sends nothing: lets the green room show the microphone meter before joining.
final class SilentTransport: RoomAudioTransport, @unchecked Sendable {
    func sendAudio(seq: UInt32, _ data: Data) {}
    func receiveAudio() -> (sender: UInt32, seq: UInt32, data: Data)? { nil }
}

/// The guest's side: green room, waiting for the host, the call, the end.
@MainActor
public final class JoinModel: ObservableObject {
    public enum Phase: Equatable {
        case greenRoom
        case connecting
        case waiting
        case inCall
        case ended(String)
    }

    public static let consentText = "Sesin bu cihazda kaydedilir ve oturum sonunda host'a gönderilir."

    @Published public var link = "" {
        didSet { parseLink() }
    }
    @Published public var name = ""
    @Published public var device: String?
    @Published public var consent = false
    @Published public private(set) var invite: InviteInfo?
    @Published public private(set) var linkError: String?
    @Published public private(set) var phase: Phase = .greenRoom
    @Published public private(set) var muted = false
    @Published public private(set) var reconnecting = false
    @Published public private(set) var recordingElapsed: String?
    @Published public private(set) var recordingDir: URL?
    @Published public private(set) var recordingProblem: String?
    @Published public private(set) var inputLevel: Float = 0
    @Published public private(set) var transfer: TransferProgress?
    @Published public private(set) var hasPendingTransfer = false
    /// Set when leaving was asked while a transfer is pending; the view confirms.
    @Published public var confirmLeave = false
    @Published public var errorMessage: String?

    private let factory: any RoomFactory
    private let makeAudio: LiveAudioMaker
    /// Where the guest's own recording goes (the studio's sessions folder).
    public var sessionsRoot: URL
    private var room: (any GuestRoomAPI)?
    private var audio: (any LiveAudioAPI)?
    private var preview: (any LiveAudioAPI)?

    public init(factory: any RoomFactory = FFIRoomFactory(),
                makeAudio: @escaping LiveAudioMaker = { LiveAudio(transport: $0) },
                sessionsRoot: URL) {
        self.factory = factory
        self.makeAudio = makeAudio
        self.sessionsRoot = sessionsRoot
    }

    public var canJoin: Bool {
        phase == .greenRoom && invite != nil && consent
            && !name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    private func parseLink() {
        let text = link.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else {
            invite = nil
            linkError = nil
            return
        }
        do {
            invite = try factory.parseInvite(text)
            linkError = nil
        } catch {
            invite = nil
            linkError = error.localizedDescription
        }
    }

    /// Microphone meter for the green room (no network).
    public func startPreview() {
        guard preview == nil, phase == .greenRoom else { return }
        let audio = makeAudio(SilentTransport())
        audio.muted = true
        do {
            try audio.start()
            preview = audio
        } catch {
            errorMessage = "Mikrofon açılamadı: \(error.localizedDescription)"
        }
    }

    public func stopPreview() {
        preview?.stop()
        preview = nil
        inputLevel = 0
    }

    public func join() {
        guard canJoin else { return }
        errorMessage = nil
        stopPreview()
        let config = JoinConfig(
            link: link.trimmingCharacters(in: .whitespacesAndNewlines),
            name: name.trimmingCharacters(in: .whitespacesAndNewlines),
            sessionsRoot: sessionsRoot.path, device: device)
        do {
            room = try factory.join(config)
            phase = .connecting
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func toggleMute() {
        guard let room else { return }
        do {
            try room.setMuted(!muted)
            muted.toggle()
            audio?.muted = muted
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    /// Leaves the room; a running local recording is finalized and kept. While files
    /// are still on their way to the host it asks first (`confirmLeave`) unless forced.
    @discardableResult
    public func leave(force: Bool = false) -> Bool {
        guard room != nil else { return true }
        if hasPendingTransfer, !force {
            confirmLeave = true
            return false
        }
        confirmLeave = false
        end(hasPendingTransfer
            ? "Oturumdan ayrıldın. Kayıtların bu Mac'te duruyor; host'a gönderimi tamamlanmadı."
            : "Oturumdan ayrıldın. Kayıtların bu Mac'te duruyor.")
        return true
    }

    /// "Host'a gönderiliyor · %NN", "Host'a gönderildi ✓", or the failure.
    public var transferText: String? {
        guard let t = transfer else { return nil }
        if let failure = t.failure { return "Gönderilemedi: \(failure)" }
        if t.done { return "Host'a gönderildi ✓" }
        let percent = t.totalBytes == 0 ? 0 : Int(Double(t.ackedBytes) / Double(t.totalBytes) * 100)
        return "Host'a gönderiliyor · %\(min(99, percent))"
    }

    /// Back to the green room after the call ended.
    public func reset() {
        guard case .ended = phase else { return }
        phase = .greenRoom
        recordingElapsed = nil
        recordingProblem = nil
        recordingDir = nil
        reconnecting = false
        muted = false
        consent = false
        transfer = nil
        hasPendingTransfer = false
        startPreview()
    }

    private func end(_ message: String) {
        audio?.stop()
        audio = nil
        room?.close()
        room = nil
        reconnecting = false
        recordingElapsed = nil
        phase = .ended(message)
    }

    private func startCall() {
        guard audio == nil, let room else { return }
        let audio = makeAudio(room)
        audio.muted = muted
        do {
            try audio.start()
        } catch {
            errorMessage = "Canlı ses açılamadı: \(error.localizedDescription). Kayıt yine de çalışır."
        }
        self.audio = audio
    }

    /// Polls the room (~20 times a second).
    public func tick() {
        if let preview { inputLevel = preview.takeInputPeak() }
        guard let room else { return }
        let poll: GuestPoll
        do {
            poll = try room.poll()
        } catch {
            errorMessage = error.localizedDescription
            return
        }
        for event in poll.events {
            switch event {
            case .waiting:
                if phase == .connecting { phase = .waiting }
                reconnecting = false
            case .connected, .participants:
                reconnecting = false
            case .admitted:
                reconnecting = false
                phase = .inCall
                startCall()
            case .disconnected:
                if phase == .connecting || phase == .waiting || phase == .inCall { reconnecting = true }
            case .rejected(let reason):
                end(reason.isEmpty ? "Host katılımını kabul etmedi." : reason)
                return
            case .removed:
                end("Host seni oturumdan çıkardı. Kayıtların bu Mac'te duruyor.")
                return
            case .recordingStarted(_, let dir):
                recordingDir = URL(fileURLWithPath: dir)
                recordingProblem = nil
            case .recordingStopped(_, let dir, let summary):
                recordingDir = URL(fileURLWithPath: dir)
                recordingElapsed = nil
                if let summary, summary.state != .finished {
                    recordingProblem = summary.stopReason ?? "Kayıt hatayla bitti."
                }
            case .recordingError(_, let message):
                recordingProblem = message
            default:
                break
            }
        }
        muted = poll.muted
        audio?.muted = poll.muted
        transfer = poll.transfer
        hasPendingTransfer = poll.pending
        if phase == .inCall, let audio { inputLevel = audio.takeInputPeak() }
        if let recording = poll.recording {
            recordingElapsed = formatElapsed(frames: recording.status.timelineFrames)
            recordingDir = URL(fileURLWithPath: recording.dir)
            if let failure = recording.status.failure { recordingProblem = failure }
        } else {
            recordingElapsed = nil
        }
    }
}
