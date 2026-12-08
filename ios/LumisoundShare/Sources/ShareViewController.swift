import UIKit
import UniformTypeIdentifiers

/// "Share to Lumisound": hands a link from any app to Lumisound's Download
/// Center. Deliberately tiny and without the Rust core: it only drops the
/// shared text into the App Group (`ShareInbox/<time>-<id>.txt`); the app
/// reads it on its next launch or return, and the core decides what it is
/// (`share_inbox_drain` → song, playlist, album or any-site link).
final class ShareViewController: UIViewController {
    private let label = UILabel()

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = UIColor.black.withAlphaComponent(0.35)
        let card = UIView()
        card.backgroundColor = .secondarySystemBackground
        card.layer.cornerRadius = 18
        card.translatesAutoresizingMaskIntoConstraints = false
        label.text = "Adding to Lumisound…"
        label.font = .preferredFont(forTextStyle: .headline)
        label.textAlignment = .center
        label.numberOfLines = 0
        label.translatesAutoresizingMaskIntoConstraints = false
        card.addSubview(label)
        view.addSubview(card)
        NSLayoutConstraint.activate([
            card.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            card.centerYAnchor.constraint(equalTo: view.centerYAnchor),
            card.widthAnchor.constraint(equalToConstant: 280),
            label.topAnchor.constraint(equalTo: card.topAnchor, constant: 24),
            label.bottomAnchor.constraint(equalTo: card.bottomAnchor, constant: -24),
            label.leadingAnchor.constraint(equalTo: card.leadingAnchor, constant: 16),
            label.trailingAnchor.constraint(equalTo: card.trailingAnchor, constant: -16),
        ])
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        Task { await handOver() }
    }

    private func handOver() async {
        let text = await sharedText()
        let saved = text.map(save) ?? false
        label.text = saved ? "Added to Lumisound.\nIt downloads when you open the app." : "There's no link here Lumisound can download."
        try? await Task.sleep(nanoseconds: saved ? 1_100_000_000 : 1_800_000_000)
        extensionContext?.completeRequest(returningItems: nil)
    }

    /// The shared URL, or the shared text (which may contain one).
    private func sharedText() async -> String? {
        let providers = (extensionContext?.inputItems as? [NSExtensionItem] ?? []).flatMap { $0.attachments ?? [] }
        var parts: [String] = []
        for p in providers {
            if p.hasItemConformingToTypeIdentifier(UTType.url.identifier),
               let url = try? await p.loadItem(forTypeIdentifier: UTType.url.identifier) as? URL {
                parts.append(url.absoluteString)
            } else if p.hasItemConformingToTypeIdentifier(UTType.plainText.identifier),
                      let s = try? await p.loadItem(forTypeIdentifier: UTType.plainText.identifier) as? String {
                parts.append(s)
            }
        }
        let joined = parts.joined(separator: " ").trimmingCharacters(in: .whitespacesAndNewlines)
        return joined.isEmpty ? nil : String(joined.prefix(4000))
    }

    private func save(_ text: String) -> Bool {
        guard text.contains("http"),
              let group = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: AppGroup.id) else { return false }
        let dir = group.appendingPathComponent("ShareInbox", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let name = "\(Int(Date().timeIntervalSince1970 * 1000))-\(UUID().uuidString.prefix(8)).txt"
        return (try? Data(text.utf8).write(to: dir.appendingPathComponent(name), options: .atomic)) != nil
    }
}
