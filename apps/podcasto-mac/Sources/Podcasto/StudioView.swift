import AppKit
import AVFoundation
import PodcastoKit
import SwiftUI

struct StudioView: View {
    @ObservedObject var model: StudioModel
    @ObservedObject var room: RoomModel
    @ObservedObject var merge: MergeModel

    var body: some View {
        VStack(spacing: 0) {
            HeaderBar(model: model)
            Divider().overlay(.black)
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
                            if model.isRecording {
                                ForEach(Array(model.previewSessions.enumerated()), id: \.offset) { _, session in
                                    CameraPreview(session: session)
                                        .frame(height: 158)
                                        .background(.black)
                                        .clipShape(RoundedRectangle(cornerRadius: 8))
                                        .accessibilityLabel("Kamera önizlemesi")
                                }
                            }
                            GuestsPanel(room: room, studio: model)
                            HealthPanel(model: model)
                            MarkersPanel(model: model)
                        }
                        .frame(width: 280)
                    }
                }
                .padding(16)
            }
        }
        .background(Theme.window)
        .foregroundStyle(Theme.text)
        .preferredColorScheme(.dark)
        .task {
            if PodcastoApp.syntheticChannels == nil, AVCaptureDevice.authorizationStatus(for: .audio) == .notDetermined {
                // Ask before the first recording: while the system prompt is open the input
                // only delivers silence, which the recorder would report as a failure.
                _ = await AVCaptureDevice.requestAccess(for: .audio)
            }
            model.refreshDevices()
            model.scanInterrupted()
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            // A newly connected interface shows up when the user comes back to the app.
            if !model.isRecording { model.refreshDevices() }
        }
        .task(id: model.isRecording) {
            while model.isRecording, !Task.isCancelled {
                model.tick(now: Date())
                try? await Task.sleep(for: .milliseconds(50))
            }
        }
    }
}

private struct HeaderBar: View {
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
                .help("İşaret ekle (⌘M)")
                HoldToStopButton { model.stop() }
            } else if case .finished = model.phase {
                Button("Yeni kayıt") { model.newRecording() }
                    .buttonStyle(.borderedProminent)
                    .tint(Theme.control)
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
        .padding(.vertical, 5)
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
            .frame(width: 18, height: 18)
            Text(pressing ? "Bırakmayın…" : "Durdurmak için basılı tut")
                .font(.system(size: 13, weight: .bold))
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 7)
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

private struct MessageRow: View {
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
                Text("Neden: \(reason)").foregroundStyle(failed ? Theme.warn : Theme.muted)
            }
            if let manifestError = summary.manifestError {
                Text("session.json yazılamadı: \(manifestError). Ses dosyaları tam.").foregroundStyle(Theme.warn)
            }
            Button("Finder'da göster") { reveal(URL(fileURLWithPath: summary.dir)) }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .panel()
    }
}
