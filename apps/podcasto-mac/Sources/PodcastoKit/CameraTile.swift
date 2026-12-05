import AVFoundation

/// One camera on the studio page: its picture, or why there is none.
public struct CameraTile: Identifiable {
    /// The camera's ID ("single" for the one-camera setting).
    public let id: String
    /// "Deniz · Kamera B", "Genel plan · Kamera C", or the camera's name.
    public let title: String
    public let session: AVCaptureSession?
    /// "Kamera bulunamadı", or why the camera did not open.
    public let problem: String?
    /// The camera permission was refused: the page offers System Settings.
    public var needsPermission = false
    /// False: previewed only, left out of the take ("Kayda dahil" off).
    public var recorded = true
}
