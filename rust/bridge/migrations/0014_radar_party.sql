-- Release Radar (2026-12-07): which YouTube Music channel each followed
-- artist name resolved to, and when each release was first seen (so "new"
-- means new to Lumisound, not just this year).
CREATE TABLE IF NOT EXISTS ios_radar_artists (
    name_key TEXT PRIMARY KEY,
    browse_id TEXT NULL,
    resolved_at TIMESTAMP NOT NULL DEFAULT NOW()
);
CREATE TABLE IF NOT EXISTS ios_radar_releases (
    browse_id TEXT PRIMARY KEY,
    artist_browse_id TEXT NOT NULL,
    first_seen TIMESTAMP NOT NULL DEFAULT NOW()
);

-- Party Requests (2026-12-07): one party per account; guests request songs
-- from the /party/<code> page.
CREATE TABLE IF NOT EXISTS ios_parties (
    user_id VARCHAR(36) PRIMARY KEY REFERENCES ios_users(id) ON DELETE CASCADE,
    code TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    auto_accept BOOLEAN NOT NULL DEFAULT FALSE,
    per_guest_limit INTEGER NOT NULL DEFAULT 3,
    now_title TEXT NULL,
    now_artist TEXT NULL,
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMP NOT NULL DEFAULT NOW()
);
CREATE TABLE IF NOT EXISTS ios_party_requests (
    id TEXT PRIMARY KEY,
    user_id VARCHAR(36) NOT NULL REFERENCES ios_users(id) ON DELETE CASCADE,
    video_id TEXT NOT NULL,
    title TEXT NOT NULL,
    artist TEXT NOT NULL,
    duration DOUBLE PRECISION NOT NULL DEFAULT 0,
    thumbnail_url TEXT NULL,
    guest TEXT NOT NULL,
    guest_key TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending',
    created_at TIMESTAMP NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS ios_party_requests_user ON ios_party_requests (user_id, created_at);
