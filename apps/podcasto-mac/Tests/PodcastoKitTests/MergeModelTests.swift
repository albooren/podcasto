import Foundation
@testable import PodcastoKit
import XCTest

final class FakeMerge: MergeAPI, @unchecked Sendable {
    var result: Result<MergeReport, Error> = .failure(EngineError.engine("yok"))
    var calls: [(String, Double, Double)] = []
    func merge(dir: URL, lufs: Double, truePeak: Double) throws -> MergeReport {
        calls.append((dir.path, lufs, truePeak))
        return try result.get()
    }
}

func source(_ person: String, _ offset: Double, _ drift: Double, _ confidence: String, _ method: String,
            uncertainty: Double? = 1) -> MergeSource {
    MergeSource(file: "02 \(person).wav", person: person, offsetMs: offset, driftPpm: drift,
                confidence: confidence, method: method, uncertaintyMs: uncertainty, gapsS: [])
}

@MainActor
final class MergeModelTests: XCTestCase {
    var api: FakeMerge!
    var model: MergeModel!

    override func setUp() async throws {
        api = FakeMerge()
        model = MergeModel(api: api, defaults: UserDefaults(suiteName: "merge-\(UUID())")!)
    }

    func testRunReportsLinesAndUsesSettings() async {
        let report = MergeReport(
            dir: "/tmp/s/teslim", lengthS: 60,
            sources: [source("Sen", 0, 0, "yüksek", "reference"), source("Deniz", 41.4, 0.83, "yüksek", "clock")],
            problems: ["Mert: dosyalar henüz gelmedi, birleştirmeye girmedi."],
            loudness: MergeLoudness(gainDb: 3, limitedByPeak: false, lufsAfter: -16, truePeakAfterDb: -2.5),
            lufsTarget: -19, truePeakTarget: -1)
        api.result = .success(report)
        model.lufsTarget = -19
        await model.run(dir: URL(fileURLWithPath: "/tmp/s"))
        XCTAssertEqual(api.calls.first?.1, -19)
        guard case .done(let got) = model.state else { return XCTFail("\(model.state)") }
        XCTAssertEqual(got, report)
        XCTAssertEqual(model.lines, ["Sen · zaman çizgisinin referansı",
                                     "Deniz +41 ms · drift 0,8 ppm · yüksek güven"])
        XCTAssertEqual(model.loudnessText, "Karışım: -16,0 LUFS, tepe -2,5 dBTP")
    }

    func testStateBelongsToTheMergedTake() async {
        api.result = .failure(EngineError.engine("x"))
        let x = URL(fileURLWithPath: "/tmp/x"), y = URL(fileURLWithPath: "/tmp/y")
        await model.run(dir: x)
        XCTAssertEqual(model.state(for: x), .failed("x"))
        XCTAssertEqual(model.state(for: URL(fileURLWithPath: "/tmp/x/")), .failed("x"))
        XCTAssertEqual(model.state(for: y), .idle)
        XCTAssertTrue(model.lines(for: y).isEmpty)
    }

    func testFailureShowsMessage() async {
        api.result = .failure(EngineError.engine("Oturum hâlâ kayıtta"))
        await model.run(dir: URL(fileURLWithPath: "/tmp/s"))
        XCTAssertEqual(model.state, .failed("Oturum hâlâ kayıtta"))
    }

    func testLineTexts() {
        XCTAssertEqual(MergeModel.line(source("Ali", -500.4, -1.26, "orta", "clock", uncertainty: 18)),
                       "Ali -500 ms · drift -1,3 ppm · orta güven (±18 ms)")
        XCTAssertEqual(MergeModel.line(source("Ece", 2000, 0, "düşük", "wall_clock", uncertainty: nil)),
                       "Ece +2000 ms · düşük güven: saat verisi yok, saatlere göre yerleştirildi; elle kontrol edin")
        let peak = MergeLoudness(gainDb: -4, limitedByPeak: true, lufsAfter: -18.2, truePeakAfterDb: -1)
        XCTAssertEqual(MergeModel.loudnessText(peak), "Karışım: -18,2 LUFS, tepe -1,0 dBTP (tepe sınırı nedeniyle hedefin altında)")
    }

    func testPendingWarningDoesNotBlock() {
        XCTAssertNil(model.pendingWarning(names: []))
        XCTAssertEqual(model.pendingWarning(names: ["Deniz", "Mert"]),
                       "Henüz gelmeyen konuk dosyaları: Deniz, Mert. Şimdi birleştirirsen pakete girmezler; geldiklerinde yeniden birleştirebilirsin.")
    }
}

@MainActor
final class MergeVideoLineTests: XCTestCase {
    func testVideoLines() {
        XCTAssertEqual(MergeModel.videoLine(MergeVideo(person: "Deniz", camera: "FaceTime", segments: 3, startS: 1.5,
                                                       state: "finished")),
                       "Deniz görüntüsü · 3 bölüm · 0:01,5'ten başlıyor")
        XCTAssertEqual(MergeModel.videoLine(MergeVideo(person: "Mert", camera: "", segments: 0, startS: 0,
                                                       state: "stopped")),
                       "Mert görüntüsü · bölüm yok")
    }

    func testReportWithoutVideoStillDecodes() throws {
        let json = #"{"dir":"/t","length_s":1,"sources":[],"problems":[],"loudness":{"gain_db":0,"limited_by_peak":false,"lufs_after":null,"true_peak_after_db":null},"lufs_target":-16,"true_peak_target":-1}"#
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        let r = try d.decode(MergeReport.self, from: Data(json.utf8))
        XCTAssertEqual(r.video, [])
        XCTAssertNil(r.timeline)
    }
}

@MainActor
final class MergeProgramLineTests: XCTestCase {
    func testProgramLine() throws {
        let json = #"{"dir":"/t","length_s":1,"sources":[],"problems":[],"loudness":{"gain_db":0,"limited_by_peak":false,"lufs_after":null,"true_peak_after_db":null},"lufs_target":-16,"true_peak_target":-1,"video":[],"program":{"cuts":37,"shots":[{"label":"Genel plan","seconds":12.5}]}}"#
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        let r = try d.decode(MergeReport.self, from: Data(json.utf8))
        XCTAssertEqual(MergeModel.programLine(r.program),
                       "Otomatik kurgu: 37 geçiş · \"Program (otomatik)\" proje.fcpxml'de, liste gecisler.txt'de")
        XCTAssertNil(MergeModel.programLine(nil))
        XCTAssertEqual(MergeModel.programLine(MergeProgram(cuts: 0, shots: [])),
                       "Otomatik kurgu: geçiş yok (konuşma bulunamadı ya da tek kamera)")
    }
}
