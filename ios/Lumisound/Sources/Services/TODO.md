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

## 2026-12-20
- ArtworkService applies the device budget only when the cache size changes (it re-applied on every freed slide slot).
- ImageDownsampler redraws decoded thumbnails into one shared sRGB space (`displayReady`) on the decode thread; wide-gamut art keeps its own.
- `DeviceConditions.freeBytes` is cached (`FreeSpace`, refreshed on a utility queue once a minute; core `diskFreeBytes` statvfs until the first reading).
