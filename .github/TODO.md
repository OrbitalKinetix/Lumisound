# .github — to do

## 2026-12-21 — review gate (branch `revamp-library-profile-2026-12-21`)
- [x] auto-release.yml is dispatch-only (input `what`: ports / rpc / both). It no longer runs after every green
      "Build Platform Ports" on main or on rpc version pushes
- [x] build-ios.yml: a push to main still builds, but tagging + releasing only on dispatch with `release: true`
- [x] screenshots-ios.yml: `tests: revamp` and the interaction simulator (`sweep-library`, `sweep-tabs`, `sweep-all`;
      first device only, 180 min, findings in the job summary, published to `screenshots-<ref>-sweep`)
- Order before anything ships: branch → screenshots + sweep → reviewed in a Claude session → fixed + rerun →
  user OK → merge → dispatch build-ios (release=true) / auto-release
- [x] Secrets LUMI_TEST_USER / LUMI_TEST_PASSWORD set 2026-12-21 (test account `lumi_uitest`, admin limited to itself)

## Done (2026-12-07) — Mac runner fallback across three pools
- Every macOS job (`build-ios`, `build-platforms`, `release-ios`, `release-tvos`,
  `release-watchos`, `screenshots-ios`) picks its runner by attempt:
  1 → `macos-latest` (macOS 26 arm64, the busiest pool), 2 → `macos-15` (arm64),
  3+ → `macos-15-intel`. Each label is its own pool, so a rerun lands somewhere else.
- No Mac within ~15 min (job cancelled with 0 steps, or still queued): cancel and
  `gh run rerun <id>`; the rerun moves to the next pool. Reruns use the workflow file
  of the run's own commit, so this rotation applies to runs started after it landed.
- Each job selects the newest Xcode on the image (`Select Xcode` step), so all
  three images build the project.
- `screenshots-ios` also takes a `pool` input to start straight on one pool. On Intel
  it downloads ffmpeg (martin-riedl.de static build) and XcodeGen (GitHub release)
  instead of `brew install`: Homebrew has no Intel bottles any more, and building
  ffmpeg's dependencies from source used up the whole hour (2026-12-21).
- Intel also needed: `--no-format` on uniffi-bindgen (`ios/scripts/build-core.sh`; it ran
  swiftformat over the generated file for 49 min), the cargo cache keyed by `runner.arch`
  (Intel was restoring the arm target dir), and longer timeouts (150 min, sweeps 300).
  Runs with different `tests` no longer share a concurrency slot.
- `Select Xcode` (screenshots) picks the newest Xcode 26+ whose iOS Simulator SDK has an
  installed runtime: the Intel image's Xcode 26.3 had none. Falls back to
  `xcodebuild -downloadPlatform iOS`.
- That wasn't enough (Intel Xcode 26.3 still offered only "My Mac"), so a `Check iOS Simulator
  destination` step after XcodeGen tries each Xcode 26+ against `-showdestinations` and
  prints the ineligible reasons.
- Real cause: XcodeGen was symlinked into another folder, lost its SettingPresets, and
  generated Mac targets. It now runs from its own folder (2026-12-21).

- Proven on 2.0.0.86 (Intel fallback got Macs at once and built everything) and rolled
  out to Nyxframe, SwarmPanel and PixelBoost on 2026-12-08.

## Added (2026-12-18) — iPhone + Watch IPA
- `release-ios-watch.yml`: on every `ios/v*` tag (or by hand with the `tag` input) builds the
  watch app, waits for `Lumisound-<v>.ipa` from release-ios.yml, embeds the watch app in
  `Watch/`, re-signs ad-hoc (App Group on every part, checks version/bundle-id match) and
  uploads `Lumisound-Watch-<v>.ipa` to the same release. Normal IPA and AltStore source untouched.
- [ ] First on-device test (Apple Watch SE 2nd Gen, Sideloadly, free Apple ID). If the watch
      refuses the install, the profile lacks the watch's identifier: needs a paid cert
      (Signulous / dev account) with the watch registered.
- [ ] If it works, consider listing it in the AltStore source as a separate app entry.

## Open
- `macos-26-intel` exists too, but it isn't clear whether it's a standard (free) label
  or a larger runner; not used until checked.

## Added (2026-12-22)
- `screenshots-ios` `tests: sweep-playback`: playback + Live Activity check (see
  ios/Lumisound/UITests/TODO.md); part of `sweep-all`.

## 2026-12-22 — arm capacity
- GitHub annotated the arm jobs: "Due to capacity constraints, jobs targeting macOS arm64
  runners may experience longer queue times" and they were never acquired (73 min).
  Intel simulators can't keep up with the app (one accessibility snapshot of Home ~58 s).
  Added `macos-26` as a pool choice (separate arm image pool) to try instead.
