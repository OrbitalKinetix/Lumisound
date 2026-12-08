//! Flow Sort: reorder a playlist like a DJ set. Neighbouring songs should
//! be close in tempo (half / double time counts) and in compatible keys
//! (Camelot wheel), and the energy should follow a shape: a warm-up that
//! builds to a peak and winds down (Arc), a steady climb (Rise), or as
//! even as possible (Smooth). Greedy construction, then 2-opt passes.

use std::collections::HashSet;

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlowShape {
    Arc,
    Rise,
    Smooth,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct FlowSong {
    pub id: String,
    pub bpm: Option<f64>,
    /// "8A" / "8B" or a key name like "A minor".
    pub key: Option<String>,
    /// 0..1 (loudness / intensity); None = unknown.
    pub energy: Option<f64>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct FlowResult {
    pub order: Vec<String>,
    /// 0..100: how smooth the transitions are before and after.
    pub smoothness_before: f64,
    pub smoothness_after: f64,
    /// Songs with tempo and key known (the rest are placed by energy only).
    pub analysed: u32,
}

fn camelot_of(k: &str) -> Option<(u8, bool)> {
    let k = k.trim();
    let code = if k.len() <= 3 && k.ends_with(['A', 'B', 'a', 'b']) {
        k.to_uppercase()
    } else {
        lumisound_media::analysis::camelot(Some(k))?.to_string()
    };
    let (n, l) = code.split_at(code.len() - 1);
    Some((n.parse().ok().filter(|n| (1..=12).contains(n))?, l == "B"))
}

fn key_cost(a: Option<(u8, bool)>, b: Option<(u8, bool)>) -> f64 {
    let (Some((na, ma)), Some((nb, mb))) = (a, b) else { return 0.45 };
    let d = ((na as i32 - nb as i32).rem_euclid(12)).min((nb as i32 - na as i32).rem_euclid(12));
    match (d, ma == mb) {
        (0, true) => 0.0,
        (0, false) | (1, true) => 0.25,
        (2, true) => 0.6,
        _ => 1.0,
    }
}

fn tempo_cost(a: Option<f64>, b: Option<f64>) -> f64 {
    let (Some(a), Some(b)) = (a.filter(|x| *x > 30.0), b.filter(|x| *x > 30.0)) else { return 0.45 };
    let r = [b, b * 2.0, b / 2.0].iter().map(|x| (a / x).ln().abs()).fold(f64::MAX, f64::min);
    // ~6% apart is free (pitch-safe nudge), 25% is the worst.
    ((r - 0.06) / 0.17).clamp(0.0, 1.0)
}

fn target(shape: FlowShape, pos: f64) -> Option<f64> {
    match shape {
        FlowShape::Arc => Some(if pos < 0.7 { 0.25 + 0.75 * (pos / 0.7) } else { 1.0 - 0.6 * ((pos - 0.7) / 0.3) }),
        FlowShape::Rise => Some(0.2 + 0.8 * pos),
        FlowShape::Smooth => None,
    }
}

struct Prep {
    bpm: Option<f64>,
    key: Option<(u8, bool)>,
    energy: f64,
}

fn edge(a: &Prep, b: &Prep) -> f64 {
    0.45 * tempo_cost(a.bpm, b.bpm) + 0.35 * key_cost(a.key, b.key) + 0.2 * (a.energy - b.energy).abs()
}

fn total(order: &[usize], p: &[Prep], shape: FlowShape) -> f64 {
    let n = order.len();
    let mut c: f64 = order.windows(2).map(|w| edge(&p[w[0]], &p[w[1]])).sum();
    for (i, s) in order.iter().enumerate() {
        if let Some(t) = target(shape, if n > 1 { i as f64 / (n - 1) as f64 } else { 0.0 }) {
            c += 0.5 * (p[*s].energy - t).abs();
        }
    }
    c
}

fn smoothness(order: &[usize], p: &[Prep]) -> f64 {
    if order.len() < 2 {
        return 100.0;
    }
    let mean = order.windows(2).map(|w| edge(&p[w[0]], &p[w[1]])).sum::<f64>() / (order.len() - 1) as f64;
    ((1.0 - mean) * 100.0).clamp(0.0, 100.0).round()
}

/// The playlist in DJ order. Unknown tempo / key / energy count as neutral.
#[uniffi::export]
pub fn flow_sort(songs: Vec<FlowSong>, shape: FlowShape) -> FlowResult {
    let n = songs.len();
    let energies: Vec<f64> = songs.iter().filter_map(|s| s.energy).collect();
    let (lo, hi) = energies.iter().fold((f64::MAX, f64::MIN), |(l, h), e| (l.min(*e), h.max(*e)));
    let norm = |e: Option<f64>| match e {
        Some(e) if hi > lo => (e - lo) / (hi - lo),
        _ => 0.5,
    };
    let p: Vec<Prep> = songs.iter().map(|s| Prep { bpm: s.bpm, key: s.key.as_deref().and_then(camelot_of), energy: norm(s.energy) }).collect();
    let analysed = p.iter().filter(|x| x.bpm.is_some() && x.key.is_some()).count() as u32;
    let original: Vec<usize> = (0..n).collect();
    if n < 3 {
        let s = smoothness(&original, &p);
        return FlowResult { order: songs.into_iter().map(|s| s.id).collect(), smoothness_before: s, smoothness_after: s, analysed };
    }
    // Greedy: start from the calmest song (Arc / Rise) or the first one.
    let start = match shape {
        FlowShape::Smooth => 0,
        _ => (0..n).min_by(|a, b| p[*a].energy.total_cmp(&p[*b].energy)).unwrap_or(0),
    };
    let mut order = vec![start];
    let mut left: HashSet<usize> = (0..n).filter(|i| *i != start).collect();
    while !left.is_empty() {
        let pos = order.len() as f64 / (n - 1) as f64;
        let last = *order.last().unwrap();
        let next = *left
            .iter()
            .min_by(|a, b| {
                let ca = edge(&p[last], &p[**a]) + target(shape, pos).map_or(0.0, |t| 0.5 * (p[**a].energy - t).abs());
                let cb = edge(&p[last], &p[**b]) + target(shape, pos).map_or(0.0, |t| 0.5 * (p[**b].energy - t).abs());
                ca.total_cmp(&cb).then(a.cmp(b))
            })
            .unwrap();
        left.remove(&next);
        order.push(next);
    }
    // 2-opt (segment reversal) until no gain, bounded for big playlists.
    let mut best = total(&order, &p, shape);
    let passes = if n > 600 { 0 } else if n > 250 { 1 } else { 8 };
    for _ in 0..passes {
        let mut improved = false;
        for i in 1..n - 1 {
            for j in i + 1..n {
                order[i..=j].reverse();
                let c = total(&order, &p, shape);
                if c + 1e-9 < best {
                    best = c;
                    improved = true;
                } else {
                    order[i..=j].reverse();
                }
            }
        }
        if !improved {
            break;
        }
    }
    FlowResult {
        smoothness_before: smoothness(&original, &p),
        smoothness_after: smoothness(&order, &p),
        order: order.into_iter().map(|i| songs[i].id.clone()).collect(),
        analysed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(id: &str, bpm: f64, key: &str, e: f64) -> FlowSong {
        FlowSong { id: id.into(), bpm: Some(bpm), key: Some(key.into()), energy: Some(e) }
    }

    #[test]
    fn keys_and_tempos() {
        assert_eq!(camelot_of("8A"), Some((8, false)));
        assert_eq!(camelot_of("12b"), Some((12, true)));
        assert!(camelot_of("A minor").is_some());
        assert_eq!(key_cost(Some((8, false)), Some((9, false))), 0.25);
        assert_eq!(key_cost(Some((12, true)), Some((1, true))), 0.25);
        assert_eq!(key_cost(Some((8, false)), Some((2, true))), 1.0);
        assert_eq!(tempo_cost(Some(124.0), Some(126.0)), 0.0);
        assert_eq!(tempo_cost(Some(70.0), Some(140.0)), 0.0);
        assert_eq!(tempo_cost(Some(90.0), Some(128.0)), 1.0);
    }

    #[test]
    fn sorting_improves_a_jumbled_set() {
        let songs = vec![
            s("fast-loud", 128.0, "8A", 0.95),
            s("slow-calm", 90.0, "3B", 0.1),
            s("mid", 110.0, "5A", 0.5),
            s("fast2", 126.0, "9A", 0.85),
            s("slow2", 92.0, "4B", 0.2),
            s("mid2", 112.0, "6A", 0.6),
            s("peak", 127.0, "8A", 1.0),
            s("cool", 100.0, "7A", 0.35),
        ];
        let r = flow_sort(songs.clone(), FlowShape::Arc);
        assert_eq!(r.order.len(), 8);
        assert_eq!(r.order.iter().collect::<HashSet<_>>().len(), 8);
        assert!(r.smoothness_after > r.smoothness_before, "{r:?}");
        assert_eq!(r.analysed, 8);
        // Arc starts calm.
        assert!(r.order[0].starts_with("slow"));
        let rise = flow_sort(songs, FlowShape::Rise);
        assert!(["peak", "fast-loud", "fast2"].contains(&rise.order[7].as_str()), "{rise:?}");
    }

    #[test]
    fn tiny_and_unknown() {
        let r = flow_sort(vec![FlowSong { id: "a".into(), bpm: None, key: None, energy: None }], FlowShape::Arc);
        assert_eq!(r.order, vec!["a".to_string()]);
        let many: Vec<FlowSong> = (0..40).map(|i| FlowSong { id: i.to_string(), bpm: None, key: None, energy: None }).collect();
        assert_eq!(flow_sort(many, FlowShape::Smooth).order.len(), 40);
    }
}
