import SwiftUI

/// The moving layer over a static 2×2 collage bitmap (`FolderMosaicService`
/// `.collage`): each quadrant is a `PanningArtwork`, so non-square art
/// slides again in hub tiles, genre and playlist grids (2026-12-18).
///
/// Cheap by construction: the bitmap underneath stays the placeholder and
/// the shadow source (nothing is derived from moving content); quadrants
/// are plain rectangles clipped once by the tile's corner; every slide
/// holds a slot from the core's per-iPhone budget (devprofile.rs), so a
/// screen of tiles never runs more slides than this phone can afford.
/// Thumbnails come from ArtworkService's memory cache; until all are there
/// the bitmap shows on its own.
struct SlidingCollage: View {
    let songs: [Song]
    let size: CGFloat
    var cornerRadius: CGFloat = 12

    @Environment(\.displayScale) private var displayScale
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var art: [UIImage] = []

    private var quads: [Song] { Array(songs.prefix(4)) }

    var body: some View {
        Group {
            if !reduceMotion, !art.isEmpty {
                let n = art.count
                if n == 1 {
                    PanningArtwork(image: art[0]).frame(width: size, height: size)
                } else {
                    let half = size / 2
                    VStack(spacing: 0) {
                        HStack(spacing: 0) {
                            cell(0, half)
                            cell(1, half)
                        }
                        HStack(spacing: 0) {
                            cell(2, half)
                            cell(3, half)
                        }
                    }
                }
            }
        }
        .frame(width: size, height: size)
        .clipShape(RoundedRectangle(cornerRadius: cornerRadius, style: .continuous))
        .allowsHitTesting(false)
        .task(id: quads.map(\.id)) {
            guard !reduceMotion, size >= 1, !quads.isEmpty else { return }
            let px = quads.count > 1 ? size * displayScale / 2 : size * displayScale
            // Song rows come first: the bitmap is already showing, so the
            // slide only loads for a tile that stays on screen a moment, and
            // from the memory cache when it can (each decode otherwise waits
            // in the same queue as the rows' thumbnails; v2.0.0.90 stutter).
            let cached = quads.compactMap { ArtworkService.shared.thumbnail(for: $0, pixelSize: px) }
            if cached.count == quads.count { art = cached; return }
            try? await Task.sleep(for: .milliseconds(500))
            var loaded: [UIImage] = []
            for s in quads {
                if Task.isCancelled { return }
                if let img = await ArtworkService.shared.loadThumbnail(for: s, pixelSize: px) { loaded.append(img) }
            }
            // Same layout as the bitmap: only slide when every quadrant is ready.
            guard !Task.isCancelled, loaded.count == quads.count else { return }
            art = loaded
        }
    }

    @ViewBuilder
    private func cell(_ i: Int, _ side: CGFloat) -> some View {
        if i < art.count {
            PanningArtwork(image: art[i]).frame(width: side, height: side)
        } else {
            // 3 songs: the bitmap's empty quadrant shows through.
            Color.clear.frame(width: side, height: side)
        }
    }
}
