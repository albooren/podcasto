import AppKit
import AVFoundation
import PodcastoKit
import SwiftUI

/// The "Stüdyo" page: inputs, cameras, take health, markers, and the take's summary.
struct StudioPage: View {
    @ObservedObject var model: StudioModel
    @ObservedObject var room: RoomModel
    @ObservedObject var merge: MergeModel
    @ObservedObject var nav: NavigationModel
    /// A guest session on this Mac has the camera.
    var guestHoldsCamera = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                if !model.interrupted.isEmpty, !model.isRecording {
                    RecoveryBanner(model: model)
                }
                if let message = model.errorMessage {
                    MessageRow(text: message, color: Theme.warn, systemImage: "exclamationmark.triangle.fill") {
                        model.errorMessage = nil
                    }
                }
                if let notice = model.notice {
                    MessageRow(text: notice, color: Theme.ok, systemImage: "checkmark.circle.fill", dismiss: nil)
                }
                if case .finished(let summary) = model.phase {
                    SummaryCard(model: model, summary: summary)
                    MergePanel(merge: merge, dir: URL(fileURLWithPath: summary.dir, isDirectory: true),
                               pendingNames: room.pendingTransferNames)
                }
                HStack(alignment: .top, spacing: 20) {
                    VStack(alignment: .leading, spacing: 18) {
                        let compact = StripStyle.compact(people: model.labels.count + (room.isOpen ? room.guests.count : 0))
                        LocalChannels(model: model, compact: compact)
                        if room.isOpen {
                            GuestStrips(room: room, compact: compact)
                        }
                        if model.isRecording {
                            HistoryCard(model: model)
                        } else if case .finished = model.phase {
                            EmptyView()
                        } else {
                            ReadyChecklist(model: model, room: room)
                        }
                    }
                    .frame(maxWidth: .infinity)
                    VStack(spacing: 14) {
                        InviteCard(room: room, studio: model, nav: nav)
                        if model.videoPreset != .off || model.isRecording {
                            CameraTiles(model: model, guestHoldsCamera: guestHoldsCamera)
                        } else {
                            VideoOffPanel(model: model)
                        }
                        if model.isRecording || !model.markers.isEmpty {
                            MarkersPanel(model: model)
                        }
                        HealthPanel(model: model)
                    }
                    .frame(width: 340)
                }
            }
            .padding(.horizontal, 24)
            .padding(.vertical, 20)
        }
    }
}

/// Video is off: says so where the camera would be, and turns it on from here.
private struct VideoOffPanel: View {
    @ObservedObject var model: StudioModel

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Label("Görüntü kaydı kapalı", systemImage: "video.slash")
                .font(.system(size: 13, weight: .semibold))
            Text("Kayıt yalnızca ses alıyor. Açarsan kendini burada görürsün ve kayıt görüntüyü de alır; macOS ilk seferde kamera izni ister.")
                .font(.system(size: 12))
                .foregroundStyle(Theme.muted)
                .fixedSize(horizontal: false, vertical: true)
            Button("Görüntüyü aç (1080p)") { model.turnOnVideo() }
                .buttonStyle(.secondary)
                .buttonStyle(.borderedProminent)
                .disabled(model.isRecording)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .panel()
    }
}

/// The cameras before and during the take, with a button to hide them (remembered).
private struct CameraTiles: View {
    @ObservedObject var model: StudioModel
    let guestHoldsCamera: Bool

    private var closedPreviewText: String {
        if guestHoldsCamera { return "Kamera şu an konuk oturumunda; oturum bitince burada açılır" }
        return model.previewShown ? "Kamera açılıyor…" : "Önizleme kapalı; Podcasto öne gelince açılır"
    }

    var body: some View {
        if model.studioPreviewHidden {
            // Same place and size as the picture, so the layout does not jump.
            placeholder(systemImage: "video.slash",
                        text: model.isRecording ? "Önizleme kapalı · görüntü kaydediliyor" : "Kamera kapalı")
                .overlay(alignment: .topTrailing) {
                    cornerButton(systemImage: "eye", help: "Önizlemeyi aç") { model.studioPreviewHidden = false }
                }
        } else if model.cameraTiles.isEmpty {
            // The camera is opening (or no camera records this take): keep the place.
            if !model.isRecording {
                placeholder(systemImage: "video", text: closedPreviewText)
            }
        } else {
            VStack(spacing: 8) {
                ForEach(model.cameraTiles) { tile in
                    tileView(tile)
                }
            }
            .overlay(alignment: .topTrailing) {
                cornerButton(systemImage: "eye.slash",
                             help: model.isRecording ? "Önizlemeyi kapat (görüntü kaydı sürer)" : "Kamerayı kapat") {
                    model.studioPreviewHidden = true
                }
            }
        }
    }

    private func placeholder(systemImage: String, text: String) -> some View {
        VStack(spacing: 6) {
            Image(systemName: systemImage).font(.system(size: 18))
            Text(text).font(.system(size: 12))
        }
        .foregroundStyle(Theme.muted)
        .frame(maxWidth: .infinity)
        .frame(height: 158)
        .background(.black)
        .clipShape(RoundedRectangle(cornerRadius: 8))
        .accessibilityElement(children: .contain)
    }

    private func cornerButton(systemImage: String, help: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: systemImage)
                .padding(6)
                .background(.black.opacity(0.55), in: RoundedRectangle(cornerRadius: 6))
        }
        .buttonStyle(.plain)
        .padding(6)
        .help(help)
        .accessibilityLabel(help)
    }

    private func tileView(_ tile: CameraTile) -> some View {
        let height: CGFloat = model.cameraTiles.count > 1 ? 120 : 158
        return ZStack(alignment: .bottomLeading) {
            if let session = tile.session, tile.problem == nil {
                CameraPreview(session: session)
            } else {
                VStack(spacing: 6) {
                    Image(systemName: "video.slash")
                    Text(tile.needsPermission ? "Podcasto'nun kameraya erişim izni yok." : tile.problem ?? "Kamera açılıyor…")
                        .font(.system(size: 11))
                        .multilineTextAlignment(.center)
                        .fixedSize(horizontal: false, vertical: true)
                    if tile.needsPermission {
                        Button("Kamera iznini aç") {
                            if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Camera") {
                                NSWorkspace.shared.open(url)
                            }
                        }
                        .controlSize(.small)
                    }
                }
                .foregroundStyle(Theme.muted)
                .padding(10)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            HStack(spacing: 6) {
                Text(tile.title)
                    .font(.system(size: 11, weight: .medium))
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .help(tile.title)
                    .padding(.horizontal, 6)
                    .padding(.vertical, 2)
                    .background(.black.opacity(0.55), in: RoundedRectangle(cornerRadius: 4))
                Spacer(minLength: 4)
                if !model.isRecording {
                    Toggle("Kayda dahil", isOn: Binding(get: { tile.recorded },
                                                        set: { model.setCameraRecorded(tile.id, $0) }))
                        .toggleStyle(.switch)
                        .controlSize(.mini)
                        .fixedSize()
                        .font(.system(size: 11, weight: .medium))
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(.black.opacity(0.55), in: RoundedRectangle(cornerRadius: 4))
                        .help(tile.recorded ? "Bu kamera kayda girer." : "Bu kamera yalnızca önizlenir, kayda girmez.")
                }
            }
            .padding(6)
        }
        .overlay(alignment: .top) {
            if !tile.recorded, !model.isRecording {
                Text("Kayda girmeyecek")
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(.black)
                    .padding(.horizontal, 7)
                    .padding(.vertical, 2)
                    .background(Theme.warn, in: Capsule())
                    .padding(.top, 8)
            }
        }
        .frame(height: height)
        .frame(maxWidth: .infinity)
        .background(.black)
        .clipShape(RoundedRectangle(cornerRadius: 8))
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Kamera: \(tile.title)\(tile.problem.map { ", \($0)" } ?? "")")
    }
}

/// Stops only after being held for a full second; shows the progress while held.
struct HoldToStopButton: View {
    let onStop: () -> Void
    @State private var hold = HoldToStop()
    /// Resets on its own when SwiftUI cancels the gesture (focus loss, an alert), so a
    /// cancelled press can never complete into a stop.
    @GestureState private var pressing = false
    @State private var progress = 0.0

    var body: some View {
        HStack(spacing: 8) {
            ZStack {
                Circle().stroke(.white.opacity(0.3), lineWidth: 2)
                Circle().trim(from: 0, to: progress).stroke(.white, lineWidth: 2).rotationEffect(.degrees(-90))
                RoundedRectangle(cornerRadius: 2).fill(.white).frame(width: 7, height: 7)
            }
            .frame(width: 20, height: 20)
            Text(pressing ? "Bırakmayın…" : "Durdurmak için basılı tut")
                .font(.system(size: 15, weight: .bold))
        }
        .padding(.horizontal, 12)
        .frame(height: ControlSize.header)
        .background(Theme.record, in: RoundedRectangle(cornerRadius: 8))
        .foregroundStyle(.white)
        .contentShape(Rectangle())
        .gesture(
            DragGesture(minimumDistance: 0)
                .updating($pressing) { _, state, _ in state = true }
                .onEnded { _ in
                    if hold.release(at: Date()) { onStop() }
                }
        )
        .onChange(of: pressing) { _, isPressed in
            if isPressed {
                hold.press(at: Date())
                withAnimation(.linear(duration: HoldToStop.duration)) { progress = 1 }
            } else {
                _ = hold.release(at: .distantPast)
                withAnimation(.easeOut(duration: 0.15)) { progress = 0 }
            }
        }
        .task(id: pressing) {
            // Stop as soon as the second is up, without waiting for the release.
            guard pressing else { return }
            try? await Task.sleep(for: .seconds(HoldToStop.duration))
            if !Task.isCancelled, pressing, hold.isComplete(at: Date()) {
                hold = HoldToStop()
                onStop()
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Kaydı durdur")
        .accessibilityHint("Durdurmak için bir saniye basılı tutun")
        .accessibilityAction { onStop() }
    }
}

struct MessageRow: View {
    let text: String
    let color: Color
    let systemImage: String
    let dismiss: (() -> Void)?

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: systemImage).foregroundStyle(color)
            Text(text).textSelection(.enabled)
            Spacer()
            if let dismiss {
                Button("Kapat", action: dismiss).buttonStyle(.borderless)
            }
        }
        .panel()
    }
}

private struct SummaryCard: View {
    @ObservedObject var model: StudioModel
    let summary: SessionSummary

    var body: some View {
        let failed = summary.state != .finished
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Image(systemName: failed ? "exclamationmark.octagon.fill" : "checkmark.seal.fill")
                    .foregroundStyle(failed ? Theme.warn : Theme.ok)
                Text(failed ? "Kayıt bir sorunla durdu" : "Kayıt tamamlandı")
                    .font(.system(size: 15, weight: .semibold))
            }
            Text("Süre \(formatElapsed(frames: summary.framesWritten)) · \(model.markers.count) işaret · kayıp örnek \(summary.droppedFrames)")
                .foregroundStyle(Theme.muted)
            if let reason = summary.stopReason {
                Text("Neden: \(MacState.explain(reason))").foregroundStyle(failed ? Theme.warn : Theme.muted)
            }
            if let manifestError = summary.manifestError {
                Text("session.json yazılamadı: \(manifestError). Ses dosyaları tam.").foregroundStyle(Theme.warn)
            }
            Button("Finder'da göster") { reveal(URL(fileURLWithPath: summary.dir)) }
                .buttonStyle(.secondary)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .panel()
    }
}
