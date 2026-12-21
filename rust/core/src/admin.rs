//! Who sees the Admin Dashboard. The bridge says so (`is_admin` in the
//! account JSON: the operator, or a test account made for the UI
//! simulators); before a bridge that sends it, only the operator's id.
//! The bridge still checks every admin request itself; this only decides
//! whether the app shows the entry.

/// The operator's account id (same as the bridge's `auth::OPERATOR_USER_ID`).
pub const OPERATOR_USER_ID: &str = "ca8a4c53-5603-472e-9287-5fb879f28090";

/// Whether to show admin tools to this account.
#[uniffi::export]
pub fn account_is_admin(user_id: String, server_says: Option<bool>) -> bool {
    server_says.unwrap_or(false) || user_id == OPERATOR_USER_ID
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operator_or_flagged_accounts_only() {
        assert!(account_is_admin(OPERATOR_USER_ID.into(), None));
        assert!(account_is_admin(OPERATOR_USER_ID.into(), Some(false)));
        assert!(account_is_admin("test-admin".into(), Some(true)));
        assert!(!account_is_admin("someone".into(), None));
        assert!(!account_is_admin("someone".into(), Some(false)));
    }
}
