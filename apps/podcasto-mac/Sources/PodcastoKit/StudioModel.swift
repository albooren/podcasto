import AVFoundation
import Combine
import Foundation

/// State and actions of the studio window. Views only read it and call its methods.
@MainActor
public final class StudioModel: ObservableObject {
    public enum Phase: Equatable {
        case idle
        case recording
        /// Stopped; the summary says whether it finished cleanly or failed.
        case finished(SessionSummary)
    }

    public static let sessionsRootKey = "sessionsRoot"
    public static let videoPresetKey = "videoPreset"
    public static let guestVideoMaxKey = "guestVideoMax"
    public static let cameraKey = "videoCamera"
    public static let layoutKey = "studioLayout"
    public static let recordChannelsKey = "recordChannels"

    @Published public var title = ""
    @Published public private(set) var devices: [DeviceInfo] = []
    /// Device name; nil means the system default input.
    @Published public var selectedDevice: String? {
        didSet { resizeLabels() }
    }
    @Published public var labels: [String] = []
    /// Which input channels are recorded, one per channel (remembered per input device).
    @Published public var recordChannels: [Bool] = [] {
        didSet { saveRecordChannels() }
    }
    @Published public private(set) var phase: Phase = .idle
    @Published public private(set) var meters: [MeterReading] = []
    @Published public private(set) var status: RecorderStatus?
    @Published public private(set) var markers: [MarkerInfo] = []
    @Published public private(set) var sessionDir: URL?
    @Published public private(set) var recordingDevice = ""
    @Published public private(set) var interrupted: [SessionInfo] = []
    /// The last problem to show the user; cleared by the next successful action.
    @Published public var errorMessage: String?
    @Published public private(set) var notice: String?
    /// This Mac's video for the take: "Görüntü kaydediliyor · 1080p · FaceTime", or why not.
    @Published public private(set) var videoText: String?

    /// The open guest room, told when recording starts and stops and when markers are added.
    public weak var room: (any RoomRecordingLink)?

    private let engine: any EngineAPI
    private let defaults: UserDefaults
    private let synthetic: Int?
    private var session: (any RecordingSession)?
    private var ballistics: [MeterBallistics] = []
    private var lastTick: Date?
    private var activity: (any NSObjectProtocol)?
    /// The camera; video never stops or blocks the audio take.
    public let video: any VideoRecorderAPI
    /// Bytes per second of the video being recorded (0: none), for the disk estimate.
    private var videoBytesPerSecond: Double = 0
    /// The last camera job (start, stop, failure); tests await it.
    private(set) var videoTask: Task<Void, Never>?
    private let makeCamera: () -> any VideoRecorderAPI
    private var rig: [RigCamera] = []
    /// Cameras of the take that did not start or stopped early, for the status line.
    private var rigNotes: [String] = []

    /// True while a recording holds off idle sleep and App Nap.
    public var isPreventingSleep: Bool { activity != nil }

    public init(engine: any EngineAPI = FFIEngine(), defaults: UserDefaults = .standard, synthetic: Int? = nil,
                video: (any VideoRecorderAPI)? = nil,
                makeCamera: (() -> any VideoRecorderAPI)? = nil) {
        self.engine = engine
        self.defaults = defaults
        self.synthetic = synthetic
        self.video = video ?? CameraRecorder()
        self.makeCamera = makeCamera ?? { CameraRecorder() }
        self.video.onFailure = { [weak self] reason in self?.videoFailed(reason) }
    }

    /// Video quality for this Mac's takes.
    public var videoPreset: VideoPreset {
        get { defaults.string(forKey: Self.videoPresetKey).flatMap(VideoPreset.init(rawValue:)) ?? .off }
        set {
            objectWillChange.send()
            defaults.set(newValue.rawValue, forKey: Self.videoPresetKey)
        }
    }

    /// The highest video quality guests may record.
    public var guestVideoMax: VideoPreset {
        get { defaults.string(forKey: Self.guestVideoMaxKey).flatMap(VideoPreset.init(rawValue:)) ?? .hd1080 }
        set {
            objectWillChange.send()
            defaults.set(newValue.rawValue, forKey: Self.guestVideoMaxKey)
        }
    }

    /// Who sits where and which cameras film them; with any camera in it, a take records
    /// every planned camera instead of the single camera below.
    public var layout: StudioLayout {
        get {
            defaults.data(forKey: Self.layoutKey).flatMap { try? JSONDecoder().decode(StudioLayout.self, from: $0) }
                ?? StudioLayout()
        }
        set {
            objectWillChange.send()
            defaults.set(try? JSONEncoder().encode(newValue), forKey: Self.layoutKey)
        }
    }

    /// The cameras the next take records (empty: the single-camera setting applies).
    public var plannedCameras: [PlannedCamera] {
        layout.plan(labels: labels, cameras: availableCameras)
    }

    /// The cameras recording now, for the preview tiles.
    public var previewSessions: [AVCaptureSession] {
        rig.isEmpty ? [video.previewSession].compactMap { $0 } : rig.compactMap(\.recorder.previewSession)
    }

    public var layoutWarnings: [String] {
        layout.warnings(labels: labels, cameras: availableCameras, preset: videoPreset)
    }

    /// Camera unique ID; nil is the system default camera.
    public var cameraID: String? {
        get { defaults.string(forKey: Self.cameraKey) }
        set {
            objectWillChange.send()
            defaults.set(newValue, forKey: Self.cameraKey)
        }
    }

    // MARK: Settings

    public var sessionsRoot: URL {
        get {
            if let path = defaults.string(forKey: Self.sessionsRootKey) {
                return URL(fileURLWithPath: path, isDirectory: true)
            }
            let music = FileManager.default.urls(for: .musicDirectory, in: .userDomainMask).first
                ?? FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Music")
            return music.appendingPathComponent("Podcasto", isDirectory: true)
        }
        set {
            objectWillChange.send()
            defaults.set(newValue.path, forKey: Self.sessionsRootKey)
        }
    }

    public var isRecording: Bool { phase == .recording }

    public var channelCount: Int {
        if let synthetic { return synthetic }
        let device = devices.first { $0.name == selectedDevice } ?? devices.first { $0.isDefault }
        return device?.maxChannels ?? 0
    }

    public var elapsed: String { formatElapsed(frames: status?.timelineFrames ?? 0) }

    /// Recording time left on disk, counting the video being recorded too.
    public var diskLeft: String? {
        guard let seconds = status?.diskSecondsLeft else { return nil }
        guard videoBytesPerSecond > 0, seconds > 0, let free = status?.diskFreeBytes else {
            return formatDuration(seconds: seconds)
        }
        let audio = Double(free) / Double(seconds)
        return formatDuration(seconds: UInt64(Double(free) / (audio + videoBytesPerSecond)))
    }

    // MARK: Devices

    /// Cameras this Mac has, as of the last `refreshDevices` or take start.
    @Published public private(set) var availableCameras: [CameraInfo] = []

    public func refreshCameras() {
        availableCameras = video.cameras()
    }

    public func refreshDevices() {
        refreshCameras()
        guard synthetic == nil else { return resizeLabels() }
        do {
            devices = try engine.devices()
            if selectedDevice == nil || !devices.contains(where: { $0.name == selectedDevice }) {
                selectedDevice = devices.first(where: { $0.isDefault && $0.unavailable == nil })?.name
                    ?? devices.first(where: { $0.unavailable == nil })?.name
            }
            resizeLabels()
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    private func resizeLabels() {
        let count = channelCount
        if labels.count > count {
            labels = Array(labels.prefix(count))
        } else if labels.count < count {
            labels += Array(repeating: "", count: count - labels.count)
        }
        let saved = savedRecordChannels[channelDeviceKey] ?? []
        let chosen = Array(saved.prefix(count)) + Array(repeating: true, count: max(0, count - saved.count))
        if recordChannels != chosen { recordChannels = chosen }
    }

    /// The device the channel choice belongs to.
    private var channelDeviceKey: String {
        synthetic.map { "test-\($0)" } ?? selectedDevice ?? "default"
    }

    private var savedRecordChannels: [String: [Bool]] {
        defaults.dictionary(forKey: Self.recordChannelsKey) as? [String: [Bool]] ?? [:]
    }

    private func saveRecordChannels() {
        guard recordChannels.count == channelCount, channelCount > 0 else { return }
        var all = savedRecordChannels
        all[channelDeviceKey] = recordChannels
        defaults.set(all, forKey: Self.recordChannelsKey)
    }

    /// 1-based channels to record; empty when every channel is (the engine's default).
    private var chosenChannels: [Int] {
        guard recordChannels.count == channelCount, recordChannels.contains(false) else { return [] }
        return recordChannels.indices.filter { recordChannels[$0] }.map { $0 + 1 }
    }

    // MARK: Recording

    public func start(now: Date) {
        guard phase == .idle else { return }
        errorMessage = nil
        notice = nil
        if recordChannels.count == channelCount, channelCount > 0, !recordChannels.contains(true) {
            errorMessage = "Kaydedilecek en az bir kanal seçin."
            return
        }
        do {
            let dir = try engine.sessionDir(root: sessionsRoot, title: title)
            let trimmed = title.trimmingCharacters(in: .whitespacesAndNewlines)
            let config = StartConfig(
                outDir: dir.path,
                title: trimmed.isEmpty ? nil : trimmed,
                device: synthetic == nil ? selectedDevice : nil,
                synthetic: synthetic,
                labels: labels.count == channelCount ? labels : [],
                channels: chosenChannels,
                video: videoPreset != .off
            )
            let (info, session) = try engine.start(config)
            self.session = session
            sessionDir = URL(fileURLWithPath: info.dir, isDirectory: true)
            recordingDevice = info.device
            ballistics = Array(repeating: MeterBallistics(), count: info.channels)
            meters = Array(repeating: MeterReading(), count: info.channels)
            markers = []
            status = nil
            lastTick = now
            activity = ProcessInfo.processInfo.beginActivity(
                options: [.userInitiated, .idleSystemSleepDisabled],
                reason: "Podcasto kayıt yapıyor"
            )
            phase = .recording
            videoText = nil
            videoBytesPerSecond = 0
            if config.video, let dir = sessionDir { startVideo(dir: dir) }
            room?.recordingStarted(sessionId: UUID().uuidString, dir: sessionDir, videoMax: guestVideoMax)
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    /// Polls the recorder (call ~20 times a second while recording).
    public func tick(now: Date) {
        guard phase == .recording, let session else { return }
        let dt = lastTick.map { max(0, now.timeIntervalSince($0)) } ?? 0
        lastTick = now
        do {
            let s = try session.status()
            status = s
            if ballistics.count != s.levels.count {
                ballistics = Array(repeating: MeterBallistics(), count: s.levels.count)
            }
            meters = s.levels.enumerated().map { i, peak in ballistics[i].update(peak: peak, dt: dt) }
            if !s.running { stop() }
        } catch {
            // A failed status read says nothing about the recording itself; the writer
            // keeps going. Only `running == false` ends a take.
            errorMessage = error.localizedDescription
        }
    }

    public func stop() {
        guard phase == .recording, let session else { return }
        self.session = nil
        if let activity {
            ProcessInfo.processInfo.endActivity(activity)
            self.activity = nil
        }
        meters = meters.map { _ in MeterReading() }
        room?.recordingStopped()
        stopVideo()
        do {
            phase = .finished(try session.stop())
        } catch {
            errorMessage = error.localizedDescription
            phase = .finished(SessionSummary(
                dir: sessionDir?.path ?? "", framesWritten: status?.framesWritten ?? 0,
                droppedFrames: status?.droppedFrames ?? 0, state: .failed,
                stopReason: error.localizedDescription, manifestError: nil))
        }
        scanInterrupted()
    }

    public func newRecording() {
        guard case .finished = phase else { return }
        phase = .idle
        markers = []
        meters = []
        status = nil
        sessionDir = nil
        errorMessage = nil
        refreshDevices()
    }

    // MARK: Video

    /// Waits until the take's video is closed and renamed (call before quitting).
    public func settleVideo() async {
        await videoTask?.value
    }

    private func startVideo(dir: URL) {
        if layout.usesCameras(labels: labels) {
            refreshCameras()
            startCameras(plannedCameras, dir: dir)
            return
        }
        let (preset, camera) = (videoPreset, cameraID)
        let previous = videoTask
        videoTask = Task { [weak self] in
            await previous?.value
            guard let self else { return }
            switch await video.start(dir: dir, preset: preset, cameraID: camera, index: 1) {
            case .recording(let s):
                videoBytesPerSecond = Double(s.bitrate) / 8
                videoText = "Görüntü kaydediliyor · \(s.sizeTitle(preset: preset)) · \(s.camera)"
            case .failed(let reason):
                videoText = "Görüntü kaydı yok: \(reason)"
            }
        }
    }

    private func stopVideo() {
        let previous = videoTask
        videoTask = Task { [weak self] in
            await previous?.value
            guard let self else { return }
            if !rig.isEmpty {
                await stopCameras()
                return
            }
            guard videoBytesPerSecond > 0 else { return }
            let manifest = await video.stop()
            video.closePreview()
            videoBytesPerSecond = 0
            if let manifest, manifest.state == "stopped" {
                videoText = "Görüntü kaydı durdu: \(manifest.reason ?? "bilinmeyen neden")"
            } else {
                videoText = "Görüntü kaydedildi"
            }
        }
    }

    // MARK: Several cameras

    private struct RigCamera {
        let plan: PlannedCamera
        let recorder: any VideoRecorderAPI
        let bytesPerSecond: Double
        let settings: VideoSettings
    }

    /// The layout's cameras: each records on its own; one failing stops only itself.
    private func startCameras(_ plan: [PlannedCamera], dir: URL) {
        let preset = videoPreset
        do {
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            try layout.layoutFile(labels: labels, plan: plan)
                .write(to: dir.appendingPathComponent(StudioLayout.fileName), options: .atomic)
        } catch {
            errorMessage = "Stüdyo düzeni kayda yazılamadı: \(error.localizedDescription)"
        }
        let previous = videoTask
        videoTask = Task { [weak self] in
            await previous?.value
            guard let self else { return }
            var failures: [String] = []
            for cam in plan where !cam.connected {
                let reason = "Kamera bağlı değil."
                let writer = SegmentWriter(dir: dir, camera: cam.index,
                                           settings: VideoSettings(camera: cam.name, width: 0, height: 0, fps: 0,
                                                                   codec: .h264, bitrate: 0))
                _ = await writer.fail(reason: reason)
                failures.append("\(cam.name) bağlı değil.")
            }
            for cam in plan where cam.connected {
                let recorder = makeCamera()
                recorder.onFailure = { [weak self, weak recorder] reason in
                    guard let self, let recorder else { return }
                    cameraFailed(recorder, reason)
                }
                switch await recorder.start(dir: dir, preset: preset, cameraID: cam.cameraID, index: cam.index) {
                case .recording(let s):
                    rig.append(RigCamera(plan: cam, recorder: recorder, bytesPerSecond: Double(s.bitrate) / 8,
                                         settings: s))
                case .failed(let reason):
                    failures.append("\(cam.name): \(reason)")
                }
            }
            videoBytesPerSecond = rig.reduce(0) { $0 + $1.bytesPerSecond }
            rigNotes = failures
            if plan.isEmpty {
                videoText = "Görüntü kaydı yok: düzende kaydedilecek kamera yok (izin ya da seçim)."
            } else if rig.isEmpty {
                videoText = "Görüntü kaydı yok: " + failures.joined(separator: " · ")
            } else {
                let count = failures.isEmpty ? "\(rig.count)" : "\(rig.count)/\(plan.count)"
                // Cameras that fell back below the preset, with their real size.
                let smaller = rig.filter { $0.settings.sizeTitle(preset: preset) != preset.title }
                    .map { "\($0.plan.name) \($0.settings.sizeTitle(preset: preset))" }
                videoText = (["Görüntü kaydediliyor · \(count) kamera · \(preset.title)"] + smaller + failures)
                    .joined(separator: " · ")
            }
        }
    }

    private func stopCameras() async {
        var notes: [String] = []
        let cameras = rig
        rig = []
        for cam in cameras {
            let manifest = await cam.recorder.stop()
            cam.recorder.closePreview()
            if let manifest, manifest.state == "stopped" {
                notes.append("\(cam.plan.name) durdu: \(manifest.reason ?? "bilinmeyen neden")")
            }
        }
        videoBytesPerSecond = 0
        videoText = (["Görüntü kaydedildi · \(cameras.count) kamera"] + rigNotes + notes).joined(separator: " · ")
        rigNotes = []
    }

    private func cameraFailed(_ recorder: any VideoRecorderAPI, _ reason: String) {
        let previous = videoTask
        videoTask = Task { [weak self] in
            await previous?.value
            guard let self, let i = rig.firstIndex(where: { $0.recorder === recorder }) else { return }
            let cam = rig.remove(at: i)
            await recorder.fail(reason: reason)
            recorder.closePreview()
            videoBytesPerSecond -= cam.bytesPerSecond
            rigNotes.append("\(cam.plan.name) durdu: \(reason)")
            videoText = (videoText ?? "") + " · \(cam.plan.name) durdu: \(reason)"
        }
    }

    /// The camera stopped mid-take: video ends with the reason, the audio goes on.
    private func videoFailed(_ reason: String) {
        let previous = videoTask
        videoTask = Task { [weak self] in
            await previous?.value
            guard let self, videoBytesPerSecond > 0 else { return }
            await video.fail(reason: reason)
            video.closePreview()
            videoBytesPerSecond = 0
            videoText = "Görüntü kaydı durdu: \(reason)"
        }
    }

    // MARK: Markers

    public func addMarker() {
        guard phase == .recording, let session else { return }
        do {
            markers.append(try session.addMarker(""))
            room?.markerAdded(label: "")
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func renameMarker(index: Int, label: String) {
        guard let i = markers.firstIndex(where: { $0.index == index }) else { return }
        markers[i].label = label
        guard phase == .recording, let session else { return }
        do {
            try session.setMarkerLabel(index: index, label: label)
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    // MARK: Crash recovery

    /// Lists sessions left in state `recording` (the app or Mac stopped mid-recording).
    public func scanInterrupted() {
        do {
            let current = sessionDir?.standardizedFileURL.path
            interrupted = try engine.scanSessions(root: sessionsRoot).filter {
                $0.state == .recording && !(isRecording && $0.dir == current)
            }
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func repair(_ info: SessionInfo) {
        do {
            let result = try engine.repair(dir: URL(fileURLWithPath: info.dir, isDirectory: true))
            notice = result.failures == 0
                ? "\"\(info.title)\" onarıldı: \(formatElapsed(frames: result.frames)) ses kurtarıldı."
                : "\"\(info.title)\" onarıldı, \(result.failures) iz okunamadı."
        } catch {
            errorMessage = error.localizedDescription
        }
        scanInterrupted()
    }
}
