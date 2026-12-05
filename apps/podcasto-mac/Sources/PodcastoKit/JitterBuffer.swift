import Foundation

/// Reorders one sender's packets and plays them on a steady 20 ms grid.
public struct JitterBuffer: Equatable, Sendable {
    public enum Slot: Equatable, Sendable {
        /// Not enough packets yet; play nothing for this sender.
        case buffering
        case packet(Data)
        /// The packet for this slot never came (or came too late).
        case lost
    }

    /// After this many lost slots in a row the sender is treated as silent and buffering
    /// starts again (talk resumed after a pause or a reconnect).
    public static let resetAfterMisses = 50

    private let target: Int
    private var packets: [UInt32: Data] = [:]
    private var next: UInt32?
    private var misses = 0

    public init(target: Int = 3) {
        self.target = max(1, target)
    }

    /// `a` comes before `b`, with sequence numbers wrapping around.
    private static func before(_ a: UInt32, _ b: UInt32) -> Bool {
        Int32(bitPattern: a &- b) < 0
    }

    public mutating func push(seq: UInt32, payload: Data) {
        if let next, Self.before(seq, next) { return } // late or already played
        packets[seq] = packets[seq] ?? payload
    }

    public mutating func pop() -> Slot {
        if next == nil {
            guard packets.count >= target, let first = earliest() else { return .buffering }
            next = first
            misses = 0
        }
        trimBacklog()
        guard let seq = next else { return .buffering }
        next = seq &+ 1
        if let data = packets.removeValue(forKey: seq) {
            misses = 0
            return .packet(data)
        }
        misses += 1
        if misses >= Self.resetAfterMisses {
            next = nil
            misses = 0
            packets.removeAll()
        }
        return .lost
    }

    private func earliest() -> UInt32? {
        packets.keys.min { Self.before($0, $1) }
    }

    private func latest() -> UInt32? {
        packets.keys.max { Self.before($0, $1) }
    }

    /// A queue far beyond the target means added delay; jump ahead to the newest packets.
    private mutating func trimBacklog() {
        guard packets.count > target * 4, let newest = latest() else { return }
        let start = newest &- UInt32(target - 1)
        packets = packets.filter { !Self.before($0.key, start) }
        next = start
    }
}
