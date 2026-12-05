import Foundation

/// `video.json`: one camera's recording in a take, read by the transfer and the merge.
public struct VideoManifest: Codable, Equatable, Sendable {
    public struct Segment: Codable, Equatable, Sendable {
        public var file: String
        /// Capture time of the first and last frame, ns on the sleep-inclusive clock.
        public var firstFrameNs: UInt64
        public var lastFrameNs: UInt64
        public var frames: Int
        public var dropped: Int
    }

    public var camera: String
    public var width: Int
    public var height: Int
    public var fps: Double
    public var codec: String
    /// `recording`, `withdrawing` (the guest is deciding), `finished`, `stopped` (with a
    /// reason) or `withdrawn`.
    public var state: String
    public var reason: String?
    public var withdrawnAtNs: UInt64?
    public var deletedSegments: Int
    public var segments: [Segment]

    public static let fileName = "video.json"

    /// Camera 1 writes `video.json`, camera n `video-NN.json`.
    public static func fileName(camera: Int) -> String {
        camera == 1 ? fileName : String(format: "video-%02d.json", camera)
    }

    /// No more segments will be added.
    public var isFinal: Bool { !["recording", "withdrawing"].contains(state) }

    public func encoded() throws -> Data {
        let encoder = JSONEncoder()
        encoder.keyEncodingStrategy = .convertToSnakeCase
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        return try encoder.encode(self)
    }

    public static func decode(_ data: Data) throws -> VideoManifest {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        return try decoder.decode(VideoManifest.self, from: data)
    }
}
