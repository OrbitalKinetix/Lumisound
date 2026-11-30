-- Passkeys (WebAuthn) for Lumisound accounts: sign in without a password,
-- also from the apps (through /app-auth in Apple's sign-in sheet).
CREATE TABLE IF NOT EXISTS ios_passkeys (
    id BIGSERIAL PRIMARY KEY,
    user_id VARCHAR(36) NOT NULL REFERENCES ios_users(id) ON DELETE CASCADE,
    cred_id TEXT NOT NULL UNIQUE,
    passkey JSONB NOT NULL,
    name TEXT NOT NULL DEFAULT 'Passkey',
    created_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
    last_used_at TIMESTAMP
);
CREATE INDEX IF NOT EXISTS ios_passkeys_user ON ios_passkeys (user_id);
