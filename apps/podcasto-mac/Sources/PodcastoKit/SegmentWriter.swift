import AVFoundation
import CoreMedia
import Foundation

/// Writes one camera's frames as closed `.mov` segments plus `video.json`.
///
/// A segment is written under a hidden name and renamed when it is complete, so the
/// transfer never sees a half-written file, and a crash loses at most the open segment.
/// `video.json` is rewritten (atomically) after every change. Thread-safe: frames may
/// arrive on the capture queue while the app calls the other methods.
public final class SegmentWriter: @unchecked Sendable {
    private struct Open {
        let writer: AVAssetWriter
        let input: AVAssetWriterInput
        let index: Int
        let part: URL
        let startPTS: CMTime
        var firstNs: UInt64 = 0
        var lastNs: UInt64 = 0
        var lastPTS: CMTime = .invalid
        var lastDuration: CMTime = .invalid
        var frames = 0
        var dropped = 0
    }

    /// At most this many segments per take (`video-NN-000` … `-999`).
    static let maxSegments = 1000
    /// Video stops below this much free disk, well before the audio could run out.
    static let minFreeBytes: Int64 = 2 << 30
    public static let lowDiskReason = "Diskte yer azaldı; görüntü durdu, ses kaydı sürüyor."

    private let queue = DispatchQueue(label: "podcasto.video.segments")
    private let closing = DispatchGroup()
    private let dir: URL
    private let camera: Int
    private let settings: VideoSettings
    private let segmentLength: CMTime
    private let realTime: Bool
    private let toContinuousNs: @Sendable (CMTime) -> UInt64
    private var state: VideoManifest
    private var current: Open?
    private var nextIndex = 0
    private var accepting = true
    private let freeBytes: @Sendable () -> Int64?
    private var framesSinceDiskCheck = 0
    private var stoppedHandler: (@Sendable (String) -> Void)?

    /// Called (off the main thread) when video stops on its own: encoder or file error,
    /// low disk, segment limit. Not called for `finish`, `fail` or a withdrawal.
    public var onStopped: (@Sendable (String) -> Void)? {
        get { queue.sync { stoppedHandler } }
        set { queue.sync { stoppedHandler = newValue } }
    }

    /// `realTime: false` waits for the encoder instead of dropping a frame (tests).
    public init(dir: URL, camera: Int = 1, settings: VideoSettings, segmentSeconds: Double = 300,
                realTime: Bool = true,
                toContinuousNs: @escaping @Sendable (CMTime) -> UInt64 = HostClock.continuousNs,
                freeBytes: (@Sendable () -> Int64?)? = nil) {
        self.freeBytes = freeBytes ?? { [dir] in
            let values = try? dir.resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey])
            return values?.volumeAvailableCapacityForImportantUsage
        }
        self.dir = dir
        self.camera = camera
        self.settings = settings
        self.segmentLength = CMTime(seconds: segmentSeconds, preferredTimescale: 1000)
        self.realTime = realTime
        self.toContinuousNs = toContinuousNs
        state = VideoManifest(camera: settings.camera, width: settings.width, height: settings.height,
                              fps: settings.fps, codec: settings.codec.rawValue, state: "recording",
                              reason: nil, withdrawnAtNs: nil, deletedSegments: 0, segments: [])
        removeOrphans()
        queue.sync { save() }
    }

    /// Hidden parts of this camera left by a crash: never complete, never sent.
    private func removeOrphans() {
        let prefix = String(format: ".video-%02d-", camera)
        let names = (try? FileManager.default.contentsOfDirectory(atPath: dir.path)) ?? []
        for name in names where name.hasPrefix(prefix) && name.hasSuffix(".part.mov") {
            try? FileManager.default.removeItem(at: dir.appendingPathComponent(name))
        }
    }

    public var manifest: VideoManifest { queue.sync { state } }

    func segmentName(_ index: Int) -> String {
        String(format: "video-%02d-%03d.mov", camera, index)
    }

    /// One captured frame. Ignored once the recording was stopped or withdrawn.
    public func append(_ sample: CMSampleBuffer) {
        queue.sync {
            guard accepting else { return }
            let pts = sample.presentationTimeStamp
            if let open = current, CMTimeCompare(pts - open.startPTS, segmentLength) >= 0 {
                close(open)
                current = nil
            }
            framesSinceDiskCheck += 1
            if current == nil || framesSinceDiskCheck >= max(1, Int(settings.fps)) {
                framesSinceDiskCheck = 0
                if let free = freeBytes(), free < Self.minFreeBytes {
                    stopLocked(reason: Self.lowDiskReason, notify: true)
                    return
                }
            }
            if current == nil {
                guard let opened = openSegment(at: pts) else { return }
                current = opened
            }
            guard var open = current else { return }
            if !realTime {
                let deadline = Date().addingTimeInterval(2)
                while !open.input.isReadyForMoreMediaData, Date() < deadline { usleep(1000) }
            }
            guard open.input.isReadyForMoreMediaData else {
                open.dropped += 1
                current = open
                return
            }
            guard open.input.append(sample) else {
                stopLocked(reason: "Kodlayıcı hatası: \(open.writer.error?.localizedDescription ?? "bilinmeyen hata").",
                           notify: true)
                return
            }
            let ns = toContinuousNs(pts)
            if open.frames == 0 { open.firstNs = ns }
            open.lastNs = ns
            open.frames += 1
            open.lastPTS = pts
            open.lastDuration = sample.duration
            current = open
        }
    }

    /// Frames the capture pipeline dropped before they reached the writer.
    public func noteDropped(_ count: Int = 1) {
        queue.sync {
            if var open = current {
                open.dropped += count
                current = open
            }
        }
    }

    /// Ends the recording normally. With no frames at all, says so in the manifest.
    public func finish() async -> VideoManifest {
        queue.sync {
            accepting = false
            closeCurrent()
        }
        await closed()
        return queue.sync {
            switch state.state {
            case "recording":
                if state.segments.isEmpty {
                    state.state = "stopped"
                    state.reason = "Kameradan görüntü gelmedi."
                } else {
                    state.state = "finished"
                }
            case "withdrawing":
                // The guest never chose: what they recorded with consent stays.
                state.state = "withdrawn"
            default:
                break
            }
            save()
            return state
        }
    }

    /// Stops video for good (camera lost, encoder or disk error); audio is not affected.
    public func fail(reason: String) async -> VideoManifest {
        queue.sync { stopLocked(reason: reason) }
        await closed()
        return queue.sync {
            save()
            return state
        }
    }

    /// The guest withdrew consent: the open segment closes at once and no frame is taken
    /// after this. The manifest stays non-final until `resolveWithdrawal`.
    public func withdraw(atNs: UInt64) async {
        queue.sync {
            accepting = false
            closeCurrent()
            if !state.isFinal {
                state.state = "withdrawing"
                state.withdrawnAtNs = atNs
            }
            save()
        }
        await closed()
        queue.sync { save() }
    }

    /// The guest's choice for the video recorded before the withdrawal.
    public func resolveWithdrawal(delete: Bool) async -> VideoManifest {
        await closed()
        return queue.sync {
            if delete {
                for segment in state.segments {
                    try? FileManager.default.removeItem(at: dir.appendingPathComponent(segment.file))
                }
                state.deletedSegments += state.segments.count
                state.segments = []
            }
            state.state = "withdrawn"
            save()
            return state
        }
    }

    // MARK: - On `queue`

    private func stopLocked(reason: String, notify: Bool = false) {
        let wasAccepting = accepting
        accepting = false
        if notify, wasAccepting, let handler = stoppedHandler {
            DispatchQueue.global().async { handler(reason) }
        }
        if let open = current {
            if open.writer.status == .failed {
                open.writer.cancelWriting()
                try? FileManager.default.removeItem(at: open.part)
            } else {
                close(open)
            }
            current = nil
        }
        if !state.isFinal || state.state == "finished" {
            state.state = "stopped"
            state.reason = reason
        }
        save()
    }

    private func closeCurrent() {
        if let open = current { close(open) }
        current = nil
    }

    private func openSegment(at pts: CMTime) -> Open? {
        guard nextIndex < Self.maxSegments else {
            stopLocked(reason: "Görüntü kaydı en fazla \(Self.maxSegments) bölüm olabilir.", notify: true)
            return nil
        }
        let index = nextIndex
        nextIndex += 1
        let part = dir.appendingPathComponent(".\(segmentName(index)).part.mov")
        try? FileManager.default.removeItem(at: part)
        let codec: AVVideoCodecType = settings.codec == .hevc ? .hevc : .h264
        let output: [String: Any] = [
            AVVideoCodecKey: codec,
            AVVideoWidthKey: settings.width,
            AVVideoHeightKey: settings.height,
            AVVideoCompressionPropertiesKey: [
                AVVideoAverageBitRateKey: settings.bitrate,
                AVVideoExpectedSourceFrameRateKey: settings.fps,
            ],
        ]
        do {
            let writer = try AVAssetWriter(outputURL: part, fileType: .mov)
            let input = AVAssetWriterInput(mediaType: .video, outputSettings: output)
            input.expectsMediaDataInRealTime = realTime
            guard writer.canAdd(input) else {
                stopLocked(reason: "Görüntü kodlayıcısı bu ayarları kabul etmedi.", notify: true)
                return nil
            }
            writer.add(input)
            guard writer.startWriting() else {
                stopLocked(reason: "Görüntü dosyası açılamadı: \(writer.error?.localizedDescription ?? "bilinmeyen hata").",
                           notify: true)
                return nil
            }
            writer.startSession(atSourceTime: pts)
            return Open(writer: writer, input: input, index: index, part: part, startPTS: pts)
        } catch {
            stopLocked(reason: "Görüntü dosyası açılamadı: \(error.localizedDescription).", notify: true)
            return nil
        }
    }

    /// Finishes the segment in the background; renamed and listed once complete.
    private func close(_ open: Open) {
        guard open.frames > 0 else {
            open.writer.cancelWriting()
            try? FileManager.default.removeItem(at: open.part)
            return
        }
        let duration = open.lastDuration.isValid && open.lastDuration > .zero
            ? open.lastDuration : CMTime(seconds: 1 / settings.fps, preferredTimescale: 600)
        open.input.markAsFinished()
        open.writer.endSession(atSourceTime: open.lastPTS + duration)
        let segment = VideoManifest.Segment(file: segmentName(open.index), firstFrameNs: open.firstNs,
                                            lastFrameNs: open.lastNs, frames: open.frames,
                                            dropped: open.dropped)
        nonisolated(unsafe) let writer = open.writer
        let part = open.part
        closing.enter()
        writer.finishWriting { [self] in
            queue.async { [self] in
                defer { closing.leave() }
                let target = dir.appendingPathComponent(segment.file)
                if writer.status == .completed, (try? FileManager.default.moveItem(at: part, to: target)) != nil {
                    state.segments.append(segment)
                    state.segments.sort { $0.file < $1.file }
                } else {
                    try? FileManager.default.removeItem(at: part)
                    if !state.isFinal || state.state == "withdrawing" {
                        state.reason = "Bir görüntü bölümü yazılamadı: \(writer.error?.localizedDescription ?? "bilinmeyen hata")."
                    }
                }
                save()
            }
        }
    }

    private func save() {
        guard let data = try? state.encoded() else { return }
        try? data.write(to: dir.appendingPathComponent(VideoManifest.fileName(camera: camera)), options: .atomic)
    }

    private func closed() async {
        await withCheckedContinuation { (done: CheckedContinuation<Void, Never>) in
            closing.notify(queue: queue) { done.resume() }
        }
    }
}
