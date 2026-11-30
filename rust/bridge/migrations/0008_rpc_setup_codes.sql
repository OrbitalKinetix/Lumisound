-- One-time codes the app shows for setting up the desktop Discord Rich
-- Presence companion (Settings > Discord on your computer): the PC program
-- trades the code for its 365-day Rich Presence token, so nobody types a
-- password on the PC. Only a hash of the code is stored; 15 minutes, single use.
CREATE TABLE IF NOT EXISTS ios_rpc_setup_codes (
    code_hash CHAR(64) PRIMARY KEY,
    user_id VARCHAR(36) NOT NULL REFERENCES ios_users(id) ON DELETE CASCADE,
    expires_at TIMESTAMP NOT NULL,
    created_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS ios_rpc_setup_codes_user ON ios_rpc_setup_codes (user_id);
