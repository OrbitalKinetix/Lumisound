-- Bug reports (2026-12-06): the app now sends a full device and audio
-- description. device_info was VARCHAR(255) (a longer one failed the whole
-- report) and app_version VARCHAR(20) ("2.0.0.83 (build 412)" fits now);
-- device_detail keeps the structured fields for filtering.
ALTER TABLE ios_bug_reports ALTER COLUMN device_info TYPE TEXT;
ALTER TABLE ios_bug_reports ALTER COLUMN app_version TYPE VARCHAR(40);
ALTER TABLE ios_bug_reports ADD COLUMN IF NOT EXISTS device_detail JSONB;
