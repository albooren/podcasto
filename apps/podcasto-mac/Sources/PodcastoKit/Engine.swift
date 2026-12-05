import CPodcasto
import Foundation

public enum EngineError: Error, Equatable, LocalizedError {
    /// The recorder reported an error (its message).
    case engine(String)
    /// The recording was already stopped.
    case stopped
    /// The library returned something that is not the expected JSON.
    case malformed(String)

    public var errorDescription: String? {
        switch self {
        case .engine(let message): message
        case .stopped: "Kayıt zaten durduruldu."
        case .malformed(let detail): "Kayıt motorundan beklenmeyen yanıt: \(detail)"
        }
    }
}

/// The recorder, as the studio uses it. `FFIEngine` is the real one.
public protocol EngineAPI: Sendable {
    func devices() throws -> [DeviceInfo]
    /// An unused folder under `root` for `title` (not created).
    func sessionDir(root: URL, title: String) throws -> URL
    func start(_ config: StartConfig) throws -> (StartInfo, any RecordingSession)
    func scanSessions(root: URL) throws -> [SessionInfo]
    func repair(dir: URL) throws -> RepairResult
}

/// A recording in progress. After `stop()` every call throws `EngineError.stopped`.
public protocol RecordingSession: AnyObject {
    func status() throws -> RecorderStatus
    func addMarker(_ label: String) throws -> MarkerInfo
    func setMarkerLabel(index: Int, label: String) throws
    func stop() throws -> SessionSummary
}

private struct ErrorEnvelope: Decodable { var error: String? }
private struct DevicesEnvelope: Decodable { var devices: [DeviceInfo] }
private struct SessionsEnvelope: Decodable { var sessions: [SessionInfo] }
private struct DirEnvelope: Decodable { var dir: String }

private let decoder: JSONDecoder = {
    let d = JSONDecoder()
    d.keyDecodingStrategy = .convertFromSnakeCase
    return d
}()

private let encoder: JSONEncoder = {
    let e = JSONEncoder()
    e.keyEncodingStrategy = .convertToSnakeCase
    return e
}()

/// Takes ownership of a string from the library, frees it, and decodes it.
private func take<T: Decodable>(_ type: T.Type, _ pointer: UnsafeMutablePointer<CChar>?) throws -> T {
    guard let pointer else { throw EngineError.malformed("null") }
    let data = Data(String(cString: pointer).utf8)
    podcasto_string_free(pointer)
    if let message = (try? decoder.decode(ErrorEnvelope.self, from: data))?.error {
        throw EngineError.engine(message)
    }
    do {
        return try decoder.decode(T.self, from: data)
    } catch {
        throw EngineError.malformed(String(decoding: data.prefix(200), as: UTF8.self))
    }
}

private struct Empty: Decodable {}

/// The Rust recorder through its C API.
public struct FFIEngine: EngineAPI {
    public init() {}

    public func devices() throws -> [DeviceInfo] {
        try take(DevicesEnvelope.self, podcasto_devices()).devices
    }

    public func sessionDir(root: URL, title: String) throws -> URL {
        let dir = try take(DirEnvelope.self, podcasto_session_dir(root.path, title)).dir
        return URL(fileURLWithPath: dir, isDirectory: true)
    }

    public func start(_ config: StartConfig) throws -> (StartInfo, any RecordingSession) {
        let json = String(decoding: try encoder.encode(config), as: UTF8.self)
        var out: UnsafeMutablePointer<CChar>?
        let handle = podcasto_start(json, &out)
        guard let handle else {
            _ = try take(Empty.self, out)
            throw EngineError.malformed("no handle and no error")
        }
        do {
            let info = try take(StartInfo.self, out)
            return (info, RecordingHandle(handle))
        } catch {
            podcasto_string_free(podcasto_stop(handle))
            throw error
        }
    }

    public func scanSessions(root: URL) throws -> [SessionInfo] {
        try take(SessionsEnvelope.self, podcasto_scan_sessions(root.path)).sessions
    }

    public func repair(dir: URL) throws -> RepairResult {
        try take(RepairResult.self, podcasto_repair(dir.path))
    }
}

/// Owns a recorder handle; the handle is freed exactly once, by `stop()` or `deinit`.
public final class RecordingHandle: RecordingSession {
    private var handle: OpaquePointer?

    init(_ handle: OpaquePointer) {
        self.handle = handle
    }

    deinit {
        if let handle { podcasto_string_free(podcasto_stop(handle)) }
    }

    private func live() throws -> OpaquePointer {
        guard let handle else { throw EngineError.stopped }
        return handle
    }

    public func status() throws -> RecorderStatus {
        try take(RecorderStatus.self, podcasto_status(try live()))
    }

    public func addMarker(_ label: String) throws -> MarkerInfo {
        try take(MarkerInfo.self, podcasto_add_marker(try live(), label))
    }

    public func setMarkerLabel(index: Int, label: String) throws {
        guard index >= 0 else { throw EngineError.engine("no marker with index \(index)") }
        _ = try take(Empty.self, podcasto_set_marker_label(try live(), index, label))
    }

    public func stop() throws -> SessionSummary {
        let h = try live()
        handle = nil
        return try take(SessionSummary.self, podcasto_stop(h))
    }
}
