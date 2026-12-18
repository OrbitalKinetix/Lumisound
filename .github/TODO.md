# .github — to do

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
