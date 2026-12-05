import Foundation

/// The studio's merge step: runs the merge off the main thread and words the result.
@MainActor
public final class MergeModel: ObservableObject {
    public enum State: Equatable {
        case idle
        case running
        case done(MergeReport)
        case failed(String)
    }

    public static let lufsKey = "mergeLufs"
    public static let truePeakKey = "mergeTruePeak"
    /// Loudness targets offered in Settings (podcast platforms, broadcast).
    public static let lufsChoices: [Double] = [-14, -16, -19, -23]

    @Published public private(set) var state: State = .idle
    /// The take `state` is about; panels for other takes show `.idle`.
    @Published public private(set) var dir: URL?
    @Published public var lufsTarget: Double {
        didSet { defaults.set(lufsTarget, forKey: Self.lufsKey) }
    }
    @Published public var truePeakTarget: Double {
        didSet { defaults.set(truePeakTarget, forKey: Self.truePeakKey) }
    }

    private let api: any MergeAPI
    private let defaults: UserDefaults

    public init(api: any MergeAPI = FFIMerge(), defaults: UserDefaults = .standard) {
        self.api = api
        self.defaults = defaults
        lufsTarget = defaults.object(forKey: Self.lufsKey) as? Double ?? -16
        truePeakTarget = defaults.object(forKey: Self.truePeakKey) as? Double ?? -1
    }

    public var isRunning: Bool { state == .running }

    /// Merges the take in `dir` into `dir/teslim/`.
    public func run(dir: URL) async {
        guard !isRunning else { return }
        self.dir = dir
        state = .running
        let (api, lufs, peak) = (api, lufsTarget, truePeakTarget)
        let result = await Task.detached {
            Result { try api.merge(dir: dir, lufs: lufs, truePeak: peak) }
        }.value
        switch result {
        case .success(let report): state = .done(report)
        case .failure(let error): state = .failed(error.localizedDescription)
        }
    }

    /// True when `state` is about the take in `dir`.
    public func isAbout(_ dir: URL) -> Bool {
        self.dir?.standardizedFileURL.path == dir.standardizedFileURL.path
    }

    /// The merge state as the panel of the take in `dir` shows it.
    public func state(for dir: URL) -> State { isAbout(dir) ? state : .idle }

    public func lines(for dir: URL) -> [String] { isAbout(dir) ? lines : [] }

    public var lines: [String] {
        guard case .done(let report) = state else { return [] }
        return report.sources.map(Self.line) + report.video.map(Self.videoLine)
    }

    public var programText: String? {
        guard case .done(let report) = state else { return nil }
        return Self.programLine(report.program)
    }

    /// "Otomatik kurgu: 37 geçiş · …".
    public nonisolated static func programLine(_ p: MergeProgram?) -> String? {
        guard let p else { return nil }
        guard p.cuts > 0 else { return "Otomatik kurgu: geçiş yok (konuşma bulunamadı ya da tek kamera)" }
        return "Otomatik kurgu: \(p.cuts) geçiş · \"Program (otomatik)\" proje.fcpxml'de, liste gecisler.txt'de"
    }

    /// "Deniz görüntüsü · 3 bölüm · 0:01,5'ten başlıyor".
    public nonisolated static func videoLine(_ v: MergeVideo) -> String {
        guard v.segments > 0 else { return "\(v.person) görüntüsü · bölüm yok" }
        let minutes = Int(v.startS) / 60
        let seconds = v.startS - Double(minutes * 60)
        let start = "\(minutes):" + (seconds < 10 ? "0" : "") + decimal(seconds, 1)
        return "\(v.person) görüntüsü · \(v.segments) bölüm · \(start)'ten başlıyor"
    }

    public var loudnessText: String? {
        guard case .done(let report) = state else { return nil }
        return Self.loudnessText(report.loudness)
    }

    /// Shown next to Birleştir while some guests' files are still arriving.
    public func pendingWarning(names: [String]) -> String? {
        guard !names.isEmpty else { return nil }
        return "Henüz gelmeyen konuk dosyaları: \(names.joined(separator: ", ")). "
            + "Şimdi birleştirirsen pakete girmezler; geldiklerinde yeniden birleştirebilirsin."
    }

    /// "Deniz +41 ms · drift 0,8 ppm · yüksek güven".
    public nonisolated static func line(_ s: MergeSource) -> String {
        if s.method == "reference" { return "\(s.person) · zaman çizgisinin referansı" }
        let ms = Int(s.offsetMs.rounded())
        let offset = "\(s.person) \(ms >= 0 ? "+" : "")\(ms) ms"
        if s.method == "wall_clock" {
            return "\(offset) · \(s.confidence) güven: saat verisi yok, saatlere göre yerleştirildi; elle kontrol edin"
        }
        var text = "\(offset) · drift \(decimal(s.driftPpm, 1)) ppm · \(s.confidence) güven"
        if s.confidence != "yüksek", let u = s.uncertaintyMs {
            text += " (±\(Int(u.rounded())) ms)"
        }
        return text
    }

    public nonisolated static func loudnessText(_ l: MergeLoudness) -> String {
        guard let lufs = l.lufsAfter, let peak = l.truePeakAfterDb else { return "Karışım sessiz." }
        let base = "Karışım: \(decimal(lufs, 1)) LUFS, tepe \(decimal(peak, 1)) dBTP"
        return l.limitedByPeak ? base + " (tepe sınırı nedeniyle hedefin altında)" : base
    }

    private nonisolated static func decimal(_ v: Double, _ digits: Int) -> String {
        String(format: "%.\(digits)f", v).replacingOccurrences(of: ".", with: ",")
    }
}
