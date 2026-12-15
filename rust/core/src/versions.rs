//! Song Versions: the original, remixes, live, acoustic, sped-up, slowed,
//! nightcore, instrumental… of one song, grouped together.
//!
//! Grouping reads the title: what's left after the version words and the
//! usual YouTube noise ("Official Video", "Lyrics", "4K"…) is the song,
//! and songs by the same main artist with the same base title are one
//! group. A cover or remix by someone else joins the only group with its
//! base title. Manual links / unlinks (extras.rs) win over all of it.
//!
//! Switching versions keeps the place in the song: tempo-changed versions
//! (sped up, slowed, nightcore) scale the position by the length ratio;
//! others are aligned on the harmony (chroma) when both are library files,
//! else scaled.

use crate::extras;
use crate::musicfeat;
use std::collections::HashMap;
use std::sync::{LazyLock, RwLock};

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VersionKind {
    Original,
    Remix,
    Live,
    Acoustic,
    SpedUp,
    Slowed,
    Nightcore,
    Instrumental,
    Extended,
    RadioEdit,
    Remaster,
    Cover,
    Karaoke,
    Demo,
    LoFi,
    Other,
}

impl VersionKind {
    /// The tempo (and pitch) differ from the original.
    pub fn tempo_changed(self) -> bool {
        matches!(self, VersionKind::SpedUp | VersionKind::Slowed | VersionKind::Nightcore)
    }
    fn label(self) -> &'static str {
        match self {
            VersionKind::Original => "Original",
            VersionKind::Remix => "Remix",
            VersionKind::Live => "Live",
            VersionKind::Acoustic => "Acoustic",
            VersionKind::SpedUp => "Sped up",
            VersionKind::Slowed => "Slowed",
            VersionKind::Nightcore => "Nightcore",
            VersionKind::Instrumental => "Instrumental",
            VersionKind::Extended => "Extended",
            VersionKind::RadioEdit => "Radio edit",
            VersionKind::Remaster => "Remastered",
            VersionKind::Cover => "Cover",
            VersionKind::Karaoke => "Karaoke",
            VersionKind::Demo => "Demo",
            VersionKind::LoFi => "Lo-fi",
            VersionKind::Other => "Version",
        }
    }
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct VersionInfo {
    pub kind: VersionKind,
    /// "Remix", "Sped up", "Live" — or the title's own words ("Skrillex Remix").
    pub label: String,
    /// The song's base title, lowercased, without version words or noise.
    pub base: String,
}

/// Words in brackets / after a dash that are noise, not a version.
const NOISE: &[&str] = &[
    "official video", "official music video", "official audio", "official lyric video", "official visualizer", "official",
    "lyric video", "lyrics video", "lyrics", "lyric", "audio", "video", "music video", "visualizer", "visualiser", "mv", "m/v",
    "hd", "hq", "4k", "1080p", "720p", "full song", "explicit", "clean", "color coded lyrics", "with lyrics", "letra",
];

/// Version words, most specific first.
const KINDS: &[(&str, VersionKind)] = &[
    ("sped up", VersionKind::SpedUp),
    ("speed up", VersionKind::SpedUp),
    ("spedup", VersionKind::SpedUp),
    ("slowed + reverb", VersionKind::Slowed),
    ("slowed and reverb", VersionKind::Slowed),
    ("slowed & reverb", VersionKind::Slowed),
    ("slowed", VersionKind::Slowed),
    ("nightcore", VersionKind::Nightcore),
    ("instrumental", VersionKind::Instrumental),
    ("karaoke", VersionKind::Karaoke),
    ("a cappella", VersionKind::Acoustic),
    ("acapella", VersionKind::Acoustic),
    ("acoustic", VersionKind::Acoustic),
    ("unplugged", VersionKind::Acoustic),
    ("piano version", VersionKind::Acoustic),
    ("live", VersionKind::Live),
    ("extended mix", VersionKind::Extended),
    ("extended version", VersionKind::Extended),
    ("extended", VersionKind::Extended),
    ("radio edit", VersionKind::RadioEdit),
    ("radio version", VersionKind::RadioEdit),
    ("remastered", VersionKind::Remaster),
    ("remaster", VersionKind::Remaster),
    ("remix", VersionKind::Remix),
    ("rmx", VersionKind::Remix),
    ("bootleg", VersionKind::Remix),
    ("vip", VersionKind::Remix),
    ("flip", VersionKind::Remix),
    ("edit", VersionKind::Remix),
    ("mix", VersionKind::Remix),
    ("cover", VersionKind::Cover),
    ("demo", VersionKind::Demo),
    ("lofi", VersionKind::LoFi),
    ("lo-fi", VersionKind::LoFi),
    ("lo fi", VersionKind::LoFi),
    ("8d audio", VersionKind::Other),
    ("8d", VersionKind::Other),
    ("version", VersionKind::Other),
];

fn has_word(hay: &str, needle: &str) -> bool {
    let mut from = 0;
    while let Some(i) = hay[from..].find(needle) {
        let s = from + i;
        let e = s + needle.len();
        let ok_l = s == 0 || !hay[..s].chars().next_back().is_some_and(|c| c.is_alphanumeric());
        let ok_r = e == hay.len() || !hay[e..].chars().next().is_some_and(|c| c.is_alphanumeric());
        if ok_l && ok_r {
            return true;
        }
        from = e;
    }
    false
}

fn kind_of_part(part: &str) -> Option<VersionKind> {
    let p = part.trim().to_lowercase();
    KINDS.iter().find(|(w, _)| has_word(&p, w)).map(|(_, k)| *k)
}

fn is_noise(part: &str) -> bool {
    let p = part.trim().to_lowercase();
    p.is_empty() || NOISE.iter().any(|n| p == *n) || (p.starts_with("official") && p.len() < 30) || p.starts_with("feat") || p.starts_with("ft.") || p.starts_with("prod")
}

fn squash(s: &str) -> String {
    let lowered: String = s
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    lowered.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Splits "Title (A) [B] - C" into the head and its bracket / dash parts.
fn parts(title: &str) -> (String, Vec<String>) {
    let mut head = String::new();
    let mut extra = Vec::new();
    let mut depth = 0;
    let mut cur = String::new();
    for c in title.chars() {
        match c {
            '(' | '[' | '{' | '【' | '「' => {
                if depth == 0 {
                    head.push(' ');
                } else {
                    cur.push(c);
                }
                depth += 1;
            }
            ')' | ']' | '}' | '】' | '」' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    extra.push(std::mem::take(&mut cur));
                } else {
                    cur.push(c);
                }
            }
            _ if depth > 0 => cur.push(c),
            _ => head.push(c),
        }
    }
    // " - Live at X" / " – Remix" / " | Acoustic" tails.
    for sep in [" - ", " – ", " — ", " | ", " // "] {
        while let Some(i) = head.rfind(sep) {
            let tail = head[i + sep.len()..].to_string();
            if kind_of_part(&tail).is_some() || is_noise(&tail) {
                extra.push(tail);
                head.truncate(i);
            } else {
                break;
            }
        }
    }
    // "feat. X" in the title itself.
    let lower = head.to_lowercase();
    for f in [" feat. ", " feat ", " ft. ", " ft ", " featuring "] {
        if let Some(i) = lower.find(f) {
            head.truncate(i);
            break;
        }
    }
    (head.trim().to_string(), extra)
}

/// What kind of version a title is, and the song's base title.
#[uniffi::export]
pub fn version_info(title: String, artist: String) -> VersionInfo {
    let (mut head, extra) = parts(&title);
    // "Artist - Title" uploads: drop the artist prefix.
    let a = squash(&artist);
    if let Some((i, sep)) = [" - ", " – ", " — "].iter().find_map(|s| head.find(s).map(|i| (i, s.len()))) {
        let left = squash(&head[..i]);
        if !a.is_empty() && !left.is_empty() && (left == a || a.contains(&left) || left.contains(&a)) {
            head = head[i + sep..].trim().to_string();
        }
    }
    let mut kind = VersionKind::Original;
    let mut label = String::new();
    for p in &extra {
        if is_noise(p) && kind_of_part(p).is_none() {
            continue;
        }
        if let Some(k) = kind_of_part(p) {
            // The first real version word wins; "Remastered" yields to e.g. "Live".
            if kind == VersionKind::Original || kind == VersionKind::Remaster || kind == VersionKind::Other {
                kind = k;
                let p = p.trim();
                label = if p.chars().count() <= 40 { p.to_string() } else { k.label().to_string() };
            }
        }
    }
    if kind == VersionKind::Original && has_word(&squash(&artist), "nightcore") {
        kind = VersionKind::Nightcore;
        label = "Nightcore".into();
    }
    if label.is_empty() {
        label = kind.label().to_string();
    }
    VersionInfo { kind, label, base: squash(&head) }
}

fn main_artist(artist: &str) -> String {
    let a = artist.to_lowercase();
    let mut cut = a.len();
    for sep in [",", " & ", " x ", " feat", " ft.", " ft ", " and ", " with ", ";", "/"] {
        if let Some(i) = a.find(sep) {
            cut = cut.min(i);
        }
    }
    let a = squash(&a[..cut]);
    a.trim_end_matches(" topic").trim_end_matches(" vevo").trim().to_string()
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct VersionSong {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub duration: f64,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct VersionMember {
    pub song_id: String,
    pub kind: VersionKind,
    pub label: String,
    pub duration: f64,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct VersionGroup {
    pub id: String,
    pub base_title: String,
    pub members: Vec<VersionMember>,
}

struct Index {
    groups: Vec<VersionGroup>,
    by_song: HashMap<String, usize>,
}

static INDEX: LazyLock<RwLock<Index>> = LazyLock::new(|| RwLock::new(Index { groups: Vec::new(), by_song: HashMap::new() }));

fn order(k: VersionKind) -> u8 {
    match k {
        VersionKind::Original => 0,
        VersionKind::Remaster => 1,
        VersionKind::RadioEdit => 2,
        VersionKind::Extended => 3,
        VersionKind::Live => 4,
        VersionKind::Acoustic => 5,
        VersionKind::Remix => 6,
        _ => 7,
    }
}

/// Every group of 2+ versions in `songs`.
pub fn group(songs: &[VersionSong]) -> Vec<VersionGroup> {
    let infos: Vec<VersionInfo> = songs.iter().map(|s| version_info(s.title.clone(), s.artist.clone())).collect();
    let mut buckets: HashMap<String, Vec<usize>> = HashMap::new();
    let mut pending = Vec::new();
    for (i, s) in songs.iter().enumerate() {
        if infos[i].base.chars().count() < 2 {
            continue;
        }
        if let Some(g) = extras::version_override(&s.id) {
            if g.starts_with("solo:") {
                continue;
            }
            buckets.entry(g).or_default().push(i);
            continue;
        }
        let key = format!("{}\u{1}{}", main_artist(&s.artist), infos[i].base);
        buckets.entry(key).or_default().push(i);
        pending.push(i);
    }
    // Covers / remixes by another artist: join the only group with that title.
    let mut by_title: HashMap<&str, Vec<String>> = HashMap::new();
    for (k, v) in &buckets {
        if let Some((_, t)) = k.split_once('\u{1}') {
            if !v.is_empty() {
                by_title.entry(t).or_default().push(k.clone());
            }
        }
    }
    let mut moves = Vec::new();
    for i in pending {
        if infos[i].kind == VersionKind::Original {
            continue;
        }
        let own = format!("{}\u{1}{}", main_artist(&songs[i].artist), infos[i].base);
        if buckets.get(&own).is_some_and(|v| v.len() > 1) {
            continue;
        }
        if let Some(keys) = by_title.get(infos[i].base.as_str()) {
            let others: Vec<&String> = keys.iter().filter(|k| **k != own).collect();
            if others.len() == 1 {
                moves.push((i, own, others[0].clone()));
            }
        }
    }
    for (i, from, to) in moves {
        if let Some(v) = buckets.get_mut(&from) {
            v.retain(|x| *x != i);
        }
        buckets.entry(to).or_default().push(i);
    }
    let mut out: Vec<VersionGroup> = buckets
        .into_iter()
        .filter(|(_, v)| v.len() >= 2)
        .map(|(k, mut v)| {
            v.sort_by_key(|i| (order(infos[*i].kind), (songs[*i].duration * 10.0) as i64));
            VersionGroup {
                id: k,
                base_title: songs[v[0]].title.clone(),
                members: v
                    .into_iter()
                    .map(|i| VersionMember { song_id: songs[i].id.clone(), kind: infos[i].kind, label: infos[i].label.clone(), duration: songs[i].duration })
                    .collect(),
            }
        })
        .collect();
    out.sort_by_cached_key(|g| g.base_title.to_lowercase());
    out
}

/// Rebuild the versions index from the whole library (after a scan).
/// Returns how many groups there are.
#[uniffi::export]
pub fn versions_index_set(songs: Vec<VersionSong>) -> u32 {
    let groups = group(&songs);
    let mut by_song = HashMap::new();
    for (gi, g) in groups.iter().enumerate() {
        for m in &g.members {
            by_song.insert(m.song_id.clone(), gi);
        }
    }
    let n = groups.len() as u32;
    *INDEX.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Index { groups, by_song };
    n
}

/// The versions of this song (itself included), or empty when it has none.
#[uniffi::export]
pub fn versions_of(song_id: String) -> Vec<VersionMember> {
    let ix = INDEX.read().unwrap_or_else(std::sync::PoisonError::into_inner);
    ix.by_song.get(&song_id).map(|g| ix.groups[*g].members.clone()).unwrap_or_default()
}

/// All groups (Library → Versions).
#[uniffi::export]
pub fn versions_groups() -> Vec<VersionGroup> {
    INDEX.read().unwrap_or_else(std::sync::PoisonError::into_inner).groups.clone()
}

/// Where to start `to` so it continues from `position` in `from`, without
/// decoding (length ratio, clamped). Used for streams and as a fallback.
#[uniffi::export]
pub fn version_switch_position(position: f64, from_duration: f64, to_duration: f64) -> f64 {
    if !(position.is_finite() && from_duration > 0.0 && to_duration > 0.0) {
        return 0.0;
    }
    (position * to_duration / from_duration).clamp(0.0, (to_duration - 1.0).max(0.0))
}

/// Same moment in `to_path` as `position` in `from_path`, found by matching
/// 12 s of harmony around it (library files of the same tempo: live,
/// extended, radio edit, remaster…). None when no clear match; then use
/// `version_switch_position`. Decodes both files: call off the main thread.
#[uniffi::export]
pub fn version_align(from_path: String, to_path: String, position: f64, cache_dir: String) -> Option<f64> {
    const PROBE: f64 = 12.0;
    let start = (position - PROBE / 2.0).max(0.0);
    let a = crate::analysis::decode_mono(from_path, cache_dir.clone(), musicfeat::RATE, start, PROBE)?;
    let b = crate::analysis::decode_mono(to_path, cache_dir, musicfeat::RATE, 0.0, 900.0)?;
    let off = align_in(&a, &b)?;
    Some((off + (position - start)).max(0.0))
}

fn kind_in_index(song_id: &str) -> Option<VersionKind> {
    let ix = INDEX.read().unwrap_or_else(std::sync::PoisonError::into_inner);
    let g = ix.by_song.get(song_id)?;
    ix.groups[*g].members.iter().find(|m| m.song_id == song_id).map(|m| m.kind)
}

/// Where to start version `to_id` so it carries on from `position` in
/// `from_id`: the top when we're near the start; the length ratio when
/// either is sped up / slowed / nightcore (the same music at another
/// tempo) or when a file is missing; otherwise the harmony match
/// (`version_align`), falling back to the ratio. Decodes files: call off
/// the main thread.
#[uniffi::export]
#[allow(clippy::too_many_arguments)]
pub fn version_switch_to(
    from_id: String,
    to_id: String,
    position: f64,
    from_duration: f64,
    to_duration: f64,
    from_path: Option<String>,
    to_path: Option<String>,
    cache_dir: String,
) -> f64 {
    if !position.is_finite() || position < 5.0 {
        return 0.0;
    }
    let ratio = version_switch_position(position, from_duration, to_duration);
    let tempo = [&from_id, &to_id].iter().any(|id| kind_in_index(id).is_some_and(VersionKind::tempo_changed));
    if tempo {
        return ratio;
    }
    let exists = |p: &Option<String>| p.as_deref().is_some_and(|p| std::path::Path::new(p).is_file());
    if !(exists(&from_path) && exists(&to_path)) {
        return ratio;
    }
    let (Some(a), Some(b)) = (from_path, to_path) else { return ratio };
    match version_align(a, b, position, cache_dir) {
        Some(t) if to_duration <= 0.0 || t < to_duration - 1.0 => t,
        _ => ratio,
    }
}

/// Offset (seconds) in `b` where `a` fits best, if the match is clear.
pub fn align_in(a: &[i16], b: &[i16]) -> Option<f64> {
    let fa = musicfeat::frames(a);
    let fb = musicfeat::frames(b);
    let n = fa.chroma.len();
    if n < 8 || fb.chroma.len() < n {
        return None;
    }
    let voiced: Vec<usize> = (0..n).filter(|i| fa.chroma[*i].iter().any(|x| *x > 0.0)).collect();
    if voiced.len() < n / 2 {
        return None;
    }
    let mut scores = Vec::with_capacity(fb.chroma.len() - n + 1);
    for off in 0..=fb.chroma.len() - n {
        let s: f32 = voiced.iter().map(|i| musicfeat::cos(&fa.chroma[*i], &fb.chroma[off + i])).sum::<f32>() / voiced.len() as f32;
        scores.push(s);
    }
    let (best_i, best) = scores.iter().copied().enumerate().max_by(|x, y| x.1.total_cmp(&y.1))?;
    let mean = scores.iter().sum::<f32>() / scores.len() as f32;
    // Clear winner: high similarity and well above the song's average.
    (best > 0.85 && best - mean > 0.08).then(|| best_i as f64 * musicfeat::hop_secs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::musicfeat::testsig::song;

    fn vs(id: &str, title: &str, artist: &str, d: f64) -> VersionSong {
        VersionSong { id: id.into(), title: title.into(), artist: artist.into(), duration: d }
    }

    #[test]
    fn reads_version_words() {
        let k = |t: &str, a: &str| version_info(t.into(), a.into());
        assert_eq!(k("Blinding Lights (Sped Up)", "The Weeknd").kind, VersionKind::SpedUp);
        assert_eq!(k("Blinding Lights - slowed + reverb", "The Weeknd").kind, VersionKind::Slowed);
        assert_eq!(k("The Weeknd - Blinding Lights (Official Video)", "The Weeknd"), VersionInfo { kind: VersionKind::Original, label: "Original".into(), base: "blinding lights".into() });
        let r = k("Bangarang (Skrillex Remix) [Official Audio]", "Skrillex");
        assert_eq!((r.kind, r.label.as_str(), r.base.as_str()), (VersionKind::Remix, "Skrillex Remix", "bangarang"));
        assert_eq!(k("Hotel California (Live on MTV, 1994)", "Eagles").kind, VersionKind::Live);
        assert_eq!(k("Song feat. Someone (Acoustic)", "A").base, "song");
        // "Live" inside a word or a title is not a version.
        assert_eq!(k("Alive", "Sia").kind, VersionKind::Original);
        assert_eq!(k("Mixtape Intro", "X").kind, VersionKind::Original);
        assert_eq!(k("Song", "Nightcore Reality").kind, VersionKind::Nightcore);
        assert_eq!(k("Song (2011 Remaster)", "A").kind, VersionKind::Remaster);
    }

    #[test]
    fn groups_versions_and_covers() {
        let (_g, _d) = crate::store::test_store();
        let songs = vec![
            vs("1", "Blinding Lights", "The Weeknd", 200.0),
            vs("2", "Blinding Lights (Sped Up)", "The Weeknd", 160.0),
            vs("3", "The Weeknd - Blinding Lights (Official Video)", "The Weeknd - Topic", 203.0),
            vs("4", "Blinding Lights (Acoustic Cover)", "Some Singer", 190.0),
            vs("5", "Save Your Tears", "The Weeknd", 215.0),
            vs("6", "Intro", "Band A", 60.0),
            vs("7", "Intro", "Band B", 60.0),
        ];
        let g = group(&songs);
        assert_eq!(g.len(), 1, "{g:?}");
        let ids: Vec<&str> = g[0].members.iter().map(|m| m.song_id.as_str()).collect();
        assert_eq!(ids.len(), 4);
        assert_eq!(g[0].members[0].kind, VersionKind::Original);
        assert!(ids.contains(&"4"));
        assert_eq!(versions_index_set(songs), 1);
        assert_eq!(versions_of("2".into()).len(), 4);
        assert!(versions_of("5".into()).is_empty());
    }

    #[test]
    fn manual_links_win() {
        let (_g, _d) = crate::store::test_store();
        let songs = vec![vs("a.mp3", "Song", "X", 100.0), vs("b.mp3", "Song (Live)", "X", 120.0), vs("c.mp3", "Totally Different", "Y", 100.0)];
        extras::versions_unlink("b.mp3".into());
        assert!(group(&songs).is_empty());
        extras::versions_reset("b.mp3".into());
        extras::versions_link(vec!["a.mp3".into(), "c.mp3".into()]);
        let g = group(&songs);
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].members.len(), 2);
    }

    #[test]
    fn switch_to_uses_ratio_for_tempo_versions_and_missing_files() {
        let (_g, _d) = crate::store::test_store();
        versions_index_set(vec![vs("o", "Song", "X", 200.0), vs("s", "Song (Sped Up)", "X", 160.0), vs("l", "Song (Live)", "X", 240.0)]);
        // Near the start: from the top.
        assert_eq!(version_switch_to("o".into(), "s".into(), 3.0, 200.0, 160.0, None, None, String::new()), 0.0);
        // Sped up: the length ratio, even with files given.
        assert_eq!(version_switch_to("o".into(), "s".into(), 100.0, 200.0, 160.0, Some("/nope/a".into()), Some("/nope/b".into()), String::new()), 80.0);
        // No files (streams): the ratio.
        assert_eq!(version_switch_to("o".into(), "l".into(), 100.0, 200.0, 240.0, None, None, String::new()), 120.0);
    }

    #[test]
    fn switch_position() {
        assert_eq!(version_switch_position(100.0, 200.0, 160.0), 80.0);
        assert_eq!(version_switch_position(199.0, 200.0, 100.0), 99.0 - 0.5 + 0.5);
        assert_eq!(version_switch_position(f64::NAN, 200.0, 100.0), 0.0);
    }

    #[test]
    fn aligns_a_section_in_a_longer_version() {
        // "Extended": 20 s extra intro; the probe is the third section.
        let sections = [(0, 8.0, 0.5f32), (3, 8.0, 0.5), (7, 8.0, 0.5), (10, 8.0, 0.5), (5, 8.0, 0.5)];
        let orig = song(&sections);
        let mut ext_sections = vec![(2, 20.0, 0.3f32)];
        ext_sections.extend_from_slice(&sections);
        let ext = song(&ext_sections);
        let sr = musicfeat::RATE as usize;
        let probe = &orig[17 * sr..29 * sr];
        let off = align_in(probe, &ext).expect("aligned");
        assert!((off - 37.0).abs() < 1.0, "offset {off}");
    }
}
