import SwiftUI

/// Settings > Discord on your computer: download the desktop Rich Presence
/// companion (Windows / Linux zip) and get the one-time code that signs it
/// in. Downloads, the code and its countdown text come from the Rust core
/// (`rpc_downloads`, `rpc_setup_code`, `rpc_code_countdown`); this is only
/// the view.
struct DiscordDesktopView: View {
    @EnvironmentObject var account: AccountService
    @Environment(\.openURL) private var openURL
    @State private var downloads: RpcDownloads?
    @State private var loadError: String?
    @State private var code: RpcSetupCode?
    @State private var codeIssued = Date()
    @State private var codeError: String?
    @State private var busy = false

    var body: some View {
        VStack(spacing: 18) {
            LKCard(title: "1 · Download for your computer", footer: downloads.map { $0.available ? "Version \($0.version). The zip has the program and a short README." : "No download is published yet." }) {
                if let d = downloads {
                    downloadRow("Windows", icon: "pc", url: d.windowsUrl)
                    LKDivider()
                    downloadRow("Linux", icon: "terminal", url: d.linuxUrl)
                    LKDivider()
                    downloadRow("macOS", icon: "laptopcomputer", url: d.macosUrl)
                } else if let e = loadError {
                    Text(e).font(.footnote).foregroundStyle(AppTheme.error)
                    Button("Try again") { Task { await load() } }
                } else {
                    ProgressView().frame(maxWidth: .infinity)
                }
            }
            LKCard(title: "2 · Open it on the computer", footer: "Windows: extract the zip and double-click lumisound-discord-rpc.exe (if Windows warns, More info > Run anyway). Linux: run ./lumisound-discord-rpc setup in a terminal.") {
                Text("It asks for a setup code, installs itself and starts with your computer from then on. Keep the Discord desktop app open.")
                    .font(.subheadline)
                    .foregroundStyle(AppTheme.textSecondary)
            }
            LKCard(title: "3 · Type this code into it", footer: "Single use. Getting a new code cancels the old one.") {
                if !account.isLoggedIn {
                    Text("Sign in to Lumisound first; the code links the computer to your account.")
                        .font(.subheadline).foregroundStyle(AppTheme.textSecondary)
                } else if let c = code {
                    TimelineView(.periodic(from: .now, by: 1)) { ctx in
                        let left = Int64(c.expiresIn) - Int64(ctx.date.timeIntervalSince(codeIssued))
                        VStack(spacing: 10) {
                            Text(c.code)
                                .font(.system(size: 38, weight: .bold, design: .monospaced))
                                .foregroundStyle(left > 0 ? AppTheme.textPrimary : AppTheme.textSecondary)
                                .textSelection(.enabled)
                                .frame(maxWidth: .infinity)
                                .accessibilityLabel("Setup code \(c.code.map { String($0) }.joined(separator: " "))")
                            Text(rpcCodeCountdown(secondsLeft: left))
                                .font(.caption).foregroundStyle(AppTheme.textSecondary)
                            Button(left > 0 ? "Get a new code" : "Get a setup code") { Task { await newCode() } }
                                .disabled(busy)
                        }
                    }
                } else {
                    Button {
                        Task { await newCode() }
                    } label: {
                        Label(busy ? "Getting a code…" : "Get a setup code", systemImage: "key.fill")
                            .frame(maxWidth: .infinity)
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled(busy)
                }
                if let e = codeError {
                    Text(e).font(.footnote).foregroundStyle(AppTheme.error)
                }
            }
        }
        .task { await load() }
    }

    @ViewBuilder
    private func downloadRow(_ os: String, icon: String, url: String?) -> some View {
        if let s = url, let u = URL(string: s) {
            HStack {
                Button { openURL(u) } label: {
                    LKRow(icon: icon, tint: Color(red: 0.35, green: 0.40, blue: 0.95), title: os, subtitle: "Download the zip", chevron: false)
                }
                .buttonStyle(.plain)
                ShareLink(item: u) { Image(systemName: "square.and.arrow.up") }
                    .accessibilityLabel("Send the \(os) download link to your computer")
            }
        } else {
            LKRow(icon: icon, tint: .gray, title: os, subtitle: "Not available yet", chevron: false)
        }
    }

    private func load() async {
        loadError = nil
        do {
            downloads = try await rpcDownloads(client: account.coreClient())
        } catch {
            loadError = "Couldn't load the downloads: \(error.localizedDescription)"
        }
    }

    private func newCode() async {
        busy = true
        codeError = nil
        defer { busy = false }
        do {
            code = try await rpcSetupCode(client: account.coreClient())
            codeIssued = Date()
        } catch {
            codeError = "Couldn't get a code: \(error.localizedDescription)"
        }
    }
}
