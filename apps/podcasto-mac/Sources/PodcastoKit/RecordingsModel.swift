import Foundation

/// One take in the recordings folder, as the Kayıtlar page lists it.
public struct RecordingRow: Equatable, Identifiable, Sendable {
    public enum Status: Equatable, Sendable {
        /// The take this app is recording right now.
        case recordingNow
        /// Left unfinished by a crash or power loss: needs repair.
        case interrupted
        case finished
        /// Finished and merged (its `teslim/` folder exists).
        case merged
        case failed

        public var title: String {
            switch self {
            case .recordingNow: "Kaydediliyor"
            case .interrupted: "Yarım kaldı"
            case .finished: "Kayıt tamam"
            case .merged: "Birleştirildi"
            case .failed: "Kayıt başarısız"
            }
        }
    }

    public var info: SessionInfo
    public var status: Status
    /// "01:04:40".
    public var duration: String
    public var id: String { info.id }
    public var dir: URL { URL(fileURLWithPath: info.dir, isDirectory: true) }
    public var started: Date { Date(timeIntervalSince1970: Double(info.startedAtUnixMs) / 1000) }
}

/// The Kayıtlar page: every take in the recordings folder, newest first.
@MainActor
public final class RecordingsModel: ObservableObject {
    @Published public private(set) var rows: [RecordingRow] = []
    @Published public private(set) var errorMessage: String?

    private let engine: any EngineAPI
    private let isMerged: (URL) -> Bool

    public init(engine: any EngineAPI = FFIEngine(),
                isMerged: @escaping (URL) -> Bool = { dir in
                    FileManager.default.fileExists(atPath: dir.appendingPathComponent("teslim").path)
                }) {
        self.engine = engine
        self.isMerged = isMerged
    }

    /// Takes that need the user (interrupted ones to repair).
    public var attentionCount: Int { rows.filter { $0.status == .interrupted }.count }

    /// Rescans `root`. `recording` are the takes being recorded now (the host's, the guest's),
    /// which are never "interrupted".
    public func refresh(root: URL, recording: [URL]) {
        do {
            let current = Set(recording.map(\.standardizedFileURL.path))
            rows = try engine.scanSessions(root: root)
                .sorted { $0.startedAtUnixMs > $1.startedAtUnixMs }
                .map { info in
                    let dir = URL(fileURLWithPath: info.dir, isDirectory: true)
                    return RecordingRow(info: info, status: status(info, dir: dir, current: current),
                                        duration: formatElapsed(frames: info.framesWritten))
                }
            errorMessage = nil
        } catch {
            rows = []
            errorMessage = error.localizedDescription
        }
    }

    private func status(_ info: SessionInfo, dir: URL, current: Set<String>) -> RecordingRow.Status {
        switch info.state {
        case .recording: current.contains(dir.standardizedFileURL.path) ? .recordingNow : .interrupted
        case .failed: .failed
        case .finished: isMerged(dir) ? .merged : .finished
        }
    }
}
