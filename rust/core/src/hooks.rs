//! Hook Preview: where a song's chorus (its hook) is.
//!
//! The chorus is the part that comes back: the stretch whose harmony
//! (chroma) repeats elsewhere in the song most closely, weighted by how
//! loud it is compared with the rest of the song (choruses are usually the
//! fullest part). Among near-equal candidates the first one after the
//! intro wins, so a preview plays the first chorus. The start is snapped
//! to the beat grid when the song has one. Cached per file.
//!
//! Streams (search results) use YouTube's "most replayed" heatmap through
//! the bridge (`/api/hook`), else a third of the way in.

use crate::musicfeat::{self, Frames};
use crate::store;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const NS: &str = "hook_v1";
/// Length of a preview / the window that is scored.
pub const PREVIEW_SECS: f64 = 15.0;
const MAX_ANALYSE_SECS: f64 = 600.0;
/// Chroma blocks of ~0.56 s (3 hops).
const PER_BLOCK: usize = 3;

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct HookInfo {
    /// Where the hook starts (seconds).
    pub start: f64,
    /// Where a preview of it ends.
    pub end: f64,
    /// 0..1: how clearly the song repeats there (0 = a guess).
    pub confidence: f64,
}

fn guess(duration: f64) -> HookInfo {
    let d = if duration.is_finite() && duration > 0.0 { duration } else { 180.0 };
    let start = (d * 0.33).min((d - PREVIEW_SECS).max(0.0));
    HookInfo { start, end: (start + PREVIEW_SECS).min(d), confidence: 0.0 }
}

/// Finds the hook in mono PCM at `musicfeat::RATE`. `beats`: the song's
/// beat grid (seconds), empty when unknown.
pub fn find_in(pcm: &[i16], beats: &[f64]) -> Option<HookInfo> {
    let dur = pcm.len() as f64 / musicfeat::RATE as f64;
    if dur < 30.0 {
        return None;
    }
    let f = musicfeat::frames(pcm);
    let b = musicfeat::blocks(&f, PER_BLOCK);
    let block_secs = musicfeat::hop_secs() * PER_BLOCK as f64;
    let (start, conf) = best_window(&b, block_secs, dur)?;
    let start = snap(start, beats);
    Some(HookInfo { start, end: (start + PREVIEW_SECS).min(dur), confidence: conf })
}

fn best_window(b: &Frames, block_secs: f64, dur: f64) -> Option<(f64, f64)> {
    let n = b.chroma.len();
    let w = (PREVIEW_SECS / block_secs).round() as usize;
    let min_lag = (8.0 / block_secs) as usize;
    if n < w * 2 + min_lag {
        return None;
    }
    let silent: Vec<bool> = b.chroma.iter().map(|c| c.iter().all(|x| *x == 0.0)).collect();
    // rep[i]: how well the window starting at i matches the best other place.
    let mut rep = vec![0.0f32; n - w + 1];
    let max_lag = n - w;
    for lag in min_lag..=max_lag {
        // Diagonal similarity s[k] = cos(block k, block k + lag).
        let len = n - lag;
        let s: Vec<f32> = (0..len).map(|k| if silent[k] || silent[k + lag] { 0.0 } else { musicfeat::cos(&b.chroma[k], &b.chroma[k + lag]) }).collect();
        if len < w {
            continue;
        }
        let mut sum: f32 = s[..w].iter().sum();
        for i in 0..=len - w {
            if i > 0 {
                sum += s[i + w - 1] - s[i - 1];
            }
            let m = sum / w as f32;
            if m > rep[i] {
                rep[i] = m;
            }
            let j = i + lag;
            if j < rep.len() && m > rep[j] {
                rep[j] = m;
            }
        }
    }
    let loud = musicfeat::percentile(&b.rms, 0.95).max(1e-6);
    let mut energy_sum: f32 = b.rms[..w].iter().sum();
    let mut scores = Vec::with_capacity(rep.len());
    for i in 0..rep.len() {
        if i > 0 {
            energy_sum += b.rms[i + w - 1] - b.rms[i - 1];
        }
        let energy = (energy_sum / w as f32 / loud).min(1.0);
        let t = i as f64 * block_secs;
        // Not the intro, not the fade-out.
        let edge = if t < dur * 0.08 || t + PREVIEW_SECS > dur * 0.95 { 0.6 } else { 1.0 };
        let score = (0.65 * rep[i] + 0.35 * energy) * edge;
        scores.push(score);
    }
    let best = scores.iter().copied().fold(0.0f32, f32::max);
    if best <= 0.0 {
        return None;
    }
    // The first strong candidate after the intro (the first chorus).
    let first = scores
        .iter()
        .enumerate()
        .find(|(i, s)| **s >= best * 0.93 && (*i as f64 * block_secs) >= dur * 0.1)
        .or_else(|| scores.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)))?
        .0;
    let start = lift(&b.rms, first, w, loud);
    Some((start as f64 * block_secs, rep[first].clamp(0.0, 1.0) as f64))
}

/// A window that repeats also repeats a little early (the pre-chorus comes
/// back with the chorus): move to the clear energy lift where the chorus
/// kicks in, if there is one in the window's first half.
fn lift(rms: &[f32], first: usize, w: usize, loud: f32) -> usize {
    const SIDE: usize = 4;
    let lo = first.saturating_sub(2).max(SIDE);
    let hi = (first + w / 2).min(rms.len().saturating_sub(SIDE));
    let mean = |a: usize, b: usize| rms[a..b].iter().sum::<f32>() / (b - a) as f32;
    let mut best = (first, 0.0f32);
    for j in lo..hi {
        let rise = mean(j, j + SIDE) - mean(j - SIDE, j);
        if rise > best.1 {
            best = (j, rise);
        }
    }
    if best.1 > 0.15 * loud { best.0 } else { first }
}

fn snap(t: f64, beats: &[f64]) -> f64 {
    beats.iter().copied().filter(|b| (b - t).abs() <= 0.6).min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs())).unwrap_or(t).max(0.0)
}

fn cache_get(path: &str) -> Option<HookInfo> {
    store::load_shared::<HashMap<String, HookInfo>>(NS).get(path).copied()
}

fn cache_put(path: &str, h: HookInfo) {
    let mut m: HashMap<String, HookInfo> = store::load(NS);
    if m.len() > 5000 {
        m.clear();
    }
    m.insert(path.to_string(), h);
    store::save(NS, &m);
}

/// The cached hook of this file, never decodes.
#[uniffi::export]
pub fn hook_cached(path: String) -> Option<HookInfo> {
    cache_get(&path)
}

/// The hook of a library file (decodes up to 10 minutes on a cache miss;
/// call off the main thread). `pcm`: mono PCM at 11.025 kHz for formats
/// the core can't decode (AVFoundation fallback), else None.
#[uniffi::export]
pub fn hook_find(path: String, cache_dir: String, pcm: Option<Vec<i16>>) -> HookInfo {
    if let Some(h) = cache_get(&path) {
        return h;
    }
    let dur = crate::analysis::probe_duration(path.clone(), cache_dir.clone());
    let pcm = pcm.or_else(|| crate::analysis::decode_mono(path.clone(), cache_dir.clone(), musicfeat::RATE, 0.0, MAX_ANALYSE_SECS));
    let Some(pcm) = pcm else { return guess(dur) };
    let beats = crate::analysis::beat_grid_cached(path.clone()).unwrap_or_default();
    let h = find_in(&pcm, &beats).unwrap_or_else(|| guess(if dur > 0.0 { dur } else { pcm.len() as f64 / musicfeat::RATE as f64 }));
    cache_put(&path, h);
    h
}

/// Hook of a streamed song (YouTube "most replayed" via the bridge), else a
/// guess a third of the way in. `source_key`: "youtube:<id>" or a URL.
#[uniffi::export]
pub async fn hook_for_stream(source_key: String, duration: f64) -> HookInfo {
    let Some(id) = crate::crossdevice::source_key(&source_key).and_then(|k| k.strip_prefix("yt:").map(str::to_string)) else {
        return guess(duration);
    };
    let path = format!("/api/hook?id={}&duration={:.0}", urlencoding::encode(&id), duration.max(0.0));
    crate::on_rt(async move {
        match crate::bridge::call("GET", &path, None, 15.0).await {
            Ok((200, body)) => serde_json::from_slice::<HookInfo>(&body).unwrap_or_else(|_| guess(duration)),
            _ => guess(duration),
        }
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::musicfeat::testsig::song;

    #[test]
    fn finds_the_repeated_loud_section() {
        // intro (quiet), verse, CHORUS, verse2, CHORUS, bridge, CHORUS, outro
        let verse = |r: i32| (r, 18.0, 0.35f32);
        let chorus = (5, 16.0, 0.8f32);
        let pcm = song(&[(10, 12.0, 0.15), verse(0), verse(3), chorus, verse(0), verse(3), chorus, (8, 12.0, 0.4), chorus, (10, 10.0, 0.1)]);
        let h = find_in(&pcm, &[]).expect("hook");
        // First chorus starts at 12 + 36 = 48 s.
        assert!((h.start - 48.0).abs() < 3.0, "hook at {}", h.start);
        assert!(h.confidence > 0.5);
        assert!((h.end - h.start - PREVIEW_SECS).abs() < 0.01);
    }

    #[test]
    fn short_or_silent_input_falls_back() {
        assert!(find_in(&song(&[(0, 10.0, 0.5)]), &[]).is_none());
        assert!(find_in(&vec![0i16; 11025 * 60], &[]).is_none());
        let g = guess(200.0);
        assert!((g.start - 66.0).abs() < 0.01 && g.confidence == 0.0);
        assert_eq!(guess(10.0).start, 0.0);
    }

    #[test]
    fn snaps_to_a_near_beat() {
        assert_eq!(snap(10.2, &[9.0, 10.0, 11.0]), 10.0);
        assert_eq!(snap(10.2, &[8.0, 12.0]), 10.2);
    }
}
