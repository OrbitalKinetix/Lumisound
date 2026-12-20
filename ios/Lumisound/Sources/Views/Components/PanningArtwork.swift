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
/// cover without a slot sits still and centered until one frees up (woken
/// once after scrolling settles, never retried from layout). Slides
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
    /// Size + image the layer was last laid out for.
    private var laidOutFor: (CGSize, ObjectIdentifier)?
    /// The slide the current layout calls for (nil: the art fits, or slides
    /// are off here).
    private var want: (horizontal: Bool, travel: CGFloat, extent: CGFloat, center: CGFloat)?
    /// Holds one of the core's slide slots.
    private var holdsSlot = false
    /// Asked for a slot and was turned away: tries again only when woken
    /// (a freed slot after scrolling settles, or a budget change), never
    /// from layout. Retrying from layout was the v2.0.0.90 stutter: every
    /// refused cover re-laid out its layer each frame.
    private var waitingForSlot = false
    /// Pending "still on screen? then ask for a slot".
    private var settle: DispatchWorkItem?
    private var fps: (min: Float, max: Float) = (30, 60)

    /// Set by `PanningArtwork`; turning it off stops and centers the art.
    var pans = true {
        didSet { if pans != oldValue { relayout() } }
    }

    var image: UIImage? {
        didSet {
            imageLayer.contents = image?.cgImage
            imageLayer.contentsScale = image?.scale ?? 1
            relayout()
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
        nc.addObserver(self, selector: #selector(resume), name: UIApplication.didBecomeActiveNotification, object: nil)
        nc.addObserver(self, selector: #selector(resume), name: UIApplication.willEnterForegroundNotification, object: nil)
        nc.addObserver(self, selector: #selector(relayout), name: UIAccessibility.reduceMotionStatusDidChangeNotification, object: nil)
        nc.addObserver(self, selector: #selector(budgetChanged), name: PanSlots.changed, object: nil)
        nc.addObserver(self, selector: #selector(slotFreed), name: PanSlots.slotFreed, object: nil)
        PanSlots.start()
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    deinit {
        settle?.cancel()
        if holdsSlot, panRelease() { PanSlots.announceFreeSlot() }
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window != nil {
            relayout()
        } else {
            cancelSettle()
            stopSlide()
            releaseSlot()
            waitingForSlot = false
        }
    }

    @objc private func relayout() {
        laidOutFor = nil
        setNeedsLayout()
    }

    @objc private func resume() { ensurePanning() }

    /// Called on every SwiftUI update of the cell. A slide this view holds a
    /// slot for but lost (the app suspending, an interrupted transaction) is
    /// put back without a new layout. Covers waiting for a slot do nothing.
    func ensurePanning() {
        guard holdsSlot, window != nil, want != nil, imageLayer.animation(forKey: Self.panKey) == nil else { return }
        addSlide()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard let image, bounds.width > 0, bounds.height > 0, image.size.width > 0, image.size.height > 0 else { return }
        let key = (bounds.size, ObjectIdentifier(image))
        if let done = laidOutFor, done.0 == key.0, done.1 == key.1 { return }
        laidOutFor = key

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
        // Under 4 points there's nothing worth revealing.
        guard wantsPan, window != nil, travel >= 4 else {
            want = nil
            cancelSettle()
            releaseSlot()
            waitingForSlot = false
            return
        }
        want = (horizontal, travel, horizontal ? b.width : b.height, horizontal ? b.width / 2 : b.height / 2)
        if holdsSlot {
            addSlide()
        } else if !waitingForSlot {
            scheduleAcquire()
        }
    }

    /// Asks for a slot only once the cover has stayed on screen a moment
    /// (the core's `settleMs`): rows flicking past never start a slide.
    private func scheduleAcquire() {
        guard settle == nil else { return }
        let item = DispatchWorkItem { [weak self] in
            MainActor.assumeIsolated {
                self?.settle = nil
                self?.tryAcquire()
            }
        }
        settle = item
        DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(Int(PanSlots.timing.settleMs)), execute: item)
    }

    private func cancelSettle() {
        settle?.cancel()
        settle = nil
    }

    private func tryAcquire() {
        guard !holdsSlot, window != nil, let w = want else { return }
        let g = panAcquire(travelPt: Double(w.travel), extentPt: Double(w.extent))
        holdsSlot = g.granted
        waitingForSlot = !g.granted
        if g.granted {
            fps = (Float(g.fpsMin), Float(g.fpsMax))
            addSlide()
        }
    }

    private func addSlide() {
        guard let w = want, let image else { return }
        let anim = CABasicAnimation(keyPath: w.horizontal ? "position.x" : "position.y")
        anim.fromValue = w.center + w.travel / 2
        anim.toValue = w.center - w.travel / 2
        // Same visual pace at every size: cross ~6% of the frame per second,
        // never faster than a 5 s sweep.
        anim.duration = max(5, Double(w.travel / (w.extent * 0.06)))
        anim.autoreverses = true
        anim.repeatCount = .infinity
        anim.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
        anim.isRemovedOnCompletion = false
        anim.preferredFrameRateRange = CAFrameRateRange(minimum: fps.min, maximum: fps.max, preferred: fps.max)
        // Phase from the media clock plus a per-image seed: covers in a grid
        // don't slide in lockstep, and a restart continues where it was.
        let period = anim.duration * 2
        let seed = Double(UInt(bitPattern: ObjectIdentifier(image).hashValue) % 10_000) / 10_000 * period
        anim.timeOffset = (CACurrentMediaTime() + seed).truncatingRemainder(dividingBy: period)
        imageLayer.add(anim, forKey: Self.panKey)
    }

    private func stopSlide() {
        guard imageLayer.animation(forKey: Self.panKey) != nil else { return }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        imageLayer.removeAnimation(forKey: Self.panKey)
        imageLayer.position = CGPoint(x: bounds.midX, y: bounds.midY)
        CATransaction.commit()
    }

    private func releaseSlot() {
        guard holdsSlot else { return }
        holdsSlot = false
        if panRelease() { PanSlots.announceFreeSlot() }
    }

    /// Heat / Low Power / battery / memory moved the budget.
    @objc private func budgetChanged() {
        guard window != nil else { return }
        if holdsSlot, panOverBudget() {
            // Give the slot back and sit still, centered.
            stopSlide()
            releaseSlot()
            waitingForSlot = true
        } else if waitingForSlot {
            tryAcquire()
        }
    }

    /// Slots freed (sent once, after scrolling settles).
    @objc private func slotFreed() {
        guard window != nil, waitingForSlot else { return }
        tryAcquire()
    }

    private var wantsPan: Bool { pans && !UIAccessibility.isReduceMotionEnabled }
}

/// Shared by every `PanningImageView`: turns system signals into one
/// "budget changed" notification (coalesced to the next run-loop turn), and
/// freed slots into one "slot freed" notification sent `wakeMs` after the
/// last release, so a scroll that frees a slot per row wakes waiting covers
/// once when it settles instead of once per row.
@MainActor
enum PanSlots {
    nonisolated static let changed = Notification.Name("lumisound.panBudgetChanged")
    nonisolated static let slotFreed = Notification.Name("lumisound.panSlotFreed")
    /// Settle and wake delays for this phone (devprofile.rs).
    static let timing = panTiming()
    private static var started = false
    private static var pending = false
    private static var wake: DispatchWorkItem?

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
        DispatchQueue.main.async { MainActor.assumeIsolated { PanSlots.scheduleWake() } }
    }

    private static func scheduleWake() {
        wake?.cancel()
        let item = DispatchWorkItem {
            MainActor.assumeIsolated {
                PanSlots.wake = nil
                NotificationCenter.default.post(name: PanSlots.slotFreed, object: nil)
            }
        }
        wake = item
        DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(Int(timing.wakeMs)), execute: item)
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
