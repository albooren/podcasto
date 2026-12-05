import Foundation

/// The recorder stops with English reasons meant for logs. The app knows more than the
/// recorder (microphone permission, the MacBook lid), so it tells the user the likely cause.
public enum RecorderReason {
    /// The start of the recorder's `SILENCE_REASON` (crates/recorder/src/engine.rs).
    static let silencePrefix = "no audio signal"

    /// - Parameters:
    ///   - micAccess: whether Podcasto may use the microphone.
    ///   - lidClosed: whether the MacBook lid is closed; the built-in microphone is then off.
    public static func text(_ reason: String, micAccess: Bool, lidClosed: Bool) -> String {
        guard reason.hasPrefix(silencePrefix) else { return reason }
        if !micAccess {
            return "Mikrofondan hiç ses gelmedi: Podcasto'nun mikrofon izni yok. Sistem Ayarları → Gizlilik ve Güvenlik → Mikrofon'dan Podcasto'yu açın."
        }
        if lidClosed {
            return "Mikrofondan hiç ses gelmedi. MacBook'un kapağı kapalı; kapak kapalıyken dahili mikrofon ve kamera çalışmaz. Kapağı açın ya da başka bir mikrofon seçin."
        }
        return "Mikrofondan hiç ses gelmedi. Mikrofon sessize alınmış ya da bağlantısı kopmuş olabilir; girişi kontrol edip başka bir mikrofonla yeniden deneyin."
    }
}
