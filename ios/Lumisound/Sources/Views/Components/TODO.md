# ios/Lumisound/Sources/Views/Components — to do

## 2026-12-21 (branch `revamp-library-profile-2026-12-21`)
- [x] QuickMenuBar.swift: the centred top-bar quick menu (`ToolbarItem(placement: .principal)`), id `quickMenu`
- [x] LibraryScreenKit: `alphabeticalSections` / `indexLetter` call the core (`libindex.rs`)
- [ ] Use QuickMenuBar on any new screen with 3+ top-bar buttons

## 2026-12-18
- [x] PanningArtwork: slide slots from the core budget, phase from media time, frame-rate range per grant
- [x] ArtworkThumbnail: rows ≥ 28 pt slide again; SlidingCollage (2×2 sliding collage)
- [ ] Folder grid tiles: move the badge to an overlay so the tile can slide
- [ ] Pause slides during fast scroll flings

## 2026-12-20 — v2.0.0.90 Library stutter (fixed, from perf telemetry)
- Cause: a cover refused a slide slot retried from layout (`ensurePanning` → `restart` → `layoutSubviews` → refused → …), so every refused cover re-laid out its layer each frame; each slot freed by a row scrolling off also woke every waiting cover.
- Now: layout never asks for a slot. A cover asks once it has stayed on screen `panTiming().settleMs`; refused covers sit still until one coalesced "slot freed" wake (`wakeMs` after the last release) or a budget change.
- SlidingCollage waits 0.5 s and uses cached thumbnails first, so song rows decode first.
- Placeholder note glyph uses bucketed point sizes (each size was a CoreText font load on the main thread).
- To do: check the next perf telemetry (`ios_app_event_log` perf_window, mainThread stacks with CGColorSpaceCopyICCData / CGFontCreateWithPath) once v2.0.0.91 is on phones.
