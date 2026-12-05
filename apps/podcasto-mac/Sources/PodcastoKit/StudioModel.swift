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
    public static let studioPreviewHiddenKey = "studioPreviewHidden"
    public static let camerasLeftOutKey = "camerasLeftOut"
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
    @Published public var labels: [String] = [] {
        // The layout's cameras and their names follow the channels' names.
        didSet { if labels != oldValue { schedulePreview() } }
    }
    /// Which input channels are recorded, one per channel (remembered per input device).
    @Published public var recordChannels: [Bool] = [] {
        didSet { saveRecordChannels() }
    }
    @Published public private(set) var phase: Phase = .idle
    @Published public private(set) var meters: [MeterReading] = []
    @Published public private(set) var status: RecorderStatus?
    @Published public private(set) var markers: [MarkerInfo] = []
    /// The take's last five minutes, a lane per channel and per guest.
    @Published public private(set) var history = LevelHistory()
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
    /// The studio page is on screen (and the app in front): the preview may run.
    /// The studio page is in front and may show the cameras.
    public private(set) var previewShown = false
    /// Layout cameras opened for the preview, by camera ID; the take records with them.
    private var previewers: [String: any VideoRecorderAPI] = [:]
    @Published private var previewPlan: [PlannedCamera] = []
    @Published private var previewProblems: [String: String] = [:]
    @Published private var previewOpen = false
    /// The last preview open was refused the camera permission.
    @Published private var previewDenied = false
    private var previewPreset: VideoPreset = .off
    private var previewCameraID: String?
    private var singlePreviewOpen = false
    /// The take's cameras are recording or not yet closed; the preview waits for them.
    private var takeOwnsCameras = false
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
            schedulePreview()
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
            schedulePreview()
        }
    }

    /// The cameras the next take records (empty: the single-camera setting applies).
    public var plannedCameras: [PlannedCamera] {
        layout.plan(labels: labels, cameras: availableCameras)
    }

    /// The cameras on the studio page: the ones recording during a take, otherwise the ones
    /// the next take will record (when the preview is shown).
    public var cameraTiles: [CameraTile] {
        if phase == .recording {
            if !rig.isEmpty {
                return rig.map { CameraTile(id: $0.plan.cameraID, title: Self.tileTitle($0.plan),
                                            session: $0.recorder.previewSession, problem: nil) }
            }
            return video.previewSession.map { [CameraTile(id: "single", title: singleCameraName, session: $0, problem: nil)] } ?? []
        }
        guard previewOpen else { return [] }
        if !previewPlan.isEmpty {
            return previewPlan.map { cam in
                CameraTile(id: cam.cameraID, title: Self.tileTitle(cam),
                           session: previewers[cam.cameraID]?.previewSession,
                           problem: cam.connected ? previewProblems[cam.cameraID] : "Kamera bulunamadı",
                           needsPermission: cam.connected && previewDenied,
                           recorded: isCameraRecorded(cam.cameraID))
            }
        }
        return [CameraTile(id: "single", title: singleCameraName, session: video.previewSession,
                           problem: previewProblems["single"], needsPermission: previewDenied,
                           recorded: isCameraRecorded("single"))]
    }

    static func tileTitle(_ cam: PlannedCamera) -> String {
        cam.people.isEmpty ? "Genel plan · \(cam.name)" : "\(cam.people.joined(separator: ", ")) · \(cam.name)"
    }

    private var singleCameraName: String {
        availableCameras.first { $0.id == cameraID }?.name ?? availableCameras.first?.name ?? "Kamera"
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
            schedulePreview()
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
        defer { schedulePreview() }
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

    /// True while this Mac is a guest in someone else's room: that host runs the take,
    /// so this Mac does not start one of its own.
    @Published public var guestSessionActive = false

    public func start(now: Date) {
        guard phase == .idle, !guestSessionActive else { return }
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
                video: videoPreset != .off && takeRecordsVideo
            )
            let (info, session) = try engine.start(config)
            self.session = session
            sessionDir = URL(fileURLWithPath: info.dir, isDirectory: true)
            recordingDevice = info.device
            ballistics = Array(repeating: MeterBallistics(), count: info.channels)
            meters = Array(repeating: MeterReading(), count: info.channels)
            markers = []
            history.reset()
            status = nil
            lastTick = now
            activity = ProcessInfo.processInfo.beginActivity(
                options: [.userInitiated, .idleSystemSleepDisabled],
                reason: "Podcasto kayıt yapıyor"
            )
            phase = .recording
            videoText = nil
            videoBytesPerSecond = 0
            // The preview's cameras go to the take; what the take does not use is closed.
            previewOpen = false
            previewPlan = []
            if config.video, let dir = sessionDir {
                takeOwnsCameras = true
                startVideo(dir: dir)
            } else {
                closePreviewCameras()
            }
            room?.recordingStarted(sessionId: UUID().uuidString, dir: sessionDir, videoMax: guestVideoMax)
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    /// Polls the recorder (call ~20 times a second while recording).
    /// The channel's name for people: its label, else "Kanal N".
    public func channelTitle(_ index: Int) -> String {
        let label = index < labels.count ? labels[index].trimmingCharacters(in: .whitespaces) : ""
        return label.isEmpty ? "Kanal \(index + 1)" : label
    }

    /// Adds this moment to `history`: this Mac's channels, then the guests' live levels
    /// (linear peaks). Called on every poll while the take runs.
    public func recordHistory(guests: [(id: UInt32, name: String, level: Float)]) {
        guard phase == .recording, let s = status else { return }
        let channels = meters.indices.map {
            (key: "c\($0)", name: channelTitle($0), level: LevelScale.fraction(dB: meters[$0].level))
        }
        let others = guests.map { (key: "g\($0.id)", name: $0.name, level: LevelScale.fraction(peak: $0.level)) }
        history.push(channels + others, at: Double(s.timelineFrames) / Double(sampleRate))
    }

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
        schedulePreview()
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

    /// Hides the camera preview on the studio page (remembered); the take still records video.
    public var studioPreviewHidden: Bool {
        get { defaults.bool(forKey: Self.studioPreviewHiddenKey) }
        set {
            objectWillChange.send()
            defaults.set(newValue, forKey: Self.studioPreviewHiddenKey)
            schedulePreview()
        }
    }

    /// "Kayda dahil" on a camera tile: the camera's ID, or "single" for the one-camera setting.
    /// A camera left out is still previewed; the take does not record it (remembered).
    public func isCameraRecorded(_ id: String) -> Bool {
        !(defaults.stringArray(forKey: Self.camerasLeftOutKey) ?? []).contains(id)
    }

    public func setCameraRecorded(_ id: String, _ recorded: Bool) {
        var out = Set(defaults.stringArray(forKey: Self.camerasLeftOutKey) ?? [])
        if recorded { out.remove(id) } else { out.insert(id) }
        objectWillChange.send()
        defaults.set(out.sorted(), forKey: Self.camerasLeftOutKey)
    }

    /// The layout's cameras the take records (not left out on their tiles).
    public var recordedCameras: [PlannedCamera] {
        plannedCameras.filter { isCameraRecorded($0.cameraID) }
    }

    /// False when every camera is left out: the take is audio-only.
    public var takeRecordsVideo: Bool { recordedCameraCount > 0 }

    /// How many cameras the next take records (video quality aside).
    public var recordedCameraCount: Int {
        layout.usesCameras(labels: labels) ? recordedCameras.count : (isCameraRecorded("single") ? 1 : 0)
    }

    /// "Görüntüyü aç" on the studio page: video at 1080p unless a quality is already chosen.
    /// The preview then opens the camera, which asks for the camera permission the first time.
    public func turnOnVideo() {
        if videoPreset == .off { videoPreset = .hd1080 }
    }

    /// The studio page appeared or went away (or the app came to the front or left it).
    public func setPreviewShown(_ shown: Bool) {
        guard shown != previewShown else { return }
        previewShown = shown
        if shown { refreshCameras() }
        schedulePreview()
    }

    /// Opens or closes the preview cameras, after any camera work already queued.
    private func schedulePreview() {
        let previous = videoTask
        videoTask = Task { [weak self] in
            await previous?.value
            await self?.applyPreview()
        }
    }

    private func applyPreview() async {
        // During a take the cameras belong to it; leaving the page never stops them.
        guard phase != .recording, !takeOwnsCameras else { return }
        let wanted = previewShown && !studioPreviewHidden && videoPreset != .off
        let usesLayout = layout.usesCameras(labels: labels)
        let plan = wanted && usesLayout ? plannedCameras : []
        if previewPreset != videoPreset || previewCameraID != cameraID { closePreviewCameras() }
        previewPreset = videoPreset
        previewCameraID = cameraID
        for (id, cam) in previewers where !plan.contains(where: { $0.connected && $0.cameraID == id }) {
            cam.closePreview()
            previewers[id] = nil
        }
        if singlePreviewOpen, !(wanted && !usesLayout) {
            video.closePreview()
            singlePreviewOpen = false
        }
        var problems: [String: String] = [:]
        var denied = false
        if wanted, !usesLayout, !singlePreviewOpen {
            do {
                try await video.openPreview(cameraID: cameraID, preset: videoPreset)
                // A take started meanwhile: it opens the camera its own way; this one goes.
                guard previewStillWanted else { return video.closePreview() }
                singlePreviewOpen = true
            } catch {
                problems["single"] = error.localizedDescription
                denied = denied || error as? VideoCaptureError == .denied
            }
        }
        for cam in plan where cam.connected && previewers[cam.cameraID] == nil {
            let recorder = makeCamera()
            do {
                try await recorder.openPreview(cameraID: cam.cameraID, preset: videoPreset)
                guard previewStillWanted else { return recorder.closePreview() }
                previewers[cam.cameraID] = recorder
            } catch {
                problems[cam.cameraID] = error.localizedDescription
                denied = denied || error as? VideoCaptureError == .denied
            }
        }
        previewPlan = plan
        previewProblems = problems
        previewDenied = denied
        previewOpen = wanted
    }

    /// False when a take started while a preview camera was opening.
    private var previewStillWanted: Bool { phase != .recording && !takeOwnsCameras }

    private func closePreviewCameras() {
        for cam in previewers.values { cam.closePreview() }
        previewers = [:]
        if singlePreviewOpen {
            video.closePreview()
            singlePreviewOpen = false
        }
    }

    /// Waits until the take's video is closed and renamed (call before quitting).
    public func settleVideo() async {
        await videoTask?.value
    }

    private func startVideo(dir: URL) {
        if layout.usesCameras(labels: labels) {
            if singlePreviewOpen {
                video.closePreview()
                singlePreviewOpen = false
            }
            refreshCameras()
            startCameras(recordedCameras, dir: dir)
            return
        }
        // The single camera keeps running from the preview into the take.
        singlePreviewOpen = false
        for cam in previewers.values { cam.closePreview() }
        previewers = [:]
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
            defer { takeOwnsCameras = false }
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
                let recorder = previewers.removeValue(forKey: cam.cameraID) ?? makeCamera()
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
            for unused in previewers.values { unused.closePreview() }
            previewers = [:]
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
