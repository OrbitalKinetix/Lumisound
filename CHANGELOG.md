# Lumisound changelog

Every change to Lumisound adds a line here **in the same commit**, under
**Unreleased** (newest first). When a release is published on GitHub, Aria
posts the lines added since the previous release of that platform to the
Lumisound updates channel in Midnight Gravity Observatory, and a release notice
with where to get it in the releases channel. With no new lines she falls
back to the commit titles, so write them here.

- One line per change, written for users: what they will notice.
- Under `### Added`, `### Changed` or `### Fixed` (also `### Removed`, `### Security`).
- Limit a line to some platforms with a leading tag: `[iOS]`, `[tvOS]`, `[watchOS]`, `[RPC]`
  (untagged = every app platform; the desktop RPC app only gets `[RPC]` lines).
- Never reword or move a line once it has been released: Aria would post it again.

## Unreleased

### Added
- [iOS] EQ Studio (Settings → Sound → Advanced Sound Options): a 16-band equalizer that takes over from the basic Equalizer while it's on — shelves, peaks, low/high pass — each on both ears, one ear, the centre (mid) or the sides. Bands can be dynamic (they only act while that part of the song is loud), with undo/redo, presets and a live curve.
- [iOS] EQ Studio's headroom guard turns the curve's biggest boost down up front, so a boosted band never clips; Compare plays the original at the same loudness so louder never wins by accident.
- [iOS] EQ Studio reads and writes EqualizerAPO / AutoEQ parametric files and Wavelet GraphicEQ, and can shape the sound toward a target curve (Harman over-ear / in-ear, warm, bright) with a blend slider.
- [iOS] Measure your speaker or headphones with the mic: a sweep plays, Lumisound draws the response and can correct it toward a target.
- [iOS] Community EQ: publish your EQ, browse and rate other people's, or send one to a friend (it arrives in their Friends inbox).
- [iOS] Vocal focus in EQ Studio brings voices forward from the centre, and LumiBoost 2.0's transient restore gives drum hits back the attack that loud masters and boosting flatten.
- [iOS] LumiBoost 2.0 (Advanced Sound Options, the same boost as the Now Playing slider): choose how much of the boost goes to sub, bass, mids, presence and air, with a live meter per band, presets (Even, Clear voices, Bass lift, Car, Quiet night) and settings kept per output (headphones, speaker, Bluetooth, car) and synced to your other devices.
- [iOS] Hearing dose: LumiBoost tracks this week's listening level on headphones against the WHO safe amount, warns when you're close, and holds the boost back once you're over it.
- [iOS] The iPhone speaker gets a speaker guard while boosted: the lows are pulled back only when they'd rattle the speaker.
- [iOS] Sound Profiles: save Sound Lab, EQ Studio and LumiBoost together under a name (Gym, Late night…) and switch in one tap, on every device you sign in to.
- [iOS] Lumisound Engine page: live render load, dropouts, decoder speed, output rate and what the engine is doing to save power; a Low latency mode for playing along; and Self-repair, which re-checks downloaded Lumisound Audio files and downloads damaged ones again.
- [iOS] Settings → Downloads: a speed limit, pausing on a Personal Hotspot or in Low Data Mode, preferring the official audio over music videos, file-name templates for exports, and overnight downloads of new releases from Release Radar.
- [iOS] Every download is played through once to check it, measured (loudness, tempo, key, hook) and, for Lumisound Audio files, keeps its lyrics, chapters and analysis inside the file. Damaged downloads are retried automatically.
- [iOS] Downloads carry on where they stopped when the connection drops, instead of starting over.
- [iOS] Settings → Downloads lists the last 30 days of downloads.
- [iOS] Your profile: listening stats for the week, month, year or all time with Rewind one tap away, who sees each section (everyone, friends, close friends or only you, in Edit Profile → Privacy), a QR code to share your profile, and a guestbook you approve before it shows.
- [iOS] Close friends (Friends tab): choose them, show them more of your profile, and (if you turn it on) get alerted when they drop a song or open a room.
- [iOS] Friends tab: the inbox has song drops and shared EQs (long-press to mute or report), plus a weekly song challenge with voting, sharing streaks, and people you might know (opt in).
- [iOS] Sync Center (Settings → Account → Sync & Devices): what's waiting to sync, choose what syncs, see and sign out your devices, settle playlist conflicts (merge both, or keep either side), daily restore points for 30 days, and export or import everything as a zip.
- [iOS] Private data can be encrypted on your iPhone with a passphrase before it syncs; Lumisound can't read it.
- [watchOS] Every iOS release now also has a Lumisound-Watch IPA with the Apple Watch app inside: sideload it instead of the normal IPA, then install Lumisound on your watch from the Watch app on your iPhone (experimental).
- [RPC] Linux: installs as an OpenRC user service on OpenRC systems (Gentoo, Alpine, Artix), so it starts when you sign in and is restarted if it ever stops. systemd systems keep the systemd service.
- [iOS] Switching to another version of a song (remix, live, sped up…) while it plays carries on from the same point in the music.
- [iOS] Mix chapters now show on the Lock Screen Live Activity and widgets, and on your Discord status: the chapter playing is the main line, with the mix under it.
- [RPC] Long mixes with chapters show the chapter playing as the main line of the Discord card, with the mix and artist under it.
- [iOS] Saved queues can be renamed (long-press a queue).
- [iOS] Private Vault playlists: move playlists into the vault to hide them everywhere else while it's closed. They still sync to your account.
- [iOS] The Tag Editor can update the Cloud Library copy too, so your other devices and the web player show the new tags.
- [iOS] Lumisound Audio conversion keeps the original file for 7 days (or 3, 14, 30 days, or not at all), and you can restore any song to its original (Toolbox → Lumisound Audio Conversion).
- [iOS] Instant search: library results update with every letter you type, and a search you made in the last few minutes shows its YouTube results straight away.
- [iOS] Toolbox (Settings, Lumen's You tab and Strata's settings): one place for Explore, Release Radar, the Download Center, saved queues, parties, the tag editor and the other new tools. Upgrades to things Lumisound already had live where those things are, not in the Toolbox.
- [iOS] Explore: YouTube Music charts for 22 countries, moods & genres, new releases, and artist, album and playlist pages. Play anything, or download a whole album, playlist or an artist's top songs in one tap.
- [iOS] Search for artists, albums and playlists, not only songs (Explore → Search).
- [iOS] Release Radar: new albums and singles from the artists you play most, with a "New" badge for the past week.
- [iOS] Download Center: everything downloading or waiting, grouped by album or playlist, with pause, resume, "download next", retry all and cancel.
- [iOS] Download schedule: big batches can wait for Wi-Fi and charging, or for the night, with a cellular limit and how many download at once. A single song always starts straight away.
- [iOS] Download links from almost any music site, and share a link to Lumisound from any app with the new Share to Lumisound option. Playlists and albums download every song.
- [iOS] Preview the Chorus: hear 15 seconds of a song's best part from the song menu without touching your queue, or Play from the Chorus to start the song there.
- [iOS] Star ratings (Song Tools → Rate). Higher-rated songs come up more in shuffle and smart playlists.
- [iOS] Start & End Points: skip a song's long intro or outro every time it plays.
- [iOS] Other Versions: remixes, live takes, sped-up and acoustic cuts of the same song are grouped, with a quick way to switch.
- [iOS] Song Insights: tempo, key, loudness, dynamic range, an energy curve and a real-quality check that spots files upscaled from lower quality.
- [iOS] Mix chapters: long YouTube mixes show the current song under the progress bar, with next and previous chapter buttons. Paste a tracklist to add chapters to any long file.
- [iOS] Lyrics can show a romanized line (Japanese, Korean, Chinese, Russian and Greek) or a translation into your language under each line.
- [iOS] Saved Queues: keep a queue with your place in it and come back to it later.
- [iOS] Import a Tracklist: paste a list of songs or pick a screenshot, and get a playlist of what's in your library plus downloads for the rest.
- [iOS] Party Requests: guests scan a QR code with their phone camera and request songs from a web page, no app needed. Accept them one by one or add them automatically.
- [iOS] Flow Sort: reorder a playlist so each song leads smoothly into the next, by tempo, key and energy.
- [iOS] Playlist History: every change to a playlist is kept and can be restored, and playlists can be locked against changes.
- [iOS] Private Vault: songs you move there disappear from your library, search, widgets, Siri, Discord and listening activity until you open the vault with Face ID.
- [iOS] App Lock timer (lock right away or after 1 minute to 1 hour), a choice to hide Lumisound in the app switcher, and a "Lock Lumisound" Shortcuts action.
- [iOS] Filter Library by source, real quality, format, locked or not, on iPhone or cloud only, never played, added this week and rating, and save the result as a playlist.
- [iOS] Tag Editor: change tags for one song or many at once, with suggestions and cover art from MusicBrainz.
- [iOS] Export songs as the original file, FLAC or WAV, with tags and artwork; several songs export as one zip.
- [iOS] Smart Offload: songs you haven't played for a while and that are in your cloud library leave the iPhone to free space, and come back to the same playlists with one tap.
- [iOS] Lumisound Audio conversion can be paused or set to run only while charging; it waits when the battery is low or Low Power Mode is on, shows how long the rest will take, has a Convert a batch now button, and lists songs that didn't convert with Retry and Keep as is.
- Web Player: listen to your cloud library from any computer's browser at your server's /web address.
- [iOS] Auto EQ now learns from the cloud library: every measured upload teaches it the kinds of sound music falls into, and each song is tuned toward what music like it should sound like. A dark piano piece is no longer brightened and a bass-heavy remix no longer loses its bass. It retrains itself as new songs are uploaded, and Settings → Audio → Auto EQ shows what it has learned.
- [iOS] SponsorBlock: YouTube downloads now arrive without the skits, talking and story scenes many music videos open or close with, and without sponsor reads and subscribe reminders. The cut is lossless. Choose what to skip, or turn it off, in Settings → yt-dlp → SponsorBlock.
- [iOS] Streamed YouTube songs now jump past those same parts, with a short notice. Each part is skipped once, so scrubbing back into it plays it.
- [tvOS] Skip Non-Music Parts (Settings → Playback): streamed YouTube songs jump past music-video skits, sponsors and subscribe reminders.
- [iOS] Scrub from the Lock Screen and Dynamic Island: tap anywhere on the Live Activity's progress bar to jump there, or use the new 15-second back and forward buttons.
- [iOS] Your Audio Devices (Advanced Sound Options): every pair of earbuds, headphones, speaker and car you use, of any brand, is recognised and tuned on its own, with its own LumiBoost level, headphone correction and lyrics timing.
- [iOS] Headphone correction now knows 140 models, including Samsung Galaxy Buds, Sony, Bose, JBL, Soundcore, Jabra, Sennheiser, Nothing, Google Pixel Buds, OnePlus, Skullcandy and more.
- [iOS] Synced lyrics now wait for your Bluetooth delay, so the highlighted line matches what you hear.
- [iOS] Five new crossfade styles in Settings → Fade Style: Smooth S, Quick swap, Overlap, Out then in, and Swell, alongside Linear and Equal power.
- Lumisound on Discord (the desktop companion) can now be downloaded from the Apps page on gallery.xenusanimations.studio, and Settings → Discord on your computer downloads it from there too.
- [iOS] Settings → Discord on your computer now has the Mac download too.
- [RPC] Works with Serein and other third-party Discord apps, including Flatpak installs.

### Changed
- [iOS] VoiceOver reads the Now Playing position ("1:12 of 3:41") and moves it 15 seconds with a swipe; the mini player's song reads as one item, and its buttons say Play, Pause and Next.
- [iOS] Home is redone: one card at the top with the greeting, today's count and what's playing (with play/pause), a 2×2 grid of Shuffle All, Surprise Me, Hum to Search and Name That Tune, Quick Access as a compact grid that shows 8 shortcuts with Show all, and new section headers and filter bar.
- [iOS] Songs is redone: a header card with your song count, total time, Shuffle and Play, a sort chip and a List / 2 / 3 column switch, and cleaner letter headings.
- [iOS] Artists is redone: a header card with a random-artist button, sort and layout, a spotlight for your #1 artist with the rest of your top 10 beside it, and flat rows.
- [iOS] Your profile is redone: a full-width cover with your picture, name and buttons over it, stat tiles, and Showcase, Listening and Wall as sections of one page with a bar to jump between them. Your own profile shows your listening stats and guestbook approvals right there.
- [iOS] The buttons at the top of Library, Folders and playlists sit together in the middle of the top bar. Duplicate buttons (a second + and sort) are gone, and the Folders layout switch is in that menu.
- [iOS] Customize Home moved from the top bar into Home's top card.
- [iOS] Signed out, the Profile tab asks you to sign in instead of showing a spinner that never stops.
- [iOS] The Admin Dashboard entry follows what the server says about your account, instead of one account written into the app.
- [iOS] Upgrades moved out of the Toolbox to the features they upgrade: EQ Studio, LumiBoost 2.0 and the Lumisound Engine are in Advanced Sound Options, Download Settings in Settings → Downloads, profile extras on your profile and in Edit Profile, the challenge, streaks and close friends on the Friends tab, and Sync Center under Account (it replaces Backup History and Active Sessions there). Strata's settings link to them too.
- [iOS] Album artwork slides again everywhere it's shown — song rows, collages, the library hub and folder covers — tuned per iPhone so scrolling stays smooth at 60 Hz (fewer slides at once on older models, in Low Power Mode, when hot or low on battery).
- [iOS] Lumisound tunes itself to your iPhone model: image memory, how far ahead songs are decoded, resampler quality, parallel downloads and conversions, and how often it syncs now follow the chip, RAM, heat and battery.
- [iOS] Your listening status for friends is now built by the app's core: songs in the Private Vault never leave the phone.
- YouTube songs take much less of the server's CPU and memory to start: the bridge keeps YouTube's prepared player script and reuses it instead of rebuilding it for every song.
- Starting YouTube songs uses less memory on the server, leaving more room for everything else.
- Songs with no cover art stop being looked up again every few minutes; the app checks less and less often, which saves data and battery.
- One person downloading a huge batch no longer holds up everyone else's downloads.
- [iOS] Lumisound Audio conversion waits when the iPhone has less than 1.5 GB free, instead of filling it up.
- Songs uploaded to the cloud are converted to Lumisound Audio on the server too.
- [iOS] LumiSpace rooms and crossfeed now turn themselves off on speakers, car kits and TVs, and come back on headphones.
- [iOS] Bug reports now include your audio output, network, storage, battery and heat, and the last 40 steps in the app with times.
- [iOS] The Help & Feature Guide now covers LumiBoost 2.0, fade styles, Advanced Sound Options, Your Audio Devices and what a bug report sends.
- [iOS] The developer name in AltStore and SideStore is now Voxellic.
- [iOS] LumiBoost holds back much less: loud-mastered songs no longer get their boost cut twice when ReplayGain is on, and drum hits no longer pull the boost down on dynamic songs.
- [iOS] Auto EQ no longer falls back to Warm Tape, Woodgrain or Reference on songs where they don't fit. Warm Tape and Woodgrain now need a lo-fi or acoustic genre or title, and songs that are already balanced get Lumi Signature.
- [iOS] Smart Crossfade blends now use your chosen fade style too.
- [RPC] "Update available" notices now link to the download on the Xenus apps site, and keep working when the GitHub repository is private.

### Fixed
- [iOS] Selecting songs in the Library or a folder: the bar with Add to Playlist, Delete and Cancel no longer hides behind the tab bar.
- Your profile's listening stats (minutes, plays, artists, days) show your numbers again instead of "–".
- [iOS] Fixed a rare crash right at launch while the system audio engine was being set up; it's now only set up when something actually plays through it.
- [iOS] Choice pickers (like Your ears in Advanced Sound) now respond to a tap anywhere on an option, not just on its text.
- [iOS] Signing in no longer gets undone a moment later by an older request that was still finishing ("Your session expired" right after logging in).
- [iOS] If your saved sign-in can't be read, Lumisound no longer looks signed in while your profile, friends and sync quietly fail ("This profile isn't available"); it asks you to sign in again. A sign-in the device can't save now still lasts until you close the app.
- [iOS] Profiles: once you scroll past the banner, the top bar gets its background back, so the page no longer runs under the clock.
- Artists without a photo show their initial again instead of a grey silhouette picture.
- [iOS] The Folders layout menu and the Songs sort menu no longer show an empty row with only a checkmark; the chosen option is ticked in its own row.
- [iOS] Folders in three columns no longer run into each other right after switching layout.
- [iOS] Home's Mixes For You leaves out mixes that have no songs yet, instead of showing a "0 songs" card.
- [iOS] The Account page no longer says "Session expired" while you're signed in, when a request started just before signing in again; it's retried with the new sign-in.
- [iOS] VoiceOver reads Now Playing's Artwork / Lyrics switch by name and says which one is selected.
- [iOS] Your listening on your profile shows "…" while its numbers load, and "–" only when they couldn't be loaded.
- [iOS] Right after signing in, your profile's listening stats, guestbook and other social extras load straight away instead of only after something had been streamed.
- [iOS] The Log Out confirmation now pops up from the Log Out button instead of pointing at the stats card.
- [iOS] Songs no longer opens empty when Lumisound starts on it while your library is still loading.
- [iOS] EQ Studio and the basic Equalizer no longer play at the same time (they stacked). Turning EQ Studio off brings the basic one back.
- [iOS] LumiBoost 2.0 and the Now Playing LumiBoost slider are one setting: they no longer keep two different amounts, and the hearing-dose limit holds back both.
- [iOS] Transient restore and the speaker guard are set in one place (LumiBoost 2.0) instead of two that could disagree.
- [iOS] Your profile's Share now playing and guestbook switches and the new per-section privacy levels stay in step.
- [iOS] Artists' A–Z index lists letters in order, groups accented names under their letter (É under E) and files "The Beatles" under B.
- [iOS] Scrolling and opening pages no longer freeze or stutter while song artwork is still loading: covers waiting their turn to slide no longer redraw every frame.
- [iOS] Artwork appears faster in long lists: song rows load before the sliding album and folder collages, and new covers no longer cost a colour-profile copy each as they reach the screen.
- [iOS] Fixed brief freezes when Lumisound checked free storage space.
- Skipping ahead in songs saved from YouTube now lands on the exact spot (it could be a millisecond off, which threw off beat matching and mixes).
- YouTube songs fail less often: the server renews its YouTube sign-in by itself again.
- [RPC] If it starts with your computer before you've signed in, it now waits and starts by itself once you sign in, instead of stopping.
- New accounts can play songs that YouTube's bot check used to block in their first two weeks.
- After a rare internal error the app keeps working instead of failing again on every tap until it is restarted.
- [iOS] Songs from Explore and YouTube search play again instead of every one being skipped (a YouTube downloader update on the server broke them).
- [iOS] Explore: artist pictures and chart covers stay inside their own tile instead of overlapping the next one.
- [iOS] Auto EQ no longer gives every soundtrack Concert Hall: songs with OST, BGM or Theme in the title are tuned by how they sound, and Concert Hall is kept for orchestral and piano pieces. Title words now count only as whole words, so "Ghost" or "Rocket" no longer read as soundtrack or rock.
- [iOS] Auto EQ now picks Spoken Word for podcasts, audiobooks and ASMR in your library. Before, it couldn't once a track had been measured.
- [iOS] Auto EQ cuts the bass far less often: only when a song really has too much of it.
- [iOS] The Live Activity no longer shows up twice (or more) on the Lock Screen: leftover and duplicate cards are closed, including ones from before the app was restarted.
- [iOS] The Live Activity now keeps up with the app: it changes track, play/pause and progress with the music again, also in the background and after crossfades and Smart Crossfade blends.
- [iOS] Closing Lumisound from the app switcher now removes its Live Activity, and a card you swipe away stays away until the next song.
- [iOS] Auto EQ no longer switches to Reference when it can't place a song; it uses Lumi Signature instead.
- [iOS] Bug reports reach us again, now with their activity log and device details.
- [iOS] Auto EQ no longer cuts the bass on nearly every song, or a little more each time. Its live check now compares against how music normally sounds, and "Auto EQ learns from you" now learns only from your own changes. What it had learned so far is reset once, because it had picked up those cuts.
- [iOS] "Stop tracking" on a tracked playlist now sticks. Syncing no longer brings the playlist back, it is removed on your other devices too, and a download pass already running stops on it.
- [RPC] Your Discord status no longer flips between "Lumisound" and the song's name.
- [RPC] Long song titles in Japanese, Korean and other non-Latin scripts no longer hide your Discord card.
- [iOS] The Lock Screen Live Activity no longer stays a song behind when iOS drops a track change in the background: it keeps retrying for a few minutes, and recovers by itself if an update gets stuck.
- [iOS] Smart Crossfade no longer misses a blend (and pauses briefly between songs) when you change sound settings just before a track ends.
- A bad audio setting or a glitch in the sound effects can no longer leave playback silent until the app is restarted.
- [iOS] Auto EQ no longer adds bass to a song it measured while paused.
