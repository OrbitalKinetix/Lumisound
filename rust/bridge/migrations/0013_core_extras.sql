-- Ratings, start/end points, saved queues, Private Vault, playlist locks,
-- version links and offload pins (core extras.rs), synced as one JSON blob.
ALTER TABLE ios_user_settings ADD COLUMN IF NOT EXISTS core_extras_json TEXT NULL;
