import PodcastoKit
import SwiftUI

/// "Kayıtlar": every take in the recordings folder, with the next step for each one.
struct RecordingsPage: View {
    @ObservedObject var model: StudioModel
    @ObservedObject var room: RoomModel
    @ObservedObject var merge: MergeModel
    @ObservedObject var recordings: RecordingsModel
    let refresh: () -> Void
    /// The take whose merge panel is open.
    @State private var merging: RecordingRow.ID?

    private static let dateFormat: DateFormatter = {
        let f = DateFormatter()
        f.locale = Locale(identifier: "tr_TR")
        f.dateFormat = "d MMM yyyy HH:mm"
        return f
    }()

    var body: some View {
        PageScroll(title: "Kayıtlar", detail: nil) {
            HStack(spacing: 8) {
                Text(model.sessionsRoot.path).foregroundStyle(Theme.muted).lineLimit(1).truncationMode(.middle)
                Button("Klasörü göster") { reveal(model.sessionsRoot) }.buttonStyle(.borderless)
                Button {
                    refresh()
                } label: {
                    Image(systemName: "arrow.clockwise")
                }
                .buttonStyle(.borderless)
                .help("Yeniden tara")
            }
            if let message = recordings.errorMessage {
                Text(message).foregroundStyle(Theme.warn)
            }
            if let message = model.errorMessage {
                MessageRow(text: message, color: Theme.warn, systemImage: "exclamationmark.triangle.fill") {
                    model.errorMessage = nil
                }
            }
            if let notice = model.notice {
                MessageRow(text: notice, color: Theme.ok, systemImage: "checkmark.circle.fill", dismiss: nil)
            }
            if recordings.rows.isEmpty, recordings.errorMessage == nil {
                Text("Bu klasörde henüz kayıt yok.").foregroundStyle(Theme.muted)
            } else {
                VStack(spacing: 0) {
                    ForEach(recordings.rows) { row in
                        rowView(row)
                        if row.id != recordings.rows.last?.id { Divider().overlay(.white.opacity(0.06)) }
                    }
                }
                .panel()
            }
            if let id = merging, let row = recordings.rows.first(where: { $0.id == id }) {
                MergePanel(merge: merge, dir: row.dir,
                           pendingNames: row.dir.standardizedFileURL == model.sessionDir?.standardizedFileURL
                               ? room.pendingTransferNames : [])
                    .onChange(of: merge.isRunning) { _, running in if !running { refresh() } }
            }
        }
        .onAppear(perform: refresh)
    }

    private func rowView(_ row: RecordingRow) -> some View {
        HStack(spacing: 14) {
            VStack(alignment: .leading, spacing: 2) {
                Text(row.info.title.isEmpty ? row.dir.lastPathComponent : row.info.title)
                    .font(.system(size: 13, weight: .semibold))
                Text("\(Self.dateFormat.string(from: row.started)) · \(row.duration)")
                    .font(.system(size: 12)).foregroundStyle(Theme.muted)
            }
            Spacer()
            Text(row.status.title).foregroundStyle(color(row.status)).frame(width: 120, alignment: .leading)
            actions(row).frame(width: 190, alignment: .trailing)
        }
        .padding(.vertical, 8)
    }

    @ViewBuilder private func actions(_ row: RecordingRow) -> some View {
        HStack(spacing: 6) {
            switch row.status {
            case .interrupted:
                Button("Onar") {
                    model.repair(row.info)
                    refresh()
                }
                .disabled(model.isRecording)
                .buttonStyle(.secondary)
            case .finished:
                Button("Birleştir") { merging = row.id }.disabled(model.isRecording).buttonStyle(.secondary)
            case .merged:
                Button("Yeniden birleştir") { merging = row.id }.disabled(model.isRecording).buttonStyle(.secondary)
            case .recordingNow, .failed:
                EmptyView()
            }
            Button {
                reveal(row.dir)
            } label: {
                Image(systemName: "folder")
            }
            .buttonStyle(.secondary)
            .help("Finder'da göster")
            .accessibilityLabel("Finder'da göster")
        }
        .help(model.isRecording ? "Kayıt sürerken onarma ve birleştirme kapalı." : "")
    }

    private func color(_ status: RecordingRow.Status) -> Color {
        switch status {
        case .recordingNow: Theme.record
        case .interrupted, .failed: Theme.warn
        case .finished: Theme.ok
        case .merged: Theme.muted
        }
    }
}
