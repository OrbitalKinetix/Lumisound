-- 2026-12-18: profiles, social, account sync and EQ preset gallery (see
-- PROPOSAL-2026-12-18-features.md). Additive only: no existing column changes
-- meaning, every new column has a default, so older apps keep working.

-- Profiles ------------------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS ios_profile_ext (
    user_id VARCHAR(36) PRIMARY KEY REFERENCES ios_users(id) ON DELETE CASCADE,
    showcase JSONB NOT NULL DEFAULT '[]',
    privacy JSONB NOT NULL DEFAULT '{}',
    status_text VARCHAR(80) NULL,
    status_emoji VARCHAR(16) NULL,
    status_expires TIMESTAMP NULL,
    theme JSONB NULL,
    anthem JSONB NULL,
    looks JSONB NOT NULL DEFAULT '[]',
    active_look VARCHAR(40) NULL,
    discoverable BOOLEAN NOT NULL DEFAULT FALSE,
    leaderboards BOOLEAN NOT NULL DEFAULT FALSE,
    read_receipts BOOLEAN NOT NULL DEFAULT TRUE,
    alerts JSONB NOT NULL DEFAULT '{}',
    updated_at TIMESTAMP NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS ios_close_friends (
    user_id VARCHAR(36) NOT NULL REFERENCES ios_users(id) ON DELETE CASCADE,
    friend_id VARCHAR(36) NOT NULL REFERENCES ios_users(id) ON DELETE CASCADE,
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    PRIMARY KEY (user_id, friend_id)
);

CREATE TABLE IF NOT EXISTS ios_badges (
    user_id VARCHAR(36) NOT NULL REFERENCES ios_users(id) ON DELETE CASCADE,
    badge VARCHAR(40) NOT NULL,
    earned_at TIMESTAMP NOT NULL DEFAULT NOW(),
    PRIMARY KEY (user_id, badge)
);

-- Guestbook = profile comments that the owner approves first (old ones stay visible).
ALTER TABLE ios_social_profile_comments ADD COLUMN IF NOT EXISTS approved BOOLEAN NOT NULL DEFAULT TRUE;
ALTER TABLE ios_social_profile_comments ADD COLUMN IF NOT EXISTS song JSONB NULL;

-- Social --------------------------------------------------------------------------------------
-- Listen Along reads where a friend is in their song.
ALTER TABLE ios_presence_state ADD COLUMN IF NOT EXISTS track_url TEXT NULL;
ALTER TABLE ios_presence_state ADD COLUMN IF NOT EXISTS source_track_id VARCHAR(160) NULL;
ALTER TABLE ios_presence_state ADD COLUMN IF NOT EXISTS position_secs DOUBLE PRECISION NULL;
ALTER TABLE ios_presence_state ADD COLUMN IF NOT EXISTS position_at TIMESTAMP NULL;
ALTER TABLE ios_presence_state ADD COLUMN IF NOT EXISTS duration_secs DOUBLE PRECISION NULL;

-- Send from a moment.
ALTER TABLE ios_social_drops ADD COLUMN IF NOT EXISTS start_secs DOUBLE PRECISION NULL;

CREATE TABLE IF NOT EXISTS ios_social_moments (
    id VARCHAR(36) PRIMARY KEY,
    user_id VARCHAR(36) NOT NULL REFERENCES ios_users(id) ON DELETE CASCADE,
    track_key VARCHAR(200) NOT NULL,
    at_secs DOUBLE PRECISION NOT NULL,
    emoji VARCHAR(16) NULL,
    body VARCHAR(140) NULL,
    created_at TIMESTAMP NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS ios_social_moments_track ON ios_social_moments (track_key, created_at DESC);

CREATE TABLE IF NOT EXISTS ios_social_mutes (
    user_id VARCHAR(36) NOT NULL REFERENCES ios_users(id) ON DELETE CASCADE,
    muted_id VARCHAR(36) NOT NULL REFERENCES ios_users(id) ON DELETE CASCADE,
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    PRIMARY KEY (user_id, muted_id)
);

CREATE TABLE IF NOT EXISTS ios_social_reports (
    id VARCHAR(36) PRIMARY KEY,
    reporter_id VARCHAR(36) NOT NULL REFERENCES ios_users(id) ON DELETE CASCADE,
    target_user_id VARCHAR(36) NOT NULL,
    kind VARCHAR(20) NOT NULL,
    target_id VARCHAR(64) NULL,
    reason VARCHAR(280) NULL,
    status VARCHAR(12) NOT NULL DEFAULT 'open',
    created_at TIMESTAMP NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS ios_challenges (
    week VARCHAR(8) PRIMARY KEY,
    theme VARCHAR(120) NOT NULL
);
CREATE TABLE IF NOT EXISTS ios_challenge_entries (
    week VARCHAR(8) NOT NULL,
    user_id VARCHAR(36) NOT NULL REFERENCES ios_users(id) ON DELETE CASCADE,
    title VARCHAR(300) NOT NULL,
    artist VARCHAR(300) NULL,
    track_url TEXT NULL,
    source_track_id VARCHAR(160) NULL,
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    PRIMARY KEY (week, user_id)
);
CREATE TABLE IF NOT EXISTS ios_challenge_votes (
    week VARCHAR(8) NOT NULL,
    voter_id VARCHAR(36) NOT NULL REFERENCES ios_users(id) ON DELETE CASCADE,
    entry_user_id VARCHAR(36) NOT NULL,
    PRIMARY KEY (week, voter_id)
);

CREATE TABLE IF NOT EXISTS ios_playlist_track_meta (
    track_id VARCHAR(36) PRIMARY KEY,
    added_by VARCHAR(36) NULL,
    likes JSONB NOT NULL DEFAULT '[]'
);

CREATE TABLE IF NOT EXISTS ios_room_rules (
    code VARCHAR(16) PRIMARY KEY,
    max_adds_per_guest INTEGER NOT NULL DEFAULT 5,
    skip_votes INTEGER NOT NULL DEFAULT 0,
    friends_only BOOLEAN NOT NULL DEFAULT FALSE
);

-- Account sync --------------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS ios_sync_records (
    user_id VARCHAR(36) NOT NULL REFERENCES ios_users(id) ON DELETE CASCADE,
    kind VARCHAR(24) NOT NULL,
    key VARCHAR(200) NOT NULL,
    version BIGINT NOT NULL,
    deleted BOOLEAN NOT NULL DEFAULT FALSE,
    body JSONB NULL,
    device_id VARCHAR(64) NULL,
    updated_at TIMESTAMP NOT NULL DEFAULT NOW(),
    PRIMARY KEY (user_id, kind, key)
);
CREATE INDEX IF NOT EXISTS ios_sync_records_since ON ios_sync_records (user_id, version);

CREATE TABLE IF NOT EXISTS ios_sync_clock (
    user_id VARCHAR(36) PRIMARY KEY REFERENCES ios_users(id) ON DELETE CASCADE,
    version BIGINT NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS ios_sync_ops (
    user_id VARCHAR(36) NOT NULL REFERENCES ios_users(id) ON DELETE CASCADE,
    op_id VARCHAR(64) NOT NULL,
    result JSONB NOT NULL,
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    PRIMARY KEY (user_id, op_id)
);

CREATE TABLE IF NOT EXISTS ios_sync_conflicts (
    id VARCHAR(36) PRIMARY KEY,
    user_id VARCHAR(36) NOT NULL REFERENCES ios_users(id) ON DELETE CASCADE,
    kind VARCHAR(24) NOT NULL,
    key VARCHAR(200) NOT NULL,
    server_body JSONB NULL,
    device_body JSONB NULL,
    merged_body JSONB NULL,
    device_id VARCHAR(64) NULL,
    resolved BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMP NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS ios_sync_snapshots (
    id VARCHAR(36) PRIMARY KEY,
    user_id VARCHAR(36) NOT NULL REFERENCES ios_users(id) ON DELETE CASCADE,
    day DATE NOT NULL,
    records JSONB NOT NULL,
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    UNIQUE (user_id, day)
);

CREATE TABLE IF NOT EXISTS ios_devices (
    user_id VARCHAR(36) NOT NULL REFERENCES ios_users(id) ON DELETE CASCADE,
    device_id VARCHAR(64) NOT NULL,
    name VARCHAR(80) NOT NULL DEFAULT '',
    model VARCHAR(80) NOT NULL DEFAULT '',
    platform VARCHAR(16) NOT NULL DEFAULT '',
    first_seen TIMESTAMP NOT NULL DEFAULT NOW(),
    last_seen TIMESTAMP NOT NULL DEFAULT NOW(),
    revoked BOOLEAN NOT NULL DEFAULT FALSE,
    PRIMARY KEY (user_id, device_id)
);

CREATE TABLE IF NOT EXISTS ios_handoff (
    user_id VARCHAR(36) PRIMARY KEY REFERENCES ios_users(id) ON DELETE CASCADE,
    device_id VARCHAR(64) NOT NULL,
    state JSONB NOT NULL,
    updated_at TIMESTAMP NOT NULL DEFAULT NOW()
);

-- EQ preset gallery ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS ios_eq_presets (
    id VARCHAR(36) PRIMARY KEY,
    user_id VARCHAR(36) NOT NULL REFERENCES ios_users(id) ON DELETE CASCADE,
    name VARCHAR(60) NOT NULL,
    body JSONB NOT NULL,
    public BOOLEAN NOT NULL DEFAULT FALSE,
    rating_sum INTEGER NOT NULL DEFAULT 0,
    rating_count INTEGER NOT NULL DEFAULT 0,
    created_at TIMESTAMP NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS ios_eq_presets_public ON ios_eq_presets (public, rating_count DESC);
CREATE TABLE IF NOT EXISTS ios_eq_preset_ratings (
    preset_id VARCHAR(36) NOT NULL REFERENCES ios_eq_presets(id) ON DELETE CASCADE,
    user_id VARCHAR(36) NOT NULL REFERENCES ios_users(id) ON DELETE CASCADE,
    stars INTEGER NOT NULL,
    PRIMARY KEY (preset_id, user_id)
);
