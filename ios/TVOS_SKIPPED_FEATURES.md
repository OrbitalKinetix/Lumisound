# tvOS: What Was Skipped and Why

This covers the 4-round tvOS upgrade (2026-08-24) and is honest about what
*wasn't* built — split into two categories that get very different treatment
if this is ever revisited:

- **Not possible** — a real platform/architecture wall. Building it means a
  separate, large project (rewriting the player, or waiting on Apple), not
  "spend more time on it."
- **Possible, deliberately skipped** — the bridge endpoint or technique
  exists and would work. Skipped because it didn't fit tvOS's constraints
  (no local file library), wasn't worth the port cost for what it adds, or
  is a poor fit for a Siri-Remote-driven 10-foot screen. Any of these could
  be picked back up later without new research.

---

## Not possible

### Full parametric EQ — done (2026-11-13)
tvOS now plays through the Lumisound engine (the Rust core, same as iPhone):
`TVLumisoundEngine.swift` pulls samples from the core via `engineRenderInto`
into an `AVAudioSourceNode` (cpal has no tvOS backend). LumiEQ presets, Night
Mode and Room reverb are in Settings → Sound; gapless and crossfades are done
by the engine. The dual-AVPlayer, volume-ramp crossfade and stall watchdog are gone.

### Listen Together
SharePlay is gone on iPhone too: Listen Together is now Lumisound's own rooms
(bridge `/rooms`, synced by rust/core `together.rs`), so it is no longer an
Apple platform wall. A tvOS room client (ListenRoomService port) is still to do.

## Possible, deliberately skipped

### 22 of 24 Now Playing artwork styles → now 20 of 24 — see update below
Only Circuit Pulse and Radar Sweep were ported in the original round.
Everything else reads from `Song`/`LibraryManager`/live palette extraction
(`ArtworkPaletteLoader`, `ArtworkColorExtractor`) that don't exist on tvOS's
much smaller client — porting them means also porting those dependencies,
for a purely cosmetic feature.

**Update (2026-10-24):** Chalkboard Sketch and Shadow Puppet Silhouette
ported too (`TVArtworkStyles.swift` — `TVChalkboardSketchArtworkView`/
`TVShadowPuppetSilhouetteArtworkView`), bringing the total to 4 of 24. Both
turned out to have zero palette dependency once actually checked (the grep
hit on `Song`/`LibraryManager` in the "possible candidates" survey was just
their shared `song: Song` init parameter, not a real runtime need) — the
only non-trivial porting was re-implementing `FilmGrainOverlay`/
`SeededRandom` for Chalkboard Sketch's grain texture, same "re-implement,
don't share the iOS file" pattern already used for `ArtworkClock`/
`FloatModifier`/`StyleCover`.

**To revisit further:** of the 20 left, the ones that DO use
`ArtworkPaletteLoader` (CassetteReelSpin, CircuitPulse's original iOS
version, CometOrbit, CustomStyle, EqualizerCutout, KaleidoscopeBloom,
LiquidBlobFrame, NeonSignFlicker, PaperLayersParallax, VinylCrateStack) are
the ones that actually need the "simplify to a static color, or port a
lightweight palette extractor off `UIImage`" treatment this section
originally described. The other ~10 (AuroraVeil, BioluminescentTide,
ConfettiBurstLoop, DiscoMirrorBall, FrostedIceCrystal, LiveSpectrum,
MoltenGlassDrip, MosaicShatter, OrigamiFoldReveal, RippleReflection,
SynthwaveHorizon, TrueMotion, VHSScanGlitch, VinylGrooveSpiral) are likely
zero-dependency the same way Chalkboard Sketch/Shadow Puppet turned out to
be — check each the same way (grep for `ArtworkPaletteLoader`/
`ArtworkColorExtractor` specifically, not just `Song`/`LibraryManager`)
before assuming porting cost.

### Password change / 2FA setup / account deletion
All three bridge endpoints exist and work
(`POST /auth/change-password`, `/auth/2fa/setup`, `/auth/delete-account`).
Skipped because typing a password or scanning a 2FA QR code via a Siri
Remote is a genuinely bad experience — better done on phone or web, where
the account already has this UI.

### Full friend-request flow
Search/add/accept/decline/block friends are all plain REST
(`/api/social/friends/*`). Skipped in favor of a minimal read-only "Friends
Listening Now" card because a shared living-room screen showing your whole
social graph and incoming friend requests is a worse fit than a personal
phone — the room, not just the account holder, sees it. What shipped only
ever renders when a friend is actually playing something right now, and has
no way to add/manage anyone from the TV.

### Subscription management (auto-download, folder settings)
The subscription *feed* (new uploads from channels you follow) is built and
read-only. Creating/editing subscriptions, and especially their
auto-download-to-a-folder setting, depends on the local file library iOS has
that tvOS structurally doesn't — there's no folder to download into.

### iOS's on-device Lua smart-playlist / mood-playlist engines
`LuaSmartPlaylistEngine.swift` and `MoodPlaylistService.swift` both filter
over `LibraryManager.allSongs` (the on-device library scan) — not portable
to tvOS as-is. Used the bridge's separate, genuinely-server-side BPM-bucket
equivalent (`GET /user/music/smart-playlists`) instead, which produces the
same 4-mood-bucket shape from server-stored BPM. Not a port of the Lua rule
engine or its custom rule-builder UI — just the one fixed BPM-bucket
grouping the bridge already computes.

### Push notification registration (APNs)
No device push-token registration was added — tvOS has no APNs setup here.
The notification *inbox* (`GET /user/notifications`) is a separate, fully
decoupled plain-REST feature and was built; a notification only shows up
when the TV app is opened and polls, not as a push banner.

### Per-badge achievement detail sheets — shipped 2026-10-24
Was: the Stats screen showed the full badge catalog (title + icon + locked/
unlocked) but not iOS's tap-to-see-the-unlock-requirement detail sheet —
first-pass scope call, not a technical blocker. Now ported: each badge in
`TVStatsView.swift`'s grid is a focusable `Button` that presents a detail
sheet (icon, title, locked/unlocked state, the plain-language `requirement`
text, and the same live progress line iOS computes from `/user/achievements`
where the metric is known) — same content as `AchievementsView.badgeDetailSheet`,
tvOS-sized.

## 2026-12-07 feature set (iPhone only for now)

The Toolbox features landed on iPhone first. Their logic is in the Rust core
(explore/ytm.rs, dlcenter.rs, extras.rs, hooks.rs, versions.rs, chapters.rs,
romanize.rs, flowsort.rs, playlist_history.rs, party.rs, …), so a tvOS port is
SwiftUI screens only. Status per feature:

- **Possible, worth porting:** Explore (charts, moods, new releases, artist /
  album / playlist pages — streams only on TV), Release Radar, mix chapters in
  Now Playing (chapter strip + next/previous chapter on the remote), romanized /
  translated lyrics, Party Requests hosting (the QR code on a TV is the natural
  fit), Saved Queues, star ratings, Preview the Chorus for streams.
- **Possible, deliberately skipped:** Start & End points, Other Versions, Song
  Insights, Flow Sort, Playlist History & lock, Library filters, Tag editor,
  Export, Smart Offload, the conversion controls — they work on local files,
  and tvOS has no local file library.
- **Not possible:** Share to Lumisound (tvOS has no share extensions), the
  Download Center (no downloads on tvOS), Private Vault's Face ID (no
  biometrics on Apple TV), App Lock timer.

## 2026-12-18 feature set (iPhone only for now)

EQ Studio, LumiBoost 2.0, Sound Profiles, the Lumisound Engine page, My Profile,
Social, Sync Center and Download Settings landed on iPhone. Their logic is in the
Rust core (engine/studio.rs, eqstudio.rs, boostplus.rs, lumisys.rs, social2.rs,
sync2.rs, dlplus.rs, devprofile.rs), and the tvOS app links the same core, so
porting is SwiftUI screens only.

- **Possible, worth porting:** EQ Studio (focus-driven band editing; the engine
  stage is shared), Community EQ, Sound Profiles (they already sync to tvOS's
  account), LumiBoost band shares and presets, My Profile stats and Rewind,
  Social inbox / weekly challenge, Sync Center devices and restore points.
- **Possible, deliberately skipped:** hearing dose (no headphones at the TV's
  speakers — counted only on headphones anyway), speaker guard (no built-in
  speaker), Download Settings and download checks (no downloads on tvOS),
  account export/import (no Files app).
- **Not possible:** mic sweep measurement (Apple TV has no microphone input for
  apps), low-latency buffer control beyond what tvOS's audio session allows.
- Per-device tuning (devprofile.rs) already recognises Apple TV hardware as
  "unknown model" and falls back to the measured RAM and core counts.

---

## Where this fits in the bigger picture

Everything above was scoped against the round 1–4 build
that took tvOS from a ~1,500-line minimal client to a full-featured app:
core playback/library, Now Playing richness, discovery/smart features, and
social/account depth. See git log for `LumisoundTV` commits for the full
build history.
