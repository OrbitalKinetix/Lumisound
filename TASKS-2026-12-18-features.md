# 2026-12-18 features — what was built (status of PROPOSAL-2026-12-18-features.md)

Legend: **done** = core (Rust) + bridge where needed + iOS screen · **core** = Rust core / bridge built and
tested, no iOS screen or app flow uses it yet · **partial** = part of it is in (see note) · **existing** = the
app already had it before this round · **not yet** = not started.

All logic is Rust (rust/core, rust/bridge, rust/media); Swift is only the thin screens in
ios/Lumisound/Sources/Views/Toolbox/{SoundStudioViews,SocialSyncViews}.swift plus one-line hooks.

## Per-iPhone tuning (CPU, GPU, memory, battery) — done
rust/core/src/devprofile.rs: model table iPhone10,1 → iPhone18,4 (+ future models by generation), tiers Low/Mid/High/Ultra,
live budget shrinking with heat (3 levels), Low Power Mode, battery < 20 % / < 10 %, memory warnings, background.
Drives: artwork image cache + slide slots + slide fps (GPU/memory), decode lead + resampler taps + true-peak (CPU),
download / conversion / analysis workers, sync coalescing (battery), thermal visualizer caps on the Low tier.

## Artwork slides — done
PanningArtwork slot budget (devprofile `pan_acquire`), list rows ≥ 28 pt slide again, SlidingCollage on collages /
library hub / folder header. Not yet: folder grid tiles (badge baked into the bitmap), pause during fast flings.

## 1. Profiles
| | | |
|---|---|---|
| P1 Showcase | core | `profile_save(showcase)`; no editor screen |
| P2 Live NP header | not yet | |
| P3 Stats | done | My Profile (computed on the bridge from listening history) |
| P4 Artwork theme | core | `profile_theme_from_artwork` (media `palette2`) |
| P5 Badges | core | `profile_badges` |
| P6 Anthem | core | stored on the profile; no playback on visit yet |
| P7 Share card | partial | QR + link done; rendered image card not yet |
| P8 Per-section privacy | done | |
| P9 Close friends | done | + alert switches |
| P10 Taste Match | core | `taste_match` |
| P11 Guestbook approval | done | approve/remove in My Profile; signing UI on public profiles not yet |
| P12 Pinned playlist mosaics | not yet | |
| P13 Rewind | done | |
| P14 Status | done | 24 h |
| P15 Looks | core | |

## 2. Social
| | | |
|---|---|---|
| S1 Listen Along | core | presence carries position; `listen_along_step` drift logic; no button yet |
| S2 Timestamped moments | core | |
| S3 Room voting rules | core | votes existed; rules API new |
| S4 Duo Mix | core | |
| S5 Weekly challenge | done | |
| S6 Send from a moment | core | drops carry `start_secs` |
| S7 Inbox | done | read receipts switch in My Profile |
| S8 Feed filters / mute | partial | mute from the inbox; feed filters not yet |
| S9 Playlist credits / likes | core | |
| S10 Suggestions | done | opt-in = "Suggest me to people" |
| S11 Share streaks | done | |
| S12 Close-friend alerts | done | bridge sends them, quiet hours honoured |
| S13 Artist leaderboards | core | |
| S14 Block / report / mute + text filter | done | bridge-enforced; report from the inbox |
| S15 Room Live Activity | not yet | |

## 3. Downloads & converting
| | | |
|---|---|---|
| D1 Quality upgrades | core | `upgrade_candidates` |
| D2 Official audio | core | `candidate_pick` + setting; search flow doesn't call it yet |
| D3 Resumable downloads | done | client.rs Range/If-Range |
| D4 Integrity check | done | `download_completed` in the Download Center |
| D5 Analysis at download | done | skipped while the phone saves power |
| D6 Offline-complete | partial | analysis stored in LMS3; lyrics/chapters not passed in yet |
| D7 Export presets | core | |
| D8 Watch copies | not yet | |
| D9 Already have this | core | `already_have` |
| D10 Naming templates | partial | setting + preview; exporter doesn't use it yet |
| D11 Radar auto-download | core | setting + `radar_auto_pick`; radar refresh doesn't call it yet |
| D12 Bandwidth / hotspot / Low Data | done | |
| D13 Split a mix | core | `split_plan` / `split_mix` (FLAC range export) |
| D14 History ledger | done | |
| D15 Conversion A/B | core | `conversion_check` |

## 4. EQ
| | | |
|---|---|---|
| E1 Parametric 16 bands | done | sliders; drag-on-curve not yet |
| E2 Hearing test | existing | |
| E3 Dynamic bands | done | |
| E4 Contour strength | core | `contour_effective_volume` |
| E5 Spectrum behind curve | not yet | |
| E6 Level-matched compare | done | |
| E7 APO / AutoEQ / Wavelet import-export | done | |
| E8 Sharing + gallery | done | |
| E9 Mid/side | done | |
| E10 Target curves | done | Harman OE/IE, warm, bright, flat (no diffuse field) |
| E11 Undo/redo | done | |
| E12 Headroom guard | done | |
| E13 Mic sweep measurement | done | |
| E14 Auto/own blend | done | |
| E15 Context rules | core | `studio_rule_pick`; no rule editor, not auto-applied |

## 5. Lumisound system
| | | |
|---|---|---|
| L1 Data inside LMS3 | partial | analysis embedded at download; `lms_embedded` reads it |
| L2 Layered streaming | not yet | |
| L3 Decode lead | done | ring 1.5–4 s by device |
| L4 Engine HUD | done | engine totals; per-stage CPU not yet |
| L5 Album leveling | core | |
| L6 Vocal balance | partial | mid-channel vocal focus (no stems) |
| L7 LMS3 delta sync | not yet | sync2 is per-record deltas for settings |
| L8 Bit-perfect | existing | Lumi Pure |
| L9 Resampler tiers | done | |
| L10 Self-repair | done | checksum re-check + re-download |
| L11 Sound Profiles | done | synced |
| L12 Low latency | done | 128-frame buffer request; off while saving power |
| L13 Battery-aware chain | partial | budget-driven tiers; immersive flag not yet applied |
| L14 Before/after | partial | EQ Studio compare |
| L15 Watchdog | done | stuck decoder → reopen; output restarts were already guarded |

## 6. LumiBoost 2.0
| | | |
|---|---|---|
| B1 Hearing dose | done | |
| B2 Ambient adaptive | core | `boost_ambient_amount`; mic sampling not built, switch hidden |
| B3 Band shares | done | |
| B4 Speaker guard | done | |
| B5 Presets | done | |
| B6 Night mode | existing | `night_due` schedule core only |
| B7 Transient restore | done | |
| B8 Per-band meter | done | |
| B9 Speech-aware | core | `boost_speech_shares` |
| B10 Car | done | presets |
| B11 BT headroom | existing | |
| B12 4× true peak | existing | + `true_peak_recommended` by device |
| B13 Boost A/B | core | `boost_compare_trim_db` |
| B14 Boost rules | core | `boost_rule_pick`; no editor |
| B15 Per-output settings synced | done | |

## 7. Account syncing
| | | |
|---|---|---|
| A1 Live push | done | sync_changed → sync2 pull |
| A2 Per-record deltas | done | |
| A3 Sync Center | done | |
| A4 Conflict review | done | |
| A5 Handoff | core | |
| A6 Devices | done | sign out remotely; rename core only |
| A7 Selective sync | done | |
| A8 E2E vault | done | PBKDF2 + AES-256-GCM on device |
| A9 Restore points | done | |
| A10 Offline journal | done | idempotent op ids, auto-flush |
| A11 Download everywhere | core | |
| A12 History merge | not yet | |
| A13 Export / import | done | |
| A14 Sync budget | partial | coalesced by battery; no zstd |
| A15 Security | existing | passkeys; new-device alerts not yet |

## Guardrails
Bridge: per-user rate limits, text cleaning, privacy checks, block checks, body size caps, server-side enforcement.
Core: every number from the UI clamped/NaN-safe (Studio, boost, dose), hearing-dose boost cap, vault songs never in presence.
