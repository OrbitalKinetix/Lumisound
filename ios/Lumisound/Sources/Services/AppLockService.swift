import Foundation
import LocalAuthentication
import SwiftUI

/// App Lock. The state machine (enabled flag, locked/unlocked, one prompt at
/// a time, what a result means) is the Rust core's `AppLock`; this shows the
/// LocalAuthentication prompt and mirrors the state for SwiftUI.
@MainActor
final class AppLockService: ObservableObject {

    static weak var shared: AppLockService?

    private static let legacyEnabledKey = "app_lock_enabled"
    private let core: AppLock

    @Published var isEnabled: Bool {
        didSet {
            guard isEnabled != oldValue else { return }
            apply(core.setEnabled(enabled: isEnabled))
        }
    }

    @Published var isUnlocked: Bool

    @Published private(set) var isAuthenticating = false

    /// Seconds away before it locks (0 = straight away). Core-backed.
    @Published var graceSecs: UInt32 {
        didSet { if graceSecs != oldValue { core.setGraceSecs(secs: graceSecs) } }
    }

    /// Blur Lumisound in the app switcher. Core-backed.
    @Published var blurInSwitcher: Bool {
        didSet { if blurInSwitcher != oldValue { core.setBlurInSwitcher(on: blurInSwitcher) } }
    }

    static let graceChoices: [UInt32] = appLockGraceChoices()

    static func graceLabel(_ secs: UInt32) -> String {
        switch secs {
        case 0: return "Right away"
        case ..<3600: return "After \(secs / 60) min"
        default: return "After \(secs / 3600) hour\(secs >= 7200 ? "s" : "")"
        }
    }

    init() {
        let legacy = UserDefaults.standard.object(forKey: Self.legacyEnabledKey) as? Bool
        core = AppLock(legacyEnabled: legacy)
        let s = core.state()
        isEnabled = s.enabled
        isUnlocked = s.unlocked
        graceSecs = core.graceSecs()
        blurInSwitcher = !s.enabled || core.blursInSwitcher()
        Self.shared = self
    }

    /// The switcher snapshot is blurred unless App Lock is on and the
    /// listener turned the blur off.
    var shouldBlurSnapshot: Bool { !isEnabled || blurInSwitcher }

    /// The app went to the background: starts the auto-lock timer.
    func wentToBackground() {
        apply(core.wentToBackground(now: Date().timeIntervalSince1970))
    }

    /// The app is back: locks if it was away longer than the timer.
    func cameToForeground() {
        apply(core.cameToForeground(now: Date().timeIntervalSince1970))
    }

    private func apply(_ s: AppLockState) {
        if isEnabled != s.enabled { isEnabled = s.enabled }
        isUnlocked = s.unlocked
        isAuthenticating = s.authenticating
    }

    func biometryAvailable() -> Bool {
        LAContext().canEvaluatePolicy(.deviceOwnerAuthentication, error: nil)
    }

    var biometryTypeName: String {
        let context = LAContext()
        _ = context.canEvaluatePolicy(.deviceOwnerAuthentication, error: nil)
        switch context.biometryType {
        case .faceID: return "Face ID"
        case .touchID: return "Touch ID"
        case .opticID: return "Optic ID"
        default: return "Passcode"
        }
    }

    /// Lock now (Shortcuts "Lock Lumisound", the lock button).
    func lock() {
        apply(core.lock())
    }

    func authenticate() async {
        guard core.beginAuthentication() else { return }
        isAuthenticating = true
        let context = LAContext()
        context.localizedFallbackTitle = "Use Passcode"
        let available = context.canEvaluatePolicy(.deviceOwnerAuthentication, error: nil)
        var success = false
        if available {
            success = await withCheckedContinuation { (continuation: CheckedContinuation<Bool, Never>) in
                context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: "Unlock Lumisound") { ok, _ in
                    continuation.resume(returning: ok)
                }
            }
        }
        apply(core.finishAuthentication(success: success, policyAvailable: available))
    }
}
