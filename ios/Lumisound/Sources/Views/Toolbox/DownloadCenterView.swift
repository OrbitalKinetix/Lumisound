import SwiftUI

/// Download Center: everything downloading or waiting, grouped by album /
/// playlist, with pause, retry, reorder and the download schedule.
struct DownloadCenterView: View {
    @ObservedObject private var runner = DownloadCenterRunner.shared
    @State private var settings = dlSettings()
    @State private var link = ""

    private var active: [DlJob] { runner.jobs.filter { $0.state == .running || $0.state == .queued || $0.state == .paused } }
    private var failed: [DlJob] { runner.jobs.filter { $0.state == .failed } }
    private var done: [DlJob] { runner.jobs.filter { $0.state == .done }.suffix(30).reversed() }

    var body: some View {
        LKPage(title: "Download Center", icon: "arrow.down.circle", tint: .blue) {
            LKGrid(columns: 3) {
                LKStat(value: "\(runner.summary.running)", label: "Downloading", icon: "arrow.down", tint: .blue)
                LKStat(value: "\(runner.summary.queued + runner.summary.waiting)", label: "Waiting", icon: "hourglass", tint: .orange)
                LKStat(value: "\(runner.summary.doneToday)", label: "Done today", icon: "checkmark", tint: .green)
            }
            LKCard(title: "Download a link", footer: "YouTube, YouTube Music, SoundCloud, Bandcamp and most other music sites. Playlists download every song. You can also share a link to Lumisound from any app.") {
                HStack {
                    LKField(placeholder: "Paste a link", text: $link)
                    Button("Add") { addLink() }.disabled(link.trimmingCharacters(in: .whitespaces).isEmpty)
                }
            }
            if !active.isEmpty {
                LKCard(title: "In progress") {
                    ForEach(active, id: \.id) { job in
                        JobRow(job: job)
                            .contextMenu {
                                if job.state == .paused {
                                    Button("Resume", systemImage: "play") { dlResume(id: job.id); runner.pump() }
                                } else if job.state == .queued {
                                    Button("Pause", systemImage: "pause") { dlPause(id: job.id); runner.refresh() }
                                    Button("Download next", systemImage: "arrow.up.to.line") { dlMove(id: job.id, index: 0); runner.refresh() }
                                }
                                Button("Cancel", systemImage: "xmark", role: .destructive) { dlCancel(id: job.id); runner.refresh() }
                            }
                    }
                }
                LKPrimaryButton(title: settings.paused ? "Resume all" : "Pause all", icon: settings.paused ? "play.fill" : "pause.fill", prominent: false) {
                    settings.paused.toggle()
                    dlSetPaused(paused: settings.paused)
                    runner.pump()
                }
            }
            if !failed.isEmpty {
                LKCard(title: "Didn't download (\(failed.count))") {
                    ForEach(failed.prefix(50), id: \.id) { JobRow(job: $0) }
                }
                HStack {
                    LKPrimaryButton(title: "Retry all", icon: "arrow.clockwise", prominent: false) { _ = dlRetryFailed(); runner.pump() }
                    LKPrimaryButton(title: "Clear", icon: "trash", prominent: false) { dlClearFinished(failedToo: true); runner.refresh() }
                }
            }
            LKCard(title: "When to download") {
                LKSegmented(options: [(DlSchedule.anytime, "Any time"), (.wifiAndCharging, "Wi-Fi + charging"), (.overnight, "Overnight")], selection: $settings.schedule)
                LKDivider()
                LKControlRow(icon: "square.stack.3d.down.right", tint: .blue, title: "At the same time", value: "\(settings.parallel)") {
                    Stepper("", value: $settings.parallel, in: 1...4).labelsHidden()
                }
                LKDivider()
                LKControlRow(icon: "antenna.radiowaves.left.and.right", tint: .green, title: "Biggest song on cellular", value: settings.cellularCapMb == 0 ? "No limit" : "\(settings.cellularCapMb) MB") {
                    Stepper("", value: $settings.cellularCapMb, in: 0...100, step: 5).labelsHidden()
                }
                LKDivider()
                LKControlRow(icon: "rectangle.stack", tint: .purple, title: "Big batches wait for the schedule", value: "\(settings.batchThreshold)+ songs") {
                    Stepper("", value: $settings.batchThreshold, in: 5...500, step: 5).labelsHidden()
                }
            }
            LKNote("A single song always downloads straight away. Albums, playlists and artists follow the schedule.", inset: 0)
            if !done.isEmpty {
                LKCard(title: "Recently downloaded") {
                    ForEach(done, id: \.id) { JobRow(job: $0) }
                }
            }
        }
        .onAppear { runner.refresh() }
        .onChange(of: settings) { _, s in dlSettingsSet(s: s); runner.pump() }
        .task {
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 2_000_000_000)
                runner.refresh()
            }
        }
    }

    private func addLink() {
        let text = link.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let l = linkClassify(text: text) else {
            ToastCenter.shared.show("That doesn't look like a link", category: .warning)
            return
        }
        link = ""
        if l.kind == .playlist {
            Task {
                let tracks = await StreamingService.shared?.fetchPlaylistTracks(url: l.url, existingSongs: LibraryManager.shared?.allSongs ?? []) ?? []
                let n = runner.enqueue(tracks.map {
                    DlRequest(kind: .link, title: $0.title, artist: $0.artist, thumbnailUrl: $0.thumbnailURL, source: $0.source,
                              sourceId: $0.source == "youtube" ? $0.id : $0.youtubeURL, duration: $0.duration, playlistId: nil, group: l.title ?? "Playlist")
                })
                ToastCenter.shared.show(n == 0 ? "Nothing new in that playlist" : "Downloading \(n) songs", category: .download)
            }
        } else {
            let n = runner.enqueue([DlRequest(kind: .link, title: l.title ?? l.url, artist: "", thumbnailUrl: nil, source: l.source,
                                              sourceId: l.sourceId, duration: 0, playlistId: nil, group: nil)])
            ToastCenter.shared.show(n == 0 ? "Already downloading" : "Downloading", category: .download)
        }
    }
}

private struct JobRow: View {
    let job: DlJob

    var body: some View {
        HStack(spacing: 12) {
            AsyncImage(url: job.thumbnailUrl.flatMap(URL.init(string:))) { img in img.resizable().scaledToFill() } placeholder: {
                Color.secondary.opacity(0.15).overlay(Image(systemName: "music.note").foregroundStyle(.secondary))
            }
            .frame(width: 40, height: 40)
            .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
            VStack(alignment: .leading, spacing: 2) {
                Text(job.title).font(.subheadline).lineLimit(1)
                Text(detail).font(.caption).foregroundStyle(job.state == .failed ? .orange : .secondary).lineLimit(1)
                if job.state == .running {
                    ProgressView(value: job.progress).tint(.blue)
                }
            }
            Spacer(minLength: 0)
            Image(systemName: icon).foregroundStyle(.secondary)
        }
        .padding(.vertical, 4)
    }

    private var detail: String {
        switch job.state {
        case .failed: return job.note ?? "Failed"
        case .queued: return [job.artist, job.group].compactMap { $0?.isEmpty == false ? $0 : nil }.joined(separator: " · ").ifEmpty(job.note ?? "Waiting")
        default: return job.note ?? job.artist
        }
    }

    private var icon: String {
        switch job.state {
        case .running: return "arrow.down"
        case .queued: return "hourglass"
        case .paused: return "pause"
        case .done: return "checkmark"
        case .failed: return "exclamationmark.triangle"
        case .cancelled: return "xmark"
        }
    }
}

private extension String {
    func ifEmpty(_ other: String) -> String { isEmpty ? other : self }
}
