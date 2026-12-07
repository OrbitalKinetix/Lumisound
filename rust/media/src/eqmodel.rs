//! LumiEQ Auto Selection, learned from the cloud library (2026-12-07).
//!
//! Auto EQ used to correct every measured track toward one shape: the
//! library's median ten-band spectrum. That pulled every recording toward
//! "average": a piano piece (30 dB darker up top than the median, by nature)
//! got its treble pushed, a bass-heavy remix got its bass cut, and a spoken
//! ASMR track got a sub-bass boost. On 5,153 measured cloud tracks, 41% of
//! music picks cut the bass and 0 of 105 spoken tracks got Spoken Word.
//!
//! The model learns the library's *tonal families* instead: k-means++ over
//! the measured spectra (same band weights as the matcher). Each family
//! keeps its centre and size, and the words in its tracks' titles vote on
//! what kind of music it is ("piano", "orchestral" → Concert Hall; "remix",
//! "phonk" → Pulse Club; "asmr", "podcast" → Spoken Word...). A track is
//! then corrected toward *its own family's* typical tone (blended with the
//! library's, by how clearly it belongs), and a family with a clear vote
//! lends its preset as the hint a genre tag would.
//!
//! Trained on the bridge by a background job that retrains itself as new
//! uploads get measured (`bridge/src/eqtrain.rs`); the apps download the
//! model (centres and vote counts only: no titles, no track ids). Checked
//! blind on held-out tracks (`core/tests/eq_model_train.rs`).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MODEL_VERSION: u32 = 1;
/// The matcher's band weights (`core` `engine::eq::SPECTRAL_WEIGHTS`): the
/// extreme bands vary most between masters and carry the least.
pub const BAND_WEIGHTS: [f64; 10] = [0.4, 0.7, 1.0, 1.0, 1.0, 1.0, 1.0, 0.9, 0.7, 0.4];
/// Fewer measured tracks than this: no model (the fixed default stands).
pub const MIN_TRACKS: usize = 300;
/// One family per this many tracks, between 4 and 12 families.
const TRACKS_PER_FAMILY: usize = 400;
const MIN_FAMILIES: usize = 4;
const MAX_FAMILIES: usize = 12;
const RESTARTS: usize = 6;
const ITERATIONS: usize = 60;
/// A family's vote counts when its top word has at least this many tracks
/// and this share of the family.
const MIN_VOTES: u32 = 5;
const MIN_VOTE_SHARE: f64 = 0.25;
/// ...and is this many times more common in the family than in the whole
/// library: a family lends a preset for what sets it *apart*. Without this a
/// library that is mostly one kind of music votes that kind everywhere.
const MIN_VOTE_LIFT: f64 = 1.5;
/// Smaller families than this share of the library don't move the target.
const MIN_FAMILY_SHARE: f64 = 0.02;
/// How far toward its family's centre a track that clearly belongs is
/// corrected (the rest is the library's own tone).
const FAMILY_PULL: f64 = 0.75;
/// Below this confidence a family lends no hint.
pub const HINT_CONFIDENCE: f64 = 0.25;

/// What a measured track is used for in training.
#[derive(Clone, Debug)]
pub struct Sample {
    pub profile: [f64; 10],
    pub title: String,
    pub artist: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Family {
    pub centre: [f64; 10],
    pub size: u32,
    /// Title-word votes (preset id → tracks).
    pub votes: BTreeMap<String, u32>,
    /// The preset this family lends as a hint, when its vote is clear.
    pub prior: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EqModel {
    pub version: u32,
    /// Bumped by the bridge on every retrain (the apps' cache key).
    #[serde(default)]
    pub revision: u64,
    /// Unix seconds.
    #[serde(default)]
    pub trained_at: f64,
    pub tracks: u32,
    pub median: [f64; 10],
    pub families: Vec<Family>,
}

/// Where one track sits in the model.
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub family: usize,
    /// 0-1: how much nearer its family than the next one.
    pub confidence: f64,
    /// What to correct toward: the family's centre blended with `base`.
    pub target: [f64; 10],
    /// The family's preset hint (only when confident).
    pub prior: Option<String>,
}

fn dist(a: &[f64; 10], b: &[f64; 10]) -> f64 {
    (0..10).map(|i| BAND_WEIGHTS[i] * (a[i] - b[i]).powi(2)).sum()
}

/// Words in a title/artist that say what kind of track it is (a preset id).
/// Shared by Auto EQ (a hint for one track) and training (a family's vote).
///
/// Whole words only ("ghost", "rocket" and "trapped" say nothing), and only
/// words about the *sound*: "OST", "soundtrack", "BGM" and "theme" say where
/// a track is from, not what it sounds like (game soundtracks are rock,
/// electronic and orchestral alike). Until 2026-12-07 they meant Concert
/// Hall, which on a soundtrack-heavy library made every family vote Concert
/// Hall (2,312 of 5,153 cloud tracks).
pub fn title_hint(title: &str, artist: &str) -> Option<&'static str> {
    let mut t = String::from(" ");
    for w in format!("{title} {artist}").to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        t.push_str(w);
        t.push(' ');
    }
    let has = |w: &[&str]| w.iter().any(|x| t.contains(&format!(" {x} ")));
    if has(&[
        "podcast", "podcasts", "audiobook", "episode", "interview", "sermon", "asmr", "f4a", "f4m", "m4f", "roleplay", "role play", "audio drama",
        "x listener", "audio rp", "lecture", "talk show",
    ]) {
        return Some("podcast_clarity");
    }
    if has(&["lofi", "lo fi", "chillhop", "study beats", "vaporwave"]) {
        return Some("warm_tape");
    }
    if has(&[
        "phonk", "nightcore", "edm", "remix", "remixed", "techno", "house music", "deep house", "tech house", "dubstep", "drum and bass", "dnb", "hardstyle", "trance",
    ]) {
        return Some("pulse_club");
    }
    if has(&["type beat", "freestyle", "rap", "drill", "trap", "808", "808s", "hip hop"]) {
        return Some("808_engine");
    }
    if has(&["piano", "orchestra", "orchestral", "symphony", "symphonic", "philharmonic", "concerto", "sonata", "string quartet", "original score"]) {
        return Some("concert_hall");
    }
    if has(&["acoustic", "unplugged", "guitar cover"]) {
        return Some("woodgrain");
    }
    if has(&["acapella", "a cappella", "vocals only", "choir"]) {
        return Some("vocal_spotlight");
    }
    if has(&["jazz", "blues", "bossa nova", "lounge"]) {
        return Some("late_lounge");
    }
    if has(&["metal", "rock", "punk", "hard rock", "heavy metal"]) {
        return Some("arena_rock");
    }
    None
}

/// Small deterministic generator (xorshift64*): the same library trains
/// the same model.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// k-means++ with restarts; returns (centres, assignment).
fn kmeans(xs: &[[f64; 10]], k: usize, rng: &mut Rng) -> (Vec<[f64; 10]>, Vec<usize>) {
    let mut best: Option<(f64, Vec<[f64; 10]>, Vec<usize>)> = None;
    for _ in 0..RESTARTS {
        let mut c: Vec<[f64; 10]> = vec![xs[rng.below(xs.len())]];
        let mut d: Vec<f64> = xs.iter().map(|x| dist(x, &c[0])).collect();
        while c.len() < k {
            let total: f64 = d.iter().sum();
            let mut r = rng.unit() * total;
            let mut pick = xs.len() - 1;
            for (i, di) in d.iter().enumerate() {
                r -= di;
                if r <= 0.0 {
                    pick = i;
                    break;
                }
            }
            c.push(xs[pick]);
            let last = *c.last().unwrap();
            for (i, x) in xs.iter().enumerate() {
                d[i] = d[i].min(dist(x, &last));
            }
        }
        let mut assign = vec![0usize; xs.len()];
        for _ in 0..ITERATIONS {
            let mut moved = false;
            for (i, x) in xs.iter().enumerate() {
                let j = (0..k).min_by(|&a, &b| dist(x, &c[a]).total_cmp(&dist(x, &c[b]))).unwrap();
                if assign[i] != j {
                    assign[i] = j;
                    moved = true;
                }
            }
            let mut sum = vec![[0.0f64; 10]; k];
            let mut n = vec![0usize; k];
            for (x, &j) in xs.iter().zip(&assign) {
                n[j] += 1;
                for b in 0..10 {
                    sum[j][b] += x[b];
                }
            }
            for j in 0..k {
                if n[j] > 0 {
                    for b in 0..10 {
                        c[j][b] = sum[j][b] / n[j] as f64;
                    }
                }
            }
            if !moved {
                break;
            }
        }
        let inertia: f64 = xs.iter().zip(&assign).map(|(x, &j)| dist(x, &c[j])).sum();
        if best.as_ref().is_none_or(|b| inertia < b.0) {
            best = Some((inertia, c, assign));
        }
    }
    let (_, c, a) = best.unwrap();
    (c, a)
}

fn median(xs: &[[f64; 10]]) -> [f64; 10] {
    let mut m = [0.0; 10];
    for (b, v) in m.iter_mut().enumerate() {
        let mut col: Vec<f64> = xs.iter().map(|x| x[b]).collect();
        col.sort_by(f64::total_cmp);
        let n = col.len();
        let mid = if n == 0 { 0.0 } else if n % 2 == 1 { col[n / 2] } else { (col[n / 2 - 1] + col[n / 2]) / 2.0 };
        *v = (mid * 100.0).round() / 100.0;
    }
    m
}

fn usable(p: &[f64; 10]) -> bool {
    p.iter().all(|v| v.is_finite() && v.abs() < 200.0)
}

/// Trains a model, or None with fewer than [`MIN_TRACKS`] usable tracks.
pub fn train(samples: &[Sample], seed: u64) -> Option<EqModel> {
    let samples: Vec<&Sample> = samples.iter().filter(|s| usable(&s.profile)).collect();
    if samples.len() < MIN_TRACKS {
        return None;
    }
    let xs: Vec<[f64; 10]> = samples.iter().map(|s| s.profile).collect();
    let k = (xs.len() / TRACKS_PER_FAMILY).clamp(MIN_FAMILIES, MAX_FAMILIES);
    let mut rng = Rng(seed | 1);
    let (centres, assign) = kmeans(&xs, k, &mut rng);
    let mut families: Vec<Family> = centres.iter().map(|c| Family { centre: *c, size: 0, votes: BTreeMap::new(), prior: None }).collect();
    for (s, &j) in samples.iter().zip(&assign) {
        families[j].size += 1;
        if let Some(h) = title_hint(&s.title, &s.artist) {
            *families[j].votes.entry(h.to_string()).or_default() += 1;
        }
    }
    let mut library: BTreeMap<String, u32> = BTreeMap::new();
    for f in &families {
        for (id, n) in &f.votes {
            *library.entry(id.clone()).or_default() += n;
        }
    }
    let total = xs.len() as f64;
    for f in &mut families {
        let size = f.size.max(1) as f64;
        let lift = |id: &str, n: u32| (n as f64 / size) / (library.get(id).copied().unwrap_or(n).max(1) as f64 / total);
        let top = f
            .votes
            .iter()
            .filter(|(id, n)| **n >= MIN_VOTES && **n as f64 >= MIN_VOTE_SHARE * size && lift(id, **n) >= MIN_VOTE_LIFT)
            .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)));
        f.prior = top.map(|(id, _)| id.clone());
        for v in &mut f.centre {
            *v = (*v * 100.0).round() / 100.0;
        }
    }
    families.retain(|f| f.size > 0);
    families.sort_by_key(|f| std::cmp::Reverse(f.size));
    Some(EqModel { version: MODEL_VERSION, revision: 0, trained_at: 0.0, tracks: xs.len() as u32, median: median(&xs), families })
}

impl EqModel {
    /// Usable by this code (known version, sane numbers).
    pub fn valid(&self) -> bool {
        self.version == MODEL_VERSION && self.families.len() >= 2 && usable(&self.median) && self.families.iter().all(|f| usable(&f.centre))
    }

    /// Where a measured track sits. `base`: the tone to blend with (the
    /// listener's own library median, else the model's).
    pub fn place(&self, profile: &[f64; 10], base: Option<&[f64; 10]>) -> Option<Placement> {
        if !self.valid() || !usable(profile) {
            return None;
        }
        let mut d: Vec<(usize, f64)> = self.families.iter().enumerate().map(|(i, f)| (i, dist(profile, &f.centre))).collect();
        d.sort_by(|a, b| a.1.total_cmp(&b.1));
        let (j, d0) = d[0];
        let d1 = d.get(1).map_or(d0, |x| x.1);
        let confidence = if d1 > 0.0 { ((d1 - d0) / d1 * 2.0).clamp(0.0, 1.0) } else { 0.0 };
        let f = &self.families[j];
        let base = base.copied().unwrap_or(self.median);
        let reliable = f.size as f64 >= MIN_FAMILY_SHARE * self.tracks as f64;
        let w = if reliable { FAMILY_PULL * confidence } else { 0.0 };
        let mut target = [0.0; 10];
        for b in 0..10 {
            target[b] = w * f.centre[b] + (1.0 - w) * base[b];
        }
        let prior = f.prior.clone().filter(|_| confidence >= HINT_CONFIDENCE);
        Some(Placement { family: j, confidence, target, prior })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three made-up families: dark (piano), bassy (remix), thin (spoken).
    fn library() -> Vec<Sample> {
        let mut rng = Rng(42);
        let mut out = Vec::new();
        let shapes: [([f64; 10], &str); 3] = [
            ([0.0, 10.0, 12.0, 12.0, 10.0, 0.0, -12.0, -26.0, -42.0, -55.0], "piano theme"),
            ([18.0, 20.0, 14.0, 8.0, 4.0, 0.0, 0.0, -5.0, -10.0, -16.0], "song remix"),
            ([-12.0, -4.0, 10.0, 14.0, 12.0, 6.0, 0.0, -8.0, -16.0, -26.0], "asmr roleplay"),
        ];
        for i in 0..450 {
            let (shape, words) = shapes[i % 3];
            let mut p = shape;
            for v in &mut p {
                *v += (rng.unit() - 0.5) * 4.0;
            }
            // A third of each family says what it is.
            let title = if i % 9 < 3 { format!("track {i} {words}") } else { format!("track {i}") };
            out.push(Sample { profile: p, title, artist: String::new() });
        }
        out
    }

    #[test]
    fn learns_families_and_their_votes() {
        let m = train(&library(), 7).expect("enough tracks");
        assert!(m.valid());
        assert_eq!(m.families.len(), MIN_FAMILIES, "450 tracks: the minimum number of families");
        let priors: Vec<String> = m.families.iter().filter_map(|f| f.prior.clone()).collect();
        for p in ["concert_hall", "pulse_club", "podcast_clarity"] {
            assert!(priors.iter().any(|x| x == p), "{p} learned: {priors:?}");
        }
        // Deterministic.
        assert_eq!(train(&library(), 7), Some(m.clone()));
        // Round trip.
        let back: EqModel = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
        assert_eq!(back, m);
    }

    #[test]
    fn a_word_every_family_shares_is_no_one_s_hint() {
        // Every track says "piano": no family stands out, so none lends it.
        let all: Vec<Sample> = library().into_iter().map(|mut s| {
            s.title = format!("{} piano", s.title);
            s
        }).collect();
        let m = train(&all, 7).unwrap();
        assert!(m.families.iter().all(|f| f.prior.as_deref() != Some("concert_hall")), "{:?}", m.families.iter().map(|f| &f.prior).collect::<Vec<_>>());
    }

    #[test]
    fn places_a_track_with_its_family() {
        let m = train(&library(), 7).unwrap();
        let piano = [1.0, 9.0, 12.0, 11.0, 10.0, 1.0, -12.0, -25.0, -41.0, -56.0];
        let p = m.place(&piano, None).unwrap();
        assert_eq!(p.prior.as_deref(), Some("concert_hall"));
        assert!(p.confidence > 0.5, "{}", p.confidence);
        // The target sits between the family's tone and the library's.
        let f = &m.families[p.family];
        assert!(p.target[9] < m.median[9] && p.target[9] > f.centre[9] - 1e-9);
        // Too few tracks, or nonsense input: nothing.
        assert!(train(&library()[..200], 7).is_none());
        assert!(m.place(&[f64::NAN; 10], None).is_none());
    }

    #[test]
    fn title_words() {
        assert_eq!(title_hint("[ASMR] a walk with you [F4A]", ""), Some("podcast_clarity"));
        assert_eq!(title_hint("Moonlight Sonata (Piano)", ""), Some("concert_hall"));
        // Where a track is from is not what it sounds like.
        assert_eq!(title_hint("Ascent - Sonic Frontiers [OST]", ""), None);
        assert_eq!(title_hint("Main Theme (BGM)", "Soundtrack"), None);
        // Whole words only.
        assert_eq!(title_hint("Ghost Rider", "Rocket Trapped"), None);
        assert_eq!(title_hint("Sonic Rock Mix", ""), Some("arena_rock"));
        assert_eq!(title_hint("Lo-Fi beats", ""), Some("warm_tape"));
        assert_eq!(title_hint("Debut EP", ""), None);
        assert_eq!(title_hint("song.m4a", ""), None);
        assert_eq!(title_hint("Song (Nightcore)", ""), Some("pulse_club"));
        assert_eq!(title_hint("Song", "Band"), None);
    }
}
