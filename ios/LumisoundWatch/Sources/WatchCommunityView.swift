import SwiftUI

/// Third watch page: the community Discord server -- name, live counts and a
/// QR code of the invite to scan with a phone (a watch can't open Discord).
/// Data and the QR grid come from the Rust core.
struct WatchCommunityView: View {
    @State private var info: CommunityInfo = communityInfo()
    private let qr = communityInviteQr()

    var body: some View {
        ScrollView {
            VStack(spacing: 8) {
                Text("OUR DISCORD").font(.system(size: 11, weight: .heavy)).foregroundStyle(Color(red: 0.55, green: 0.6, blue: 1))
                Text(info.name).font(.system(size: 15, weight: .bold)).multilineTextAlignment(.center).lineLimit(3)
                if !info.onlineLabel.isEmpty || !info.membersLabel.isEmpty {
                    Text([info.onlineLabel, info.membersLabel].filter { !$0.isEmpty }.joined(separator: " · "))
                        .font(.system(size: 12, weight: .semibold).monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                if let qr {
                    Canvas { context, size in
                        let n = CGFloat(qr.size)
                        guard n > 0 else { return }
                        let module = min(size.width, size.height) / (n + 4)
                        context.fill(Path(CGRect(origin: .zero, size: size)), with: .color(.white))
                        var path = Path()
                        for (i, dark) in qr.dark.enumerated() where dark {
                            let row = CGFloat(i / Int(qr.size)), col = CGFloat(i % Int(qr.size))
                            path.addRect(CGRect(x: (col + 2) * module, y: (row + 2) * module, width: module + 0.5, height: module + 0.5))
                        }
                        context.fill(path, with: .color(.black))
                    }
                    .frame(width: 120, height: 120)
                    .clipShape(RoundedRectangle(cornerRadius: 10))
                    .accessibilityLabel("QR code of the Discord invite")
                }
                Text("Scan with your phone to join").font(.system(size: 10)).foregroundStyle(.secondary)
            }
            .padding(.horizontal, 4)
        }
        .task { info = await communityRefresh() }
    }
}
