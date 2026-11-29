import SwiftUI

/// Apple TV's "Our Discord server" card: name, description, live counts and
/// a QR code of the invite (a TV can't open links). All data, including the
/// QR grid, comes from the Rust core; this only draws it.
struct TVCommunityCard: View {
    @State private var info: CommunityInfo = communityInfo()
    private let qr = communityInviteQr()
    private let blurple = Color(red: 88 / 255, green: 101 / 255, blue: 242 / 255)

    var body: some View {
        Button {} label: {
            HStack(alignment: .center, spacing: 34) {
                AsyncImage(url: info.iconUrl.flatMap(URL.init(string:))) { image in
                    image.resizable().scaledToFill()
                } placeholder: {
                    Text(info.initials).font(.system(size: 40, weight: .heavy)).foregroundStyle(.white)
                }
                .frame(width: 132, height: 132)
                .background(blurple)
                .clipShape(RoundedRectangle(cornerRadius: 34, style: .continuous))
                VStack(alignment: .leading, spacing: 10) {
                    Text("OUR DISCORD SERVER").font(TVType.eyebrow).tracking(3).foregroundStyle(blurple)
                    Text(info.name).font(TVType.hero).foregroundStyle(.white).lineLimit(2)
                    if !info.description.isEmpty {
                        Text(info.description).font(TVType.body).foregroundStyle(TVPalette.textSecondary).lineLimit(3).frame(maxWidth: 880, alignment: .leading)
                    }
                    HStack(spacing: 26) {
                        if !info.onlineLabel.isEmpty { Label(info.onlineLabel, systemImage: "circle.fill").foregroundStyle(.green) }
                        if !info.membersLabel.isEmpty { Label(info.membersLabel, systemImage: "person.2.fill").foregroundStyle(TVPalette.textSecondary) }
                    }
                    .font(TVType.meta)
                    Text("Scan with your phone to join").font(TVType.meta).foregroundStyle(TVPalette.textTertiary)
                }
                Spacer(minLength: 0)
                if let qr { QRGrid(qr: qr).frame(width: 210, height: 210) }
            }
            .padding(34)
            .background(LinearGradient(colors: [blurple.opacity(0.32), TVPalette.surface], startPoint: .leading, endPoint: .trailing),
                        in: RoundedRectangle(cornerRadius: TVMetrics.panelCorner, style: .continuous))
        }
        .buttonStyle(.card)
        .task { info = await communityRefresh() }
        .accessibilityLabel("\(info.name). \(info.onlineLabel). Scan the code with your phone to join the Discord server.")
    }
}

/// The core's QR module grid on a white tile, drawn once.
private struct QRGrid: View {
    let qr: CommunityQr

    var body: some View {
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
        .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
        .accessibilityHidden(true)
    }
}
