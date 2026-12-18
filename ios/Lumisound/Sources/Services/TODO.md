# ios/Lumisound/Sources/Services — to do

## 2026-12-18
- [x] PresenceService: heartbeat body built by the core (`presence_heartbeat`)
- [x] SoundLabService.apply → `SoundPlus.apply()` (EQ Studio + LumiBoost shares + low-latency buffer)
- [x] AudioPlayerManager+PositionTracking: 5 s `SoundPlus.tick` (hearing dose, engine watchdog)
- [x] FeatureTools DownloadCenterRunner: `download_completed` check before `dl_finish`
- [x] NetworkPathMonitor → `dl_network_note` (hotspot / Low Data pause)
- [x] AccountService/LiveUpdateService: device registration, vault key restore, sync2 pull, device_revoked sign-out
- [x] ArtworkService: image caches sized from the device budget
- [ ] Convert the rest of PresenceService (friends polling) to core calls
- [ ] Pass lyrics/chapters into `download_completed` (D6)
