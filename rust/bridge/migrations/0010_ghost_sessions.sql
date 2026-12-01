-- Ghost session (2026-11-30): while `until` is in the future the user's
-- presence reads offline to friends and plays aren't recorded (no history,
-- taste, recommendations, streaks or scrobbles).
CREATE TABLE IF NOT EXISTS ios_ghost_sessions (
    user_id VARCHAR(36) PRIMARY KEY,
    until TIMESTAMP NOT NULL,
    started_at TIMESTAMP NOT NULL DEFAULT NOW()
);
