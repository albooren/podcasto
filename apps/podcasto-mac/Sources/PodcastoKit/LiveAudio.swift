import AVFoundation
import os

/// A buffer copied in the tap and used only on the audio queue afterwards.
private struct Handoff: @unchecked Sendable {
    let buffer: AVAudioPCMBuffer
}

/// Echo cancellation is tried first; some Macs refuse it (AVAudioEngine error -10875 on
/// every input/output pair), and then the call runs without it rather than not at all.
enum VoiceProcessingFallback {
    /// Starts with echo cancellation, or after `reset` without it. True when it is on.
    static func start(_ attempt: (_ voiceProcessing: Bool) throws -> Void, reset: () -> Void) throws -> Bool {
        do {
            try attempt(true)
            return true
        } catch {
            reset()
            try attempt(false)
            return false
        }
    }
}

/// Where live-call packets go and come from: a host room or a guest connection.
public protocol RoomAudioTransport: AnyObject, Sendable {
    func sendAudio(seq: UInt32, _ data: Data)
    func receiveAudio() -> (sender: UInt32, seq: UInt32, data: Data)?
}

/// The live call: microphone → echo cancellation → Opus → room, and room → jitter
/// buffers → mix → speakers. Uses the system's default input and output; the local
/// recording is separate and uses the device picked in the studio.
public final class LiveAudio: @unchecked Sendable {
    private let transport: any RoomAudioTransport
    private let queue = DispatchQueue(label: "podcasto.live-audio", qos: .userInteractive)
    private let engine = AVAudioEngine()
    private let ring = SampleRing(capacity: 48_000, maxBacklog: 9_600)
    private let peakLock = OSAllocatedUnfairLock(initialState: Float(0))
    private let mutedLock = OSAllocatedUnfairLock(initialState: false)
    private let peerPeakLock = OSAllocatedUnfairLock(initialState: [UInt32: Float]())
    private let monoFormat = AVAudioFormat(
        commonFormat: .pcmFormatFloat32, sampleRate: OpusFrame.sampleRate, channels: 1, interleaved: false)!

    // Touched only on `queue`.
    private var encoder: OpusEncoder?
    private var converter: AVAudioConverter?
    private var pending: [Float] = []
    private var seq: UInt32 = 0
    private let playout = Playout()
    private var timer: DispatchSourceTimer?
    private var source: AVAudioSourceNode?
    /// False when the call runs without echo cancellation (headphones needed).
    public private(set) var echoCancelled = true

    public init(transport: any RoomAudioTransport) {
        self.transport = transport
    }

    /// Stops sending (the room is told separately); playback continues.
    public var muted: Bool {
        get { mutedLock.withLock { $0 } }
        set { mutedLock.withLock { $0 = newValue } }
    }

    /// Microphone peak (0…1) since the last call, for the green room meter.
    public func takeInputPeak() -> Float {
        peakLock.withLock { p in
            defer { p = 0 }
            return p
        }
    }

    /// Each other person's loudest sample (0…1) since the last call, by participant id.
    public func takePeerPeaks() -> [UInt32: Float] {
        peerPeakLock.withLock { p in
            defer { p = [:] }
            return p
        }
    }

    public func start() throws {
        encoder = try OpusEncoder()
        echoCancelled = try VoiceProcessingFallback.start({ try startEngine(voiceProcessing: $0) }, reset: resetEngine)
        let timer = DispatchSource.makeTimerSource(queue: queue)
        timer.schedule(deadline: .now(), repeating: .milliseconds(20), leeway: .milliseconds(2))
        timer.setEventHandler { [weak self] in self?.playTick() }
        timer.resume()
        self.timer = timer
    }

    private func startEngine(voiceProcessing: Bool) throws {
        let input = engine.inputNode
        if input.isVoiceProcessingEnabled != voiceProcessing {
            try input.setVoiceProcessingEnabled(voiceProcessing)
        }
        let inFormat = input.outputFormat(forBus: 0)
        guard inFormat.sampleRate > 0, inFormat.channelCount > 0 else {
            throw EngineError.engine("Mikrofon açılamadı.")
        }
        converter = AVAudioConverter(from: inFormat, to: monoFormat)
        input.installTap(onBus: 0, bufferSize: 1024, format: inFormat) { [weak self] buffer, _ in
            guard let self, let copy = buffer.copy() as? AVAudioPCMBuffer else { return }
            let handoff = Handoff(buffer: copy)
            self.queue.async { self.capture(handoff.buffer) }
        }
        let ring = self.ring
        let source = AVAudioSourceNode(format: monoFormat) { _, _, frameCount, abl in
            let buffers = UnsafeMutableAudioBufferListPointer(abl)
            for buffer in buffers {
                guard let data = buffer.mData?.assumingMemoryBound(to: Float.self) else { continue }
                ring.read(into: UnsafeMutableBufferPointer(start: data, count: Int(frameCount)))
            }
            return noErr
        }
        self.source = source
        engine.attach(source)
        engine.connect(source, to: engine.mainMixerNode, format: monoFormat)
        engine.prepare()
        try engine.start()
    }

    /// Undoes a failed `startEngine` so it can be tried again.
    private func resetEngine() {
        engine.stop()
        engine.inputNode.removeTap(onBus: 0)
        if let source {
            engine.detach(source)
            self.source = nil
        }
        converter = nil
    }

    public func stop() {
        timer?.cancel()
        timer = nil
        engine.inputNode.removeTap(onBus: 0)
        engine.stop()
        if let source {
            engine.detach(source)
            self.source = nil
        }
        // Wait for work already queued so nothing touches the transport after this returns.
        queue.sync {}
    }

    private func capture(_ buffer: AVAudioPCMBuffer) {
        guard let converter, let encoder else { return }
        let ratio = OpusFrame.sampleRate / buffer.format.sampleRate
        let capacity = AVAudioFrameCount(Double(buffer.frameLength) * ratio) + 64
        guard let out = AVAudioPCMBuffer(pcmFormat: monoFormat, frameCapacity: capacity) else { return }
        var given = false
        var error: NSError?
        _ = converter.convert(to: out, error: &error) { _, status in
            if given {
                status.pointee = .noDataNow
                return nil
            }
            given = true
            status.pointee = .haveData
            return buffer
        }
        guard let data = out.floatChannelData else { return }
        let samples = UnsafeBufferPointer(start: data[0], count: Int(out.frameLength))
        let peak = samples.reduce(Float(0)) { max($0, abs($1)) }
        peakLock.withLock { $0 = max($0, peak) }
        pending.append(contentsOf: samples)
        while pending.count >= OpusFrame.samples {
            let frame = Array(pending.prefix(OpusFrame.samples))
            pending.removeFirst(OpusFrame.samples)
            guard !muted, let packet = encoder.encode(frame) else { continue }
            transport.sendAudio(seq: seq, packet)
            seq &+= 1
        }
    }

    private func playTick() {
        while let packet = transport.receiveAudio() {
            playout.receive(sender: packet.sender, seq: packet.seq, data: packet.data)
        }
        ring.write(playout.nextFrame())
        let peaks = playout.takePeaks()
        if !peaks.isEmpty {
            peerPeakLock.withLock { p in p.merge(peaks, uniquingKeysWith: max) }
        }
    }
}
