-- Mix chapters: the chapter playing now ("Artist - Song" inside a long mix),
-- shown on the Discord Rich Presence card.
ALTER TABLE ios_playback_state ADD COLUMN IF NOT EXISTS chapter VARCHAR(200);
