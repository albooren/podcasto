import AppKit
import AVFoundation
import PodcastoKit
import SwiftUI

/// The main window: sidebar, the recording header and the chosen page. The recorder, the
/// room and the guest session are polled by `AppDelegate`, so they run on every page.
struct MainView: View {
    @ObservedObject var model: StudioModel
    @ObservedObject var room: RoomModel
    @ObservedObject var join: JoinModel
    @ObservedObject var merge: MergeModel
    @ObservedObject var nav: NavigationModel
    @ObservedObject var recordings: RecordingsModel

    var body: some View {
        HStack(spacing: 0) {
            Sidebar(nav: nav, room: room, join: join, recordings: recordings)
            VStack(spacing: 0) {
                HeaderBar(model: model, room: room, join: join)
                Divider().overlay(.black)
                page.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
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
            refreshRecordings()
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            // A newly connected interface shows up when the user comes back to the app.
            if !model.isRecording { model.refreshDevices() }
            refreshRecordings()
            updatePreview()
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didResignActiveNotification)) { _ in
            updatePreview()
        }
        // The camera preview runs only while the studio page is in front.
        .onAppear(perform: updatePreview)
        .onDisappear { model.setPreviewShown(false) }
        .onChange(of: nav.page) { _, _ in updatePreview() }
        .onChange(of: join.holdsCamera) { _, _ in updatePreview() }
        .onChange(of: UpdatePolicy.isGuestSession(join.phase), initial: true) { _, guest in
            model.guestSessionActive = guest
        }
        .onChange(of: model.isRecording, initial: true) { _, recording in
            join.hostTakeActive = recording
            refreshRecordings()
        }
        .onChange(of: model.interrupted) { _, _ in refreshRecordings() }
        .onChange(of: model.sessionsRoot) { _, _ in refreshRecordings() }
        .onChange(of: join.recordingElapsed == nil) { _, _ in refreshRecordings() }
        .alert("Kayıtların henüz host'a ulaşmadı", isPresented: $join.confirmLeave) {
            Button("Kal", role: .cancel) {}
            Button("Yine de ayrıl", role: .destructive) { join.leave(force: true) }
        } message: {
            Text(join.leaveWarning)
        }
        .alert("Görüntü kaydı kapandı", isPresented: Binding(get: { join.askVideoDecision }, set: { _ in })) {
            Button("Sakla") { Task { await join.resolveVideo(delete: false) } }
            Button("Sil", role: .destructive) { Task { await join.resolveVideo(delete: true) } }
        } message: {
            Text("Bu bölümde o ana kadar kaydedilen görüntün ne olsun? Saklarsan host'a gönderilir; silersen bu Mac'ten silinir ve gönderilmez. Sesin her durumda kaydediliyor.")
        }
    }

    @ViewBuilder private var page: some View {
        switch nav.page {
        case .studio:
            StudioPage(model: model, room: room, merge: merge, nav: nav, guestHoldsCamera: join.holdsCamera)
        case .invite:
            PageScroll(title: "Konuk davet et",
                       detail: "Uzaktaki konuklar bağlantıyla Podcasto'dan katılır. Her biri kendi Mac'inde kaydeder; dosyalar kayıttan sonra buraya gelir.") {
                GuestsPanel(room: room, studio: model).frame(maxWidth: 640)
            }
        case .join:
            PageScroll(title: "Davete katıl", detail: nil) {
                JoinView(join: join, studio: model)
            }
        case .recordings:
            RecordingsPage(model: model, room: room, merge: merge, recordings: recordings,
                           refresh: refreshRecordings)
        }
    }

    private func updatePreview() {
        // Not while a guest session has the camera open: one camera, one owner.
        model.setPreviewShown(nav.page == .studio && NSApp.isActive && !join.holdsCamera)
    }

    private func refreshRecordings() {
        // The host's take and the guest's take in a call are both still being written.
        let host = model.isRecording ? model.sessionDir : nil
        let guest = join.recordingElapsed != nil ? join.recordingDir : nil
        recordings.refresh(root: model.sessionsRoot, recording: [host, guest].compactMap { $0 })
    }
}

/// A page with a title, an optional line under it, and scrolling content.
struct PageScroll<Content: View>: View {
    let title: String
    let detail: String?
    @ViewBuilder let content: Content

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                VStack(alignment: .leading, spacing: 6) {
                    Text(title).font(.system(size: 22, weight: .semibold))
                    if let detail {
                        Text(detail).foregroundStyle(Theme.muted).fixedSize(horizontal: false, vertical: true)
                    }
                }
                content
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 28)
            .padding(.vertical, 22)
        }
    }
}

private struct Sidebar: View {
    @ObservedObject var nav: NavigationModel
    @ObservedObject var room: RoomModel
    @ObservedObject var join: JoinModel
    @ObservedObject var recordings: RecordingsModel

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            ForEach(SidebarPage.allCases) { page in
                item(page)
            }
            Spacer()
            SettingsLink {
                Label("Ayarlar", systemImage: "gearshape")
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 10)
                    .frame(height: 30)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .foregroundStyle(Theme.muted)
            Text("Sürüm \(UpdateController.currentVersion)")
                .font(.system(size: 11))
                .foregroundStyle(Theme.muted)
                .padding(.horizontal, 10)
                .padding(.top, 4)
        }
        .padding(.horizontal, 10)
        .padding(.top, 44)
        .padding(.bottom, 14)
        .frame(width: 200)
        .frame(maxHeight: .infinity)
        .background(Color(hex: 0x161719))
        .overlay(alignment: .trailing) { Rectangle().fill(.black).frame(width: 1) }
    }

    private func item(_ page: SidebarPage) -> some View {
        let selected = nav.page == page
        return Button {
            nav.page = page
        } label: {
            HStack(spacing: 10) {
                Image(systemName: icon(page)).frame(width: 18)
                Text(page.title)
                Spacer()
                badge(page)
            }
            .padding(.horizontal, 10)
            .frame(height: 32)
            .background(selected ? Theme.control : .clear, in: RoundedRectangle(cornerRadius: 7))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .foregroundStyle(selected ? Theme.text : Color(hex: 0xC9CACE))
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private func icon(_ page: SidebarPage) -> String {
        switch page {
        case .studio: "record.circle"
        case .invite: "person.2"
        case .join: "arrow.up.right.square"
        case .recordings: "folder"
        }
    }

    @ViewBuilder private func badge(_ page: SidebarPage) -> some View {
        switch page {
        case .invite:
            let waiting = room.guests.filter { $0.badge == .waiting }.count
            if waiting > 0 {
                count(waiting, color: Theme.warn).accessibilityLabel("\(waiting) konuk bekliyor")
            } else if room.isOpen {
                dot(Theme.ok).accessibilityLabel("Oda açık")
            }
        case .join:
            if UpdatePolicy.isGuestSession(join.phase) {
                dot(join.recordingElapsed == nil ? Theme.live : Theme.record).accessibilityLabel("Oturumdasın")
            }
        case .recordings:
            if recordings.attentionCount > 0 {
                count(recordings.attentionCount, color: Theme.warn)
                    .accessibilityLabel("\(recordings.attentionCount) kayıt yarım kaldı")
            }
        case .studio:
            EmptyView()
        }
    }

    private func count(_ n: Int, color: Color) -> some View {
        Text("\(n)")
            .font(.system(size: 11, weight: .semibold))
            .foregroundStyle(.black)
            .padding(.horizontal, 7)
            .padding(.vertical, 1)
            .background(color, in: Capsule())
    }

    private func dot(_ color: Color) -> some View {
        Circle().fill(color).frame(width: 8, height: 8)
    }
}
