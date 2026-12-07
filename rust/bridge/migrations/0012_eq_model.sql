-- LumiEQ Auto Selection model (2026-12-07): the cloud library's tonal
-- families, retrained in the background as uploads are measured
-- (src/eqtrain.rs). One row; revision is the apps' cache key.
CREATE TABLE IF NOT EXISTS ios_eq_model (
    id INTEGER PRIMARY KEY,
    revision BIGINT NOT NULL,
    model JSONB NOT NULL,
    tracks INTEGER NOT NULL,
    trained_at TIMESTAMP NOT NULL DEFAULT NOW()
);
