import CoreMedia
import Foundation

/// Converts capture timestamps to the clock the recorder and the room use.
public enum HostClock {
    /// A host-time-clock time (`mach_absolute_time`, which stops during sleep) as ns on the
    /// sleep-inclusive clock (`mach_continuous_time`), like the audio anchors.
    public static func continuousNs(_ hostTime: CMTime) -> UInt64 {
        let pts = CMTimeConvertScale(hostTime, timescale: 1_000_000_000, method: .roundHalfAwayFromZero).value
        let absolute = Int64(clock_gettime_nsec_np(CLOCK_UPTIME_RAW))
        let continuous = Int64(clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW))
        return UInt64(max(0, continuous - (absolute - pts)))
    }
}
