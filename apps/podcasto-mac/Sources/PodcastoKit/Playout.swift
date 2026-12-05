import Foundation
import os

/// Sums frames and clamps to ±1.
public func mix(_ frames: [[Float]], count: Int) -> [Float] {
    var out = [Float](repeating: 0, count: count)
    for frame in frames {
        for i in 0..<min(count, frame.count) { out[i] += frame[i] }
    }
    for i in 0..<count { out[i] = min(1, max(-1, out[i])) }
    return out
}

/// Everyone else's voices: a jitter buffer and decoder per sender, mixed every 20 ms.
public final class Playout {
    private struct Sender {
        var buffer: JitterBuffer
        let decoder: OpusDecoder
        var lastHeard: Date
    }

    public static let forgetAfter: TimeInterval = 10
    private let target: Int
    private var senders: [UInt32: Sender] = [:]
    private var peaks: [UInt32: Float] = [:]

    public init(target: Int = 3) {
        self.target = target
    }

    public var activeSenders: [UInt32] { senders.keys.sorted() }

    public func receive(sender: UInt32, seq: UInt32, data: Data, now: Date = Date()) {
        if senders[sender] == nil {
            guard let decoder = try? OpusDecoder() else { return }
            senders[sender] = Sender(buffer: JitterBuffer(target: target), decoder: decoder, lastHeard: now)
        }
        senders[sender]?.buffer.push(seq: seq, payload: data)
        senders[sender]?.lastHeard = now
    }

    /// Each sender's loudest sample since the last call. Only senders that played.
    public func takePeaks() -> [UInt32: Float] {
        defer { peaks = [:] }
        return peaks
    }

    /// The next 20 ms of the mix.
    public func nextFrame(now: Date = Date()) -> [Float] {
        var frames: [[Float]] = []
        for id in senders.keys {
            guard var s = senders[id] else { continue }
            switch s.buffer.pop() {
            case .buffering: break
            case .packet(let data):
                let pcm = s.decoder.decode(data)
                peaks[id] = max(peaks[id] ?? 0, pcm.reduce(Float(0)) { max($0, abs($1)) })
                frames.append(pcm)
            case .lost: frames.append(s.decoder.decode(nil))
            }
            senders[id] = s
        }
        senders = senders.filter { now.timeIntervalSince($0.value.lastHeard) < Self.forgetAfter }
        return mix(frames, count: OpusFrame.samples)
    }
}

/// Hands mixed audio to the output callback. Short lock, no allocation on read; the
/// oldest samples are dropped when more than `maxBacklog` wait, to keep latency low.
public final class SampleRing: @unchecked Sendable {
    private let lock = OSAllocatedUnfairLock()
    private var storage: [Float]
    private var readIndex = 0
    private var count = 0
    private let maxBacklog: Int

    public init(capacity: Int, maxBacklog: Int) {
        storage = [Float](repeating: 0, count: capacity)
        self.maxBacklog = min(maxBacklog, capacity)
    }

    public func write(_ samples: [Float]) {
        lock.lock()
        defer { lock.unlock() }
        for s in samples {
            storage[(readIndex + count) % storage.count] = s
            if count < storage.count { count += 1 } else { readIndex = (readIndex + 1) % storage.count }
        }
        if count > maxBacklog {
            readIndex = (readIndex + count - maxBacklog) % storage.count
            count = maxBacklog
        }
    }

    /// Fills `out`; missing samples are silence.
    public func read(into out: UnsafeMutableBufferPointer<Float>) {
        lock.lock()
        defer { lock.unlock() }
        for i in 0..<out.count {
            if count > 0 {
                out[i] = storage[readIndex]
                readIndex = (readIndex + 1) % storage.count
                count -= 1
            } else {
                out[i] = 0
            }
        }
    }
}
