# ios/LumisoundShare — to do

"Share to Lumisound" extension (`com.lumisound.ios.share`). Deliberately tiny: no Rust core inside.
It writes the shared URL/text to `<App Group>/ShareInbox/<ms>-<id>.txt`; the app drains the inbox on
launch and on every return (`DownloadCenterRunner.drainShareInbox` → core `share_inbox_drain`, which
classifies the link and drops duplicates) and queues it in the Download Center.

Signing: ad-hoc with `scripts/adhoc/AppGroup.adhoc.entitlements` (App Group only) via
`scripts/adhoc-sign.sh`; the release workflow checks every `.appex` for the App Group.

## Ideas
- Pick a playlist to download into from the share sheet.
