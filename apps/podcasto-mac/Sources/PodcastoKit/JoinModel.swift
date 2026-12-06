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
    public static let videoConsentText = "Görüntüm de bu cihazda kaydedilsin ve host'a gönderilsin."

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
    /// The others in the call: the host first, then the other guests.
    @Published public private(set) var peers: [Peer] = []
    private var roster: [ParticipantInfo] = []
    private var ownId: UInt32?
    private var peerLevels = PeerLevels()
    @Published public private(set) var transfer: TransferProgress?
    @Published public private(set) var hasPendingTransfer = false
    /// Set when leaving was asked while a transfer is pending; the view confirms.
    @Published public var confirmLeave = false
    @Published public var errorMessage: String?
    /// Shown with the call when it runs without echo cancellation.
    @Published public private(set) var liveAudioNote: String?
    /// The guest's separate consent to record video. Off by default; no camera without it.
    @Published public private(set) var videoConsent = false
    /// The guest's video quality (the host's cap may lower it).
    @Published public var videoPreset: VideoPreset = .hd1080
    @Published public var cameraID: String?
    /// The guest's video state for this take, or why there is none.
    @Published public private(set) var videoText: String?
    /// The guest stopped their video mid-take: keep or delete what was recorded?
    @Published public private(set) var askVideoDecision = false

    public let video: any VideoRecorderAPI
    /// The video of the running take is being recorded.
    private var videoRecording = false
    /// Frames of the take when it last reported, for the withdrawal time.
    private var takeFrames: UInt64 = 0
    /// The last camera job; tests await it.
    private(set) var videoTask: Task<Void, Never>?

    private let factory: any RoomFactory
    private let makeAudio: LiveAudioMaker
    /// Where the guest's own recording goes (the studio's sessions folder).
    public var sessionsRoot: URL
    private var room: (any GuestRoomAPI)?
    private var audio: (any LiveAudioAPI)?
    private var preview: (any LiveAudioAPI)?

    public init(factory: any RoomFactory = FFIRoomFactory(),
                makeAudio: @escaping LiveAudioMaker = { LiveAudio(transport: $0) },
                video: (any VideoRecorderAPI)? = nil,
                sessionsRoot: URL) {
        self.factory = factory
        self.makeAudio = makeAudio
        self.sessionsRoot = sessionsRoot
        self.video = video ?? CameraRecorder()
        self.video.onFailure = { [weak self] reason in self?.videoFailed(reason) }
    }

    /// The guest's camera is open (video box ticked, or a take still recording video); the
    /// studio does not open its own preview then.
    public var holdsCamera: Bool { videoConsent || videoRecording }

    /// Ticking the video box opens the camera for the preview; unticking closes it. The
    /// room learns the choice at once (it applies to takes that start afterwards).
    public func setVideoConsent(_ on: Bool) async {
        if on {
            do {
                try await video.openPreview(cameraID: cameraID, preset: videoPreset)
                videoConsent = true
                videoText = nil
            } catch {
                videoConsent = false
                videoText = error.localizedDescription
            }
        } else {
            videoConsent = false
            if !videoRecording { video.closePreview() }
        }
        perform { try room?.setVideo(videoConsent) }
    }

    /// The guest stops their video during the take; the call and the audio go on.
    public func withdrawVideo() async {
        await videoTask?.value
        guard videoRecording else { return }
        videoRecording = false
        await video.withdraw(atNs: clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW))
        videoConsent = false
        askVideoDecision = true
        perform { try room?.setVideo(false) }
        reportVideo("kapattı \(formatElapsed(frames: takeFrames))")
        videoText = "Görüntü kaydı kapalı."
    }

    public func resolveVideo(delete: Bool) async {
        guard askVideoDecision else { return }
        await video.resolveWithdrawal(delete: delete)
        askVideoDecision = false
        video.closePreview()
        videoText = delete ? "Görüntü kaydı kapalı; bu bölümdeki görüntün silindi."
            : "Görüntü kaydı kapalı; o ana kadarki görüntün host'a gönderilecek."
    }

    private func startVideo(dir: URL, videoMax: String?) {
        let preset = videoPreset.capped(by: videoMax.flatMap(VideoPreset.init(rawValue:)))
        let camera = cameraID
        let previous = videoTask
        videoTask = Task { [weak self] in
            await previous?.value
            guard let self else { return }
            switch await video.start(dir: dir, preset: preset, cameraID: camera, index: 1) {
            case .recording(let s):
                videoRecording = true
                let size = s.sizeTitle(preset: preset)
                videoText = "Görüntün kaydediliyor · \(size)"
                reportVideo("kaydediyor \(size)")
            case .failed(let reason):
                videoText = "Görüntü kaydı yok: \(reason)"
                reportVideo("kayıt yok: \(reason)")
            }
        }
    }

    private func stopVideo() {
        let previous = videoTask
        videoTask = Task { [weak self] in
            await previous?.value
            guard let self else { return }
            if askVideoDecision { return }
            guard videoRecording else { return }
            videoRecording = false
            let manifest = await video.stop()
            video.closePreview()
            if let manifest, manifest.state == "stopped" {
                let reason = manifest.reason ?? "bilinmeyen neden"
                videoText = "Görüntü kaydı durdu: \(reason)"
                reportVideo("durdu: \(reason)")
            } else {
                videoText = "Görüntün kaydedildi; ses gönderildikten sonra host'a gidecek."
                reportVideo("kaydedildi")
            }
        }
    }

    private func videoFailed(_ reason: String) {
        let previous = videoTask
        videoTask = Task { [weak self] in
            await previous?.value
            guard let self, videoRecording else { return }
            videoRecording = false
            await video.fail(reason: reason)
            video.closePreview()
            videoText = "Görüntü kaydı durdu: \(reason)"
            reportVideo("durdu: \(reason)")
        }
    }

    private func reportVideo(_ text: String) {
        perform { try room?.videoStatus(text) }
    }

    private func perform(_ action: () throws -> Void) {
        do {
            try action()
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    /// This Mac is recording a host take: joining as a guest would hide its stop control.
    @Published public var hostTakeActive = false

    /// Why "Katıl" is off for a reason other than the form.
    public var joinBlockedReason: String? {
        hostTakeActive ? "Bu Mac'te kayıt sürüyor. Konuk olarak katılmak için önce kaydı durdur." : nil
    }

    public var canJoin: Bool {
        phase == .greenRoom && invite != nil && consent && !hostTakeActive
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
            let room = try factory.join(config)
            self.room = room
            phase = .connecting
            try room.setVideo(videoConsent)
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
        if t.audioDone {
            guard t.videoTotalBytes > 0 else { return "Ses gönderildi ✓ · görüntü bekleniyor" }
            let percent = Int(Double(t.videoAckedBytes) / Double(t.videoTotalBytes) * 100)
            return "Ses gönderildi ✓ · görüntü gönderiliyor · %\(min(99, percent))"
        }
        let percent = t.totalBytes == 0 ? 0 : Int(Double(t.ackedBytes) / Double(t.totalBytes) * 100)
        return "Host'a gönderiliyor · %\(min(99, percent))"
    }

    /// What leaving now would leave unsent (shown when `confirmLeave`).
    public var leaveWarning: String {
        let base = "Ayrılırsan gönderim yarıda kalır ve kaldığı yerden devam etmez; dosyalar bu Mac'te kalır."
        guard let t = transfer else { return "Kayıtların henüz host'a ulaşmadı. " + base }
        if t.audioDone {
            let left = t.videoTotalBytes - min(t.videoAckedBytes, t.videoTotalBytes)
            let size = ByteCountFormatter.string(fromByteCount: Int64(left), countStyle: .file)
            return "Görüntünün \(size) kısmı henüz gönderilmedi. " + base
        }
        return "Sesin henüz host'a ulaşmadı. " + base
    }

    /// Back to the green room after the call ended.
    public func reset() {
        guard case .ended = phase else { return }
        phase = .greenRoom
        roster = []
        ownId = nil
        peerLevels = PeerLevels()
        recordingElapsed = nil
        recordingProblem = nil
        recordingDir = nil
        reconnecting = false
        muted = false
        consent = false
        videoConsent = false
        transfer = nil
        hasPendingTransfer = false
        videoText = nil
        startPreview()
    }

    /// Waits until the take's video is closed and renamed (call before quitting).
    public func settleVideo() async {
        await videoTask?.value
    }

    private func end(_ message: String) {
        stopVideo()
        let previous = videoTask
        videoTask = Task { [weak self] in
            await previous?.value
            guard let self else { return }
            // Leaving with the keep/delete question open keeps the video, as a finished
            // take would; then the camera goes off.
            if askVideoDecision { await resolveVideo(delete: false) }
            video.closePreview()
        }
        audio?.stop()
        audio = nil
        liveAudioNote = nil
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
            liveAudioNote = audio.echoCancelled ? nil : LiveAudioNote.noEchoCancellation
        } catch {
            errorMessage = "Canlı ses açılamadı: \(error.localizedDescription). Kayıt yine de çalışır."
        }
        self.audio = audio
    }

    /// Polls the room (~20 times a second).
    private func makePeers() -> [Peer] {
        let host = Peer(id: Peer.hostId, name: "Stüdyo (host)", muted: false, connected: !reconnecting,
                        level: peerLevels.values[Peer.hostId] ?? 0)
        let others = roster
            .filter { $0.participantId != ownId && $0.participantId != Peer.hostId && $0.state != "waiting" }
            .map { Peer(id: $0.participantId, name: $0.name, muted: $0.muted, connected: $0.state == "admitted",
                        level: peerLevels.values[$0.participantId] ?? 0) }
        return [host] + others
    }

    /// The own meter falls like everyone else's (`PeerLevels`): an audio block comes less often
    /// than the 50 ms tick, so a tick without one must not read as silence.
    private func held(_ peak: Float) -> Float {
        let level = max(peak, inputLevel * PeerLevels.fall)
        return level >= PeerLevels.floor ? level : 0
    }

    public func tick() {
        if let preview { inputLevel = held(preview.takeInputPeak()) }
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
            case .connected(let id):
                ownId = id
                reconnecting = false
            case .participants(let list):
                roster = list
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
            case .recordingStarted(_, let dir, let videoMax, let promised):
                recordingDir = URL(fileURLWithPath: dir)
                recordingProblem = nil
                takeFrames = 0
                if promised { startVideo(dir: URL(fileURLWithPath: dir), videoMax: videoMax) }
            case .recordingStopped(_, let dir, let summary):
                stopVideo()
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
        if let id = poll.participantId { ownId = id }
        if phase == .inCall, let audio {
            inputLevel = held(audio.takeInputPeak())
            peerLevels.update(audio.takePeerPeaks())
        }
        peers = phase == .inCall ? makePeers() : []
        if let recording = poll.recording {
            recordingElapsed = formatElapsed(frames: recording.status.timelineFrames)
            takeFrames = recording.status.timelineFrames
            recordingDir = URL(fileURLWithPath: recording.dir)
            if let failure = recording.status.failure { recordingProblem = failure }
        } else {
            recordingElapsed = nil
        }
    }
}
