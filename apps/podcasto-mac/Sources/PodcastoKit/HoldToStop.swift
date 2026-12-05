import Foundation

/// Stop needs the button held for a full second, so a stray click never ends a recording.
public struct HoldToStop: Equatable, Sendable {
    public static let duration: TimeInterval = 1.0
    private var pressedAt: Date?

    public init() {}

    public mutating func press(at now: Date) {
        if pressedAt == nil { pressedAt = now }
    }

    /// 0…1 while held, 0 when not pressed.
    public func progress(at now: Date) -> Double {
        guard let pressedAt else { return 0 }
        return min(1, max(0, now.timeIntervalSince(pressedAt) / Self.duration))
    }

    public func isComplete(at now: Date) -> Bool {
        progress(at: now) >= 1
    }

    /// True if the press lasted long enough to stop.
    public mutating func release(at now: Date) -> Bool {
        defer { pressedAt = nil }
        return isComplete(at: now)
    }
}
