import Foundation

public let sampleRate: UInt64 = 48_000

/// `HH:MM:SS` of a 48 kHz frame count.
public func formatElapsed(frames: UInt64) -> String {
    let s = frames / sampleRate
    return String(format: "%02llu:%02llu:%02llu", s / 3600, s / 60 % 60, s % 60)
}

/// Remaining time in Turkish: `3 sa 10 dk`, `12 dk`, `1 dk'dan az`.
public func formatDuration(seconds: UInt64) -> String {
    let minutes = seconds / 60
    if minutes == 0 { return "1 dk'dan az" }
    if minutes < 60 { return "\(minutes) dk" }
    return "\(minutes / 60) sa \(minutes % 60) dk"
}
