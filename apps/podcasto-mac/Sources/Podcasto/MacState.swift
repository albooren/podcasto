import AVFoundation
import IOKit
import PodcastoKit

/// Facts about this Mac that explain a silent input.
enum MacState {
    /// True when a MacBook lid is closed (clamshell mode). False on desktops or when unknown.
    static var lidClosed: Bool {
        let root = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching("IOPMrootDomain"))
        guard root != 0 else { return false }
        defer { IOObjectRelease(root) }
        let value = IORegistryEntryCreateCFProperty(root, "AppleClamshellState" as CFString, kCFAllocatorDefault, 0)
        return (value?.takeRetainedValue() as? Bool) ?? false
    }

    static var micAccess: Bool {
        AVCaptureDevice.authorizationStatus(for: .audio) == .authorized
    }

    /// The recorder's stop reason, in Turkish with the likely cause.
    static func explain(_ reason: String) -> String {
        RecorderReason.text(reason, micAccess: micAccess, lidClosed: lidClosed)
    }
}
