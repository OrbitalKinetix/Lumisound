
## Mac runner retry + release when green (2026-12-22)
- GitHub's Mac runners refused every job from ~15:45 UTC on 2026-12-22 ("not acquired").
  `.github/workflows/mac-runner-retry.yml` (free Linux job) keeps each test set of iOS
  Screenshots queued on every Mac pool, cancels the extra copies once one starts, requeues
  refused ones, and re-dispatches itself before the 6 h limit (gives up after 48 h).
- Review gate: it can merge + release ONLY with `release_when_green=true`, which the user
  asked for on 2026-12-22 for revamp-library-profile-2026-12-21 ("if everything comes back
  green, push a release out automatically"). Green = the newest run of every test set
  (revamp, sweep-library, sweep-tabs, sweep-playback) passed on the branch's current commit.
  Then: merge into main, Build iOS IPA (release=true → tag + Release iOS IPA), Auto release
  (ports). Anything else: nothing ships; review in a Claude session. Default is false.
- [ ] After an automatic release: download the IPA from the release and check signing +
  App Group entitlements (codesign) and the AltStore source, as the global rules ask.
- 2026-12-23: retry job slowed at the Nyxframe session's request (98 dispatches in 6 h only
  competed for the org's few Macs): Intel pool only, at most 2 waiting runs, a test set is
  requeued at most every 20 min (`requeue_minutes`).
- 2026-12-24: sessions closed. Retry job 51626465420 (release_when_green, 7 days) runs on its
  own; if it releases, a later session still has to: verify the IPA's signatures/App Groups,
  check the AltStore source, and set the repo back to private (after checking hosthub).
  Open: Intel snapshot timeouts (Toolbox, Sound Options) can keep it from ever being green.
