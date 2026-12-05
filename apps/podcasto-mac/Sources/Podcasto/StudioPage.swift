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
                HStack(alignment: .top, spacing: 14) {
                    ChannelsPanel(model: model)
                        .frame(maxWidth: .infinity)
                    VStack(spacing: 14) {
                        if model.videoPreset != .off || model.isRecording {
                            CameraTiles(model: model)
                        } else {
                            VideoOffPanel(model: model)
                        }
                        if room.isOpen {
                            GuestSummary(room: room) { nav.page = .invite }
                        }
                        HealthPanel(model: model)
                        if model.isRecording || !model.markers.isEmpty {
                            MarkersPanel(model: model)
                        }
                    }
                    .frame(width: 280)
                }
            }
            .padding(16)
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
                placeholder(systemImage: "video", text: "Kamera açılıyor…")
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

/// The open room in one line on the studio page; the controls are on the guests page.
private struct GuestSummary: View {
    @ObservedObject var room: RoomModel
    let open: () -> Void

    var body: some View {
        let waiting = room.guests.filter { $0.badge == .waiting }.count
        let inRoom = room.guests.count - waiting
        VStack(alignment: .leading, spacing: 8) {
            SectionTitle(text: "Konuklar")
            Text(waiting > 0 ? "\(inRoom) konuk odada · \(waiting) bekliyor" : "\(inRoom) konuk odada")
                .foregroundStyle(waiting > 0 ? Theme.warn : Theme.text)
            Button("Konukları yönet", action: open).buttonStyle(.secondary)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .panel()
    }
}

struct HeaderBar: View {
    @ObservedObject var model: StudioModel
    @State private var showLayout = false

    var body: some View {
        HStack(spacing: 14) {
            TextField("Bölüm adı", text: $model.title)
                .textFieldStyle(.plain)
                .font(.system(size: 17, weight: .semibold))
                .disabled(model.isRecording)
                .frame(minWidth: 160)
            Spacer()
            Text(model.elapsed)
                .font(.system(size: 22, weight: .medium, design: .monospaced))
                .foregroundStyle(model.isRecording ? Theme.text : Theme.muted)
                .accessibilityLabel("Geçen süre \(model.elapsed)")
            Tally(model: model)
            if !model.isRecording {
                Button {
                    showLayout = true
                } label: {
                    Label("Stüdyo düzeni", systemImage: "rectangle.3.group")
                }
                .buttonStyle(.header)
                .help("Kişiler, kameralar ve genel plan")
                .sheet(isPresented: $showLayout) {
                    StudioLayoutView(model: model) { showLayout = false }
                }
            }
            if model.isRecording {
                Button {
                    model.addMarker()
                } label: {
                    Label("İşaret", systemImage: "bookmark.fill")
                }
                .buttonStyle(.header)
                .help("İşaret ekle (⌘M)")
                HoldToStopButton { model.stop() }
            } else if case .finished = model.phase {
                Button("Yeni kayıt") { model.newRecording() }
                    .buttonStyle(.header)
            } else {
                Button {
                    model.start(now: Date())
                } label: {
                    Label("Kaydı başlat", systemImage: "record.circle")
                }
                .buttonStyle(RecordButtonStyle())
                .disabled(model.channelCount == 0)
                .keyboardShortcut("r", modifiers: .command)
            }
        }
        .frame(height: ControlSize.header)
        .padding(.horizontal, 16)
        .padding(.top, 30)
        .padding(.bottom, 12)
        .background(Theme.panel)
    }
}

/// The broadcast tally light: red only while recording.
private struct Tally: View {
    @ObservedObject var model: StudioModel

    var body: some View {
        let channels = model.meters.count
        HStack(spacing: 6) {
            Circle()
                .fill(model.isRecording ? Theme.record : Theme.track)
                .frame(width: 10, height: 10)
            Text(model.isRecording ? "Kayıtta · \(channels) kanal" : "Kayıtta değil")
                .font(.system(size: 12, weight: .semibold))
        }
        .padding(.horizontal, 10)
        .frame(height: 24)
        .background(model.isRecording ? Theme.record.opacity(0.18) : Theme.control, in: Capsule())
        .foregroundStyle(model.isRecording ? Color(hex: 0xFF7275) : Theme.muted)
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
            .frame(width: 16, height: 16)
            Text(pressing ? "Bırakmayın…" : "Durdurmak için basılı tut")
                .font(.system(size: 13, weight: .bold))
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
