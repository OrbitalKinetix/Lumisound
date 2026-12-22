//! When a 401 from the bridge ends the app's session (2026-12-21).
//!
//! Before: any 401 while signed in signed the user out. A request sent
//! before sign-in (no token) or with an older token can come back after a
//! new login succeeds, and its 401 wiped the brand-new session (seen in the
//! UI simulator: "Login success" then at once "JWT expired or invalid").
//! Only a 401 for the token still in use means that session is over.
//!
//! 2026-12-22: also when there's no token at all. The cached account comes
//! back from UserDefaults on launch, but its token lives in the Keychain;
//! when that write or read fails (an unsigned simulator build has no
//! Keychain access) every request goes out without a token, and the app
//! looked signed in while nothing worked. A 401 with no token sent and none
//! held now ends the session, but only while the Keychain is readable
//! (`credentials_readable`): before the first unlock after a reboot a
//! background launch reads nothing, and that must not sign anyone out.

/// Whether a 401 on `path`, for a request sent with `sent_token`, should
/// clear the session that now holds `current_token`. `credentials_readable`
/// is whether the Keychain can be read right now (protected data available).
#[uniffi::export]
pub fn unauthorized_ends_session(
    logged_in: bool,
    path: String,
    sent_token: Option<String>,
    current_token: Option<String>,
    credentials_readable: bool,
) -> bool {
    if !logged_in || path == "/auth/login" || path.starts_with("/auth/2fa/login") {
        return false; // a wrong password or code, not an expired session
    }
    let sent = sent_token.filter(|t| !t.is_empty());
    let current = current_token.filter(|t| !t.is_empty());
    match (sent, current) {
        (Some(sent), Some(current)) => sent == current,
        // Signed in with no token anywhere: the session can't be used.
        (None, None) => credentials_readable,
        // Sent signed out and answered after a new login, or sent with an
        // older token: the new session stays.
        _ => false,
    }
}

/// Whether a request that got a 401 should be sent once more with the token
/// held now: it went out with another (older, or none) and a session has
/// started since, so the 401 says nothing about that session. Without this
/// the caller showed "Session expired" while still signed in.
#[uniffi::export]
pub fn unauthorized_retry_with_current(sent_token: Option<String>, current_token: Option<String>) -> bool {
    let sent = sent_token.filter(|t| !t.is_empty());
    match current_token.filter(|t| !t.is_empty()) {
        Some(current) => sent.as_deref() != Some(current.as_str()),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_only_when_a_newer_token_is_held() {
        let t = |s: &str| Some(s.to_string());
        assert!(unauthorized_retry_with_current(t("old"), t("new")));
        assert!(unauthorized_retry_with_current(None, t("new")));
        assert!(unauthorized_retry_with_current(t(""), t("new")));
        assert!(!unauthorized_retry_with_current(t("same"), t("same")));
        assert!(!unauthorized_retry_with_current(t("old"), None));
        assert!(!unauthorized_retry_with_current(t("old"), t("")));
        assert!(!unauthorized_retry_with_current(None, None));
    }

    fn t(s: &str) -> Option<String> {
        Some(s.to_string())
    }

    #[test]
    fn current_token_rejected_ends_session() {
        assert!(unauthorized_ends_session(true, "/user/queue".into(), t("a"), t("a"), true));
    }

    #[test]
    fn signed_in_without_any_token_ends_session_when_readable() {
        assert!(unauthorized_ends_session(true, "/user/queue".into(), None, None, true));
        assert!(unauthorized_ends_session(true, "/auth/me".into(), t(""), None, true));
        // Locked before first unlock: the Keychain read nothing, keep the session.
        assert!(!unauthorized_ends_session(true, "/user/queue".into(), None, None, false));
    }

    #[test]
    fn stale_or_missing_token_keeps_new_session() {
        // Sent signed out, answered after the new login.
        assert!(!unauthorized_ends_session(true, "/user/queue".into(), None, t("new"), true));
        // Sent with the previous session's token.
        assert!(!unauthorized_ends_session(true, "/user/queue".into(), t("old"), t("new"), true));
    }

    #[test]
    fn login_and_signed_out_never_end_session() {
        assert!(!unauthorized_ends_session(true, "/auth/login".into(), t("a"), t("a"), true));
        assert!(!unauthorized_ends_session(true, "/auth/2fa/login".into(), None, None, true));
        assert!(!unauthorized_ends_session(false, "/user/queue".into(), None, None, true));
    }
}
