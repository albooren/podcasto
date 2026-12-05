import Foundation

/// A camera the take records, from the studio layout.
public struct PlannedCamera: Equatable, Sendable {
    /// Number in the file names (`video-NN-…`), from 1.
    public var index: Int
    public var cameraID: String
    public var name: String
    /// `close` or `wide`.
    public var role: String
    /// Who the close-up films (consenting people only).
    public var people: [String]
    /// How late the camera's frames arrive (HDMI), subtracted by the merge.
    public var delayMs: Int
}

/// Who sits at which input, which camera films whom, and the wide shot. Saved between
/// launches; the cameras of a take come from `plan`.
public struct StudioLayout: Codable, Equatable, Sendable {
    public struct Seat: Codable, Equatable, Sendable {
        /// Close camera (unique ID), nil: none.
        public var camera: String?
        /// "Görüntü kaydına izin veriyor".
        public var consent: Bool

        public init(camera: String? = nil, consent: Bool = true) {
            self.camera = camera
            self.consent = consent
        }
    }

    /// One per input channel, in order.
    public var seats: [Seat]
    public var wide: String?
    public var recordWide: Bool
    /// Camera unique ID → delay in ms.
    public var delays: [String: Int]

    public init(seats: [Seat] = [], wide: String? = nil, recordWide: Bool = true, delays: [String: Int] = [:]) {
        self.seats = seats
        self.wide = wide
        self.recordWide = recordWide
        self.delays = delays
    }

    public static let fileName = "duzen.json"

    static func name(_ labels: [String], _ i: Int) -> String {
        let label = labels[i].trimmingCharacters(in: .whitespaces)
        return label.isEmpty ? "Kanal \(i + 1)" : label
    }

    /// Seats that have a channel, with their names.
    private func seated(_ labels: [String]) -> [(name: String, seat: Seat, track: Int)] {
        (0..<min(seats.count, labels.count)).map { (Self.name(labels, $0), seats[$0], $0 + 1) }
    }

    /// The cameras to record: close cameras of consenting people (one per camera, shared
    /// by a two-shot), then the wide shot if it is recorded. Unknown cameras are skipped.
    public func plan(labels: [String], cameras: [CameraInfo]) -> [PlannedCamera] {
        var out: [PlannedCamera] = []
        for (name, seat, _) in seated(labels) where seat.consent {
            guard let id = seat.camera, let info = cameras.first(where: { $0.id == id }) else { continue }
            if let k = out.firstIndex(where: { $0.cameraID == id }) {
                out[k].people.append(name)
            } else {
                out.append(PlannedCamera(index: out.count + 1, cameraID: id, name: info.name, role: "close",
                                         people: [name], delayMs: delays[id] ?? 0))
            }
        }
        if recordWide, let id = wide, let info = cameras.first(where: { $0.id == id }),
           !out.contains(where: { $0.cameraID == id }) {
            out.append(PlannedCamera(index: out.count + 1, cameraID: id, name: info.name, role: "wide",
                                     people: [], delayMs: delays[id] ?? 0))
        }
        return out
    }

    /// What the host should know before recording: consent conflicts, missing cameras, load.
    public func warnings(labels: [String], cameras: [CameraInfo], preset: VideoPreset) -> [String] {
        var out: [String] = []
        let plan = plan(labels: labels, cameras: cameras)
        for (name, seat, _) in seated(labels) {
            if let id = seat.camera, !cameras.contains(where: { $0.id == id }) {
                out.append("\(name) için seçilen kamera bulunamadı (bağlı değil ya da değişti).")
            }
            guard !seat.consent else { continue }
            for cam in plan where cam.cameraID == seat.camera || cam.role == "wide" {
                out.append("\(name) görüntü kaydına izin vermedi, \(cam.name) onu da çekiyor.")
            }
        }
        if recordWide, let id = wide, !cameras.contains(where: { $0.id == id }) {
            out.append("Genel plan için seçilen kamera bulunamadı (bağlı değil ya da değişti).")
        }
        if !plan.isEmpty, preset != .off {
            let gb = Double(preset.bytesPerHour) * Double(plan.count) / 1e9
            out.append("\(plan.count) kamera · \(preset.title) · saatte ~\(Int(gb.rounded())) GB")
            if plan.count > 2, preset == .fourK {
                out.append("USB bant genişliği ve kodlama kapasitesi sınırda olabilir; önce kısa bir deneme kaydı yapın.")
            }
        }
        return out
    }

    /// `duzen.json` for the merge: people by track, cameras by number, role and delay.
    public func layoutFile(labels: [String], plan: [PlannedCamera]) throws -> Data {
        let people: [[String: Any]] = labels.indices.map { i in
            let name = Self.name(labels, i)
            let camera = plan.first { $0.role == "close" && $0.people.contains(name) }?.index
            return ["track": i + 1, "name": name, "camera": camera.map { $0 as Any } ?? NSNull()]
        }
        let cams: [[String: Any]] = plan.map { c in
            ["index": c.index, "name": c.name, "role": c.role,
             "person": c.people.first.map { $0 as Any } ?? NSNull(), "offset_ms": c.delayMs]
        }
        return try JSONSerialization.data(withJSONObject: ["people": people, "cameras": cams],
                                          options: [.prettyPrinted, .sortedKeys])
    }
}
