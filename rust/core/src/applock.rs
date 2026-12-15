//! App Lock state: enabled (persisted), locked/unlocked, one authentication
//! in flight at a time. The Face ID / passcode prompt itself is
//! LocalAuthentication in Swift; this decides when it runs and what the
//! result means.

use crate::store;
use std::sync::Mutex;

const DOC: &str = "app_lock";

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct Persisted {
    enabled: bool,
    /// Lock only after the app was away this long (0 = straight away).
    #[serde(default)]
    grace_secs: u32,
    /// Blur the app in the app switcher (on by default with App Lock).
    #[serde(default)]
    no_blur: bool,
}

/// Auto-lock choices offered in Settings (seconds).
pub const GRACE_CHOICES: [u32; 5] = [0, 60, 300, 900, 3600];

/// The auto-lock choices for Settings, in seconds.
#[uniffi::export]
pub fn app_lock_grace_choices() -> Vec<u32> {
    GRACE_CHOICES.to_vec()
}

/// When the app last went to the background (unix seconds; in memory).
static AWAY_SINCE: Mutex<Option<f64>> = Mutex::new(None);

#[derive(uniffi::Record, Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppLockState {
    pub enabled: bool,
    pub unlocked: bool,
    pub authenticating: bool,
}

#[derive(uniffi::Object)]
pub struct AppLock {
    st: Mutex<AppLockState>,
}

#[uniffi::export]
impl AppLock {
    /// `legacy_enabled`: the UserDefaults-era flag, used only if the core
    /// has no saved state yet. Starts locked when enabled.
    #[uniffi::constructor]
    pub fn new(legacy_enabled: Option<bool>) -> std::sync::Arc<Self> {
        let enabled = if store::exists(DOC) {
            store::load::<Persisted>(DOC).enabled
        } else {
            let e = legacy_enabled.unwrap_or(false);
            store::save(DOC, &Persisted { enabled: e, ..Default::default() });
            e
        };
        std::sync::Arc::new(Self { st: Mutex::new(AppLockState { enabled, unlocked: !enabled, authenticating: false }) })
    }

    pub fn state(&self) -> AppLockState {
        *self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Turning it on locks on the next `lock()`, not immediately; the
    /// current session stays unlocked only when turning it off.
    pub fn set_enabled(&self, enabled: bool) -> AppLockState {
        let mut s = self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        s.enabled = enabled;
        s.unlocked = !enabled;
        let p = store::load::<Persisted>(DOC);
        store::save(DOC, &Persisted { enabled, ..p });
        *s
    }

    /// Seconds away before it locks (0 = straight away).
    pub fn grace_secs(&self) -> u32 {
        store::load::<Persisted>(DOC).grace_secs
    }

    pub fn set_grace_secs(&self, secs: u32) {
        let p = store::load::<Persisted>(DOC);
        store::save(DOC, &Persisted { grace_secs: secs.min(86_400), ..p });
    }

    /// Blur Lumisound in the app switcher while App Lock is on.
    pub fn blurs_in_switcher(&self) -> bool {
        let p = store::load::<Persisted>(DOC);
        p.enabled && !p.no_blur
    }

    pub fn set_blur_in_switcher(&self, on: bool) {
        let p = store::load::<Persisted>(DOC);
        store::save(DOC, &Persisted { no_blur: !on, ..p });
    }

    /// The app went to the background: start the auto-lock timer (locks
    /// straight away when there's no grace period).
    pub fn went_to_background(&self, now: f64) -> AppLockState {
        if self.grace_secs() == 0 {
            return self.lock();
        }
        let mut away = AWAY_SINCE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if away.is_none() {
            *away = Some(now);
        }
        self.state()
    }

    /// The app is back: lock if it was away longer than the grace period.
    pub fn came_to_foreground(&self, now: f64) -> AppLockState {
        let since = AWAY_SINCE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
        if let Some(t) = since {
            if now - t >= self.grace_secs() as f64 {
                return self.lock();
            }
        }
        self.state()
    }

    /// App went to the background (or the user asked): lock if enabled.
    pub fn lock(&self) -> AppLockState {
        let mut s = self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if s.enabled {
            s.unlocked = false;
        }
        *s
    }

    /// True when the caller should show the prompt now (enabled, locked,
    /// nothing already in flight); marks one as in flight.
    pub fn begin_authentication(&self) -> bool {
        let mut s = self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !s.enabled || s.unlocked || s.authenticating {
            return false;
        }
        s.authenticating = true;
        true
    }

    /// `policy_available` false = the device has no passcode/biometrics at
    /// all, so the lock can't be enforced and opens.
    pub fn finish_authentication(&self, success: bool, policy_available: bool) -> AppLockState {
        let mut s = self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        s.authenticating = false;
        if success || !policy_available {
            s.unlocked = true;
        }
        *s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flow() {
        let l = AppLock { st: Mutex::new(AppLockState { enabled: true, unlocked: false, authenticating: false }) };
        assert!(l.begin_authentication());
        assert!(!l.begin_authentication(), "one prompt at a time");
        assert!(!l.finish_authentication(false, true).unlocked);
        assert!(l.begin_authentication());
        assert!(l.finish_authentication(true, true).unlocked);
        assert!(!l.begin_authentication(), "already unlocked");
        assert!(!l.lock().unlocked);
        assert!(l.begin_authentication());
        assert!(l.finish_authentication(false, false).unlocked, "no passcode on device");
    }

    #[test]
    fn grace_period() {
        let (_g, _d) = store::test_store();
        let l = AppLock::new(Some(true));
        assert!(l.begin_authentication());
        assert!(l.finish_authentication(true, true).unlocked);
        l.set_grace_secs(300);
        assert!(l.went_to_background(1000.0).unlocked, "not yet");
        assert!(l.came_to_foreground(1200.0).unlocked, "back within 5 minutes");
        l.went_to_background(2000.0);
        assert!(!l.came_to_foreground(2400.0).unlocked, "away too long");
        assert!(l.blurs_in_switcher());
        l.set_blur_in_switcher(false);
        assert!(!l.blurs_in_switcher());
        l.set_grace_secs(0);
        assert!(l.begin_authentication());
        l.finish_authentication(true, true);
        assert!(!l.went_to_background(3000.0).unlocked, "straight away");
    }
}
