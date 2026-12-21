//! When a 401 from the bridge ends the app's session (2026-12-21).
//!
//! Before: any 401 while signed in signed the user out. A request sent
//! before sign-in (no token) or with an older token can come back after a
//! new login succeeds, and its 401 wiped the brand-new session (seen in the
//! UI simulator: "Login success" then at once "JWT expired or invalid").
//! Only a 401 for the token still in use means that session is over.

/// Whether a 401 on `path`, for a request sent with `sent_token`, should
/// clear the session that now holds `current_token`.
#[uniffi::export]
pub fn unauthorized_ends_session(
    logged_in: bool,
    path: String,
    sent_token: Option<String>,
    current_token: Option<String>,
) -> bool {
    if !logged_in || path == "/auth/login" || path.starts_with("/auth/2fa/login") {
        return false; // a wrong password or code, not an expired session
    }
    match (sent_token, current_token) {
        (Some(sent), Some(current)) => !sent.is_empty() && sent == current,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> Option<String> {
        Some(s.to_string())
    }

    #[test]
    fn current_token_rejected_ends_session() {
        assert!(unauthorized_ends_session(true, "/user/queue".into(), t("a"), t("a")));
    }

    #[test]
    fn stale_or_missing_token_keeps_new_session() {
        // Sent signed out, answered after the new login.
        assert!(!unauthorized_ends_session(true, "/user/queue".into(), None, t("new")));
        // Sent with the previous session's token.
        assert!(!unauthorized_ends_session(true, "/user/queue".into(), t("old"), t("new")));
        assert!(!unauthorized_ends_session(true, "/user/queue".into(), t(""), t("")));
    }

    #[test]
    fn login_and_signed_out_never_end_session() {
        assert!(!unauthorized_ends_session(true, "/auth/login".into(), t("a"), t("a")));
        assert!(!unauthorized_ends_session(true, "/auth/2fa/login".into(), t("a"), t("a")));
        assert!(!unauthorized_ends_session(false, "/user/queue".into(), t("a"), t("a")));
    }
}
