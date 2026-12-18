import SwiftUI
import UIKit

/// Shows a whole piece of artwork in a frame of any shape: the image fills
/// the frame, and whatever doesn't fit (the sides of a 16:9 video thumbnail
/// in a square card, the top and bottom of a tall poster) is revealed by a
/// slow, eased slide back and forth across it. Square art in a square frame
/// sits still.
///
/// The slide is a Core Animation animation on the image layer, so it runs in
/// the render server: a screen full of panning thumbnails costs the app no
/// per-frame work (a SwiftUI animation would redraw every visible cell at
/// 60-120 Hz and heat the phone). Off when Reduce Motion is on: centered.
///
/// Budget (2026-12-18, slides back everywhere incl. list rows): every slide
/// holds a slot from the Rust core (`panAcquire`, devprofile.rs), sized per
/// iPhone and shrunk live by heat, Low Power Mode, battery and memory. A
/// cover without a slot sits still and centered until one frees up. Slides
/// ask for 30–60 fps (`preferredFrameRateRange`): they move under a point a
/// frame, so ProMotion never renders them at 120 Hz. The phase comes from
/// the media clock, so a re-layout carries on where the slide was.
struct PanningArtwork: UIViewRepresentable {
    let image: UIImage
    /// False: the art sits still, centered (small list-row covers).
    var pans: Bool = true

    func makeUIView(context: Context) -> PanningImageView {
        let v = PanningImageView()
        v.pans = pans
        v.image = image
        return v
    }

    func updateUIView(_ view: PanningImageView, context: Context) {
        view.pans = pans
        if view.image !== image { view.image = image } else { view.ensurePanning() }
    }

    func sizeThatFits(_ proposal: ProposedViewSize, uiView: PanningImageView, context: Context) -> CGSize? {
        // Take exactly the frame SwiftUI offers (the caller sets it).
        CGSize(width: proposal.width ?? 0, height: proposal.height ?? 0)
    }
}

final class PanningImageView: UIView {
    private let imageLayer = CALayer()
    private static let panKey = "lumisound.pan"
    private var laidOutFor: (CGSize, ObjectIdentifier)?
    /// The last layout added a pan (the art overflows the frame).
    private var panExpected = false
    /// Set by `PanningArtwork`; turning it off stops and centers the art.
    var pans = true {
        didSet { if pans != oldValue { restart() } }
    }
    /// Holds one of the core's slide slots.
    private var holdsSlot = false
    /// Asked for a slot and was turned away: retries when one frees up.
    private var waitingForSlot = false

    var image: UIImage? {
        didSet {
            imageLayer.contents = image?.cgImage
            imageLayer.contentsScale = image?.scale ?? 1
            laidOutFor = nil
            setNeedsLayout()
        }
    }

    override init(frame: CGRect) {
        super.init(frame: frame)
        clipsToBounds = true
        isUserInteractionEnabled = false
        imageLayer.contentsGravity = .resize
        imageLayer.minificationFilter = .trilinear
        layer.addSublayer(imageLayer)
        let nc = NotificationCenter.default
        nc.addObserver(self, selector: #selector(restart), name: UIApplication.didBecomeActiveNotification, object: nil)
        nc.addObserver(self, selector: #selector(restart), name: UIApplication.willEnterForegroundNotification, object: nil)
        nc.addObserver(self, selector: #selector(restart), name: UIAccessibility.reduceMotionStatusDidChangeNotification, object: nil)
        nc.addObserver(self, selector: #selector(budgetChanged), name: PanSlots.changed, object: nil)
        PanSlots.start()
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    deinit {
        if holdsSlot, panRelease() { PanSlots.announceFreeSlot() }
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window != nil {
            restart()
        } else {
            imageLayer.removeAnimation(forKey: Self.panKey)
            releaseSlot()
            waitingForSlot = false
        }
    }

    private func releaseSlot() {
        guard holdsSlot else { return }
        holdsSlot = false
        if panRelease() { PanSlots.announceFreeSlot() }
    }

    /// Heat / Low Power / battery / memory moved the budget, or a slot freed.
    @objc private func budgetChanged() {
        guard window != nil else { return }
        if holdsSlot, panOverBudget() {
            // Give the slot back and sit still, centered.
            imageLayer.removeAnimation(forKey: Self.panKey)
            imageLayer.position = CGPoint(x: bounds.midX, y: bounds.midY)
            releaseSlot()
            panExpected = false
            waitingForSlot = true
        } else if waitingForSlot {
            restart()
        }
    }

    override func layoutSublayers(of layer: CALayer) {
        super.layoutSublayers(of: layer)
        if layer === self.layer { ensurePanning() }
    }

    @objc private func restart() {
        laidOutFor = nil
        setNeedsLayout()
    }

    /// The slide stopped under random conditions: layout only re-added the
    /// pan when the size or image changed, so anything that removed the
    /// layer animation with both unchanged (the app suspending, a list
    /// re-rendering the cell, an interrupted transaction) left the cover
    /// frozen until it scrolled off screen. Called on every SwiftUI update
    /// of the cell: puts a missing pan back.
    func ensurePanning() {
        guard window != nil, wantsPan, panExpected || waitingForSlot, laidOutFor != nil, imageLayer.animation(forKey: Self.panKey) == nil else { return }
        restart()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard let image, bounds.width > 0, bounds.height > 0, image.size.width > 0, image.size.height > 0 else { return }
        let key = (bounds.size, ObjectIdentifier(image))
        if let done = laidOutFor, done.0 == key.0, done.1 == key.1, imageLayer.animation(forKey: Self.panKey) != nil || !wantsPan {
            return
        }
        laidOutFor = key
        panExpected = false

        // Fill: scale so the image covers the frame on both axes.
        let b = bounds.size
        let aspect = image.size.width / image.size.height
        let fill: CGSize = aspect > b.width / b.height
            ? CGSize(width: b.height * aspect, height: b.height)
            : CGSize(width: b.width, height: b.width / aspect)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        imageLayer.removeAnimation(forKey: Self.panKey)
        imageLayer.bounds = CGRect(origin: .zero, size: fill)
        imageLayer.position = CGPoint(x: b.width / 2, y: b.height / 2)
        CATransaction.commit()

        let overflowX = fill.width - b.width
        let overflowY = fill.height - b.height
        let horizontal = overflowX >= overflowY
        let travel = max(overflowX, overflowY)
        let frameExtent = horizontal ? b.width : b.height
        // Under 4 points there's nothing worth revealing (the core says no).
        guard wantsPan, window != nil else { releaseSlot(); waitingForSlot = false; return }
        // Same visual pace at every size: cross ~6% of the frame per second,
        // never faster than a 5 s sweep (the core's `legSecs`).
        let grant = panAcquireOrKeep(travel: travel, extent: frameExtent)
        guard grant.granted else { return }

        let center = horizontal ? b.width / 2 : b.height / 2
        let anim = CABasicAnimation(keyPath: horizontal ? "position.x" : "position.y")
        anim.fromValue = center + travel / 2
        anim.toValue = center - travel / 2
        anim.duration = grant.legSecs
        anim.autoreverses = true
        anim.repeatCount = .infinity
        anim.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
        anim.isRemovedOnCompletion = false
        anim.preferredFrameRateRange = CAFrameRateRange(minimum: Float(grant.fpsMin), maximum: Float(grant.fpsMax), preferred: Float(grant.fpsMax))
        // Phase from the media clock plus a per-image seed: covers in a grid
        // don't slide in lockstep, and a restart continues where it was.
        let period = anim.duration * 2
        let seed = Double(UInt(bitPattern: ObjectIdentifier(image).hashValue) % 10_000) / 10_000 * period
        anim.timeOffset = (CACurrentMediaTime() + seed).truncatingRemainder(dividingBy: period)
        imageLayer.add(anim, forKey: Self.panKey)
        panExpected = true
    }

    /// Keeps the slot this view already holds (a resize or new image), or
    /// asks the core for one.
    private func panAcquireOrKeep(travel: CGFloat, extent: CGFloat) -> PanGrant {
        if holdsSlot {
            if travel < 4 { releaseSlot(); return PanGrant(granted: false, fpsMin: 30, fpsMax: 60, legSecs: 5) }
            var g = panAcquire(travelPt: 0, extentPt: Double(extent))
            g.granted = true
            g.legSecs = max(5, Double(travel / (extent * 0.06)))
            return g
        }
        let g = panAcquire(travelPt: Double(travel), extentPt: Double(extent))
        holdsSlot = g.granted
        waitingForSlot = !g.granted && travel >= 4
        return g
    }

    private var wantsPan: Bool { pans && !UIAccessibility.isReduceMotionEnabled }
}

/// Shared by every `PanningImageView`: turns system signals into one
/// "budget changed" notification (coalesced to the next run-loop turn).
@MainActor
enum PanSlots {
    nonisolated static let changed = Notification.Name("lumisound.panBudgetChanged")
    private static var started = false
    private static var pending = false

    static func start() {
        guard !started else { return }
        started = true
        let nc = NotificationCenter.default
        nc.addObserver(forName: UIApplication.didReceiveMemoryWarningNotification, object: nil, queue: .main) { _ in
            deviceNoteMemoryWarning()
            MainActor.assumeIsolated { PanSlots.post() }
        }
        for name in [ProcessInfo.thermalStateDidChangeNotification, .NSProcessInfoPowerStateDidChange, UIDevice.batteryStateDidChangeNotification] {
            nc.addObserver(forName: name, object: nil, queue: .main) { _ in
                // The heat governor / perf service update the core first.
                DispatchQueue.main.async { MainActor.assumeIsolated { PanSlots.post() } }
            }
        }
    }

    /// Called from `deinit` too (any thread).
    nonisolated static func announceFreeSlot() {
        DispatchQueue.main.async { MainActor.assumeIsolated { PanSlots.post() } }
    }

    private static func post() {
        guard !pending else { return }
        pending = true
        DispatchQueue.main.async {
            MainActor.assumeIsolated {
                pending = false
                NotificationCenter.default.post(name: changed, object: nil)
            }
        }
    }
}

/// `PanningArtwork` drawn by SwiftUI itself, for covers that sit inside a
/// `.drawingGroup()` — every animated Now Playing style flattens its stage
/// that way, and SwiftUI cannot draw a UIKit view (`PanningArtwork`) into a
/// drawing group: the cover rendered blank there, so Now Playing showed only
/// the placeholder while every other screen showed the artwork. Same fill,
/// pace and Reduce Motion behaviour; only used for a single on-screen cover,
/// where per-frame redraw is no concern (those styles redraw every frame).
struct SwiftUIPanningArtwork: View {
    let image: UIImage
    let size: CGFloat

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let w = max(image.size.width, 1), h = max(image.size.height, 1)
        let aspect = w / h
        let fill = aspect > 1 ? CGSize(width: size * aspect, height: size) : CGSize(width: size, height: size / aspect)
        let overflowX = fill.width - size, overflowY = fill.height - size
        let horizontal = overflowX >= overflowY
        let travel = max(overflowX, overflowY)
        // One on-screen cover: allowed whenever the device budget allows any
        // motion at all (none when hot, on a low battery or in background).
        let pans = travel >= 4 && !reduceMotion && panLimit() > 0
        let leg = max(5, Double(travel / (size * 0.06)))

        // Position from the clock, not a `repeatForever` started once in
        // onAppear: the animated Now Playing styles redraw this every frame,
        // and a re-render froze that animation mid-slide (the cover stopped
        // moving until the screen was reopened). Same easing and pace.
        TimelineView(.animation(minimumInterval: LumiMotion.frame, paused: !pans)) { timeline in
            let phase = pans ? CGFloat(ArtworkClock.pingPong(timeline.date, legDuration: leg)) : 0.5
            let shift: CGFloat = travel / 2 - travel * phase
            Image(uiImage: image)
                .resizable()
                .frame(width: fill.width, height: fill.height)
                .offset(x: horizontal ? shift : 0, y: horizontal ? 0 : shift)
                .frame(width: size, height: size)
                .clipped()
        }
    }
}
