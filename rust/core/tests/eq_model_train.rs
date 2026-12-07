//! LumiEQ Auto Selection: blind check of the learned model (run by hand,
//! ignored in CI; the export holds listeners' titles, keep it out of the repo):
//! `LUMI_EQ_TRACKS=<tsv> cargo test -p lumisound-core --release --test eq_model_train -- --ignored --nocapture`
//!
//! The TSV is one measured cloud track per line:
//! `user-hash \t bpm \t lufs \t title | artist \t [ten-band spectral_profile]`
//! (export: `SELECT md5(user_id), bpm, loudness_lufs, title || ' | ' || artist,
//! spectral_profile FROM ios_user_music_metadata WHERE spectral_profile IS NOT NULL`).
//!
//! Five folds: the model is trained on four (as the bridge trains it, with
//! titles as votes) and every track of the fifth is picked *without its
//! title*, then compared with what its title says. Also reports how often
//! music gets its bass cut and how often spoken tracks get Spoken Word.
//! 2026-12-07, 5,153 tracks, 710 with sound words in the title (whole
//! words; OST/BGM/theme don't count): title agreement 2% → 10%; spoken
//! 0 → 51 of 105 with titles hidden (every one with them); bass cut on
//! music 41% before that day's changes → 17.9% with the bass guard → 6.1%.
use lumisound_core::engine::eq::{eq_auto_pick, eq_model_set};
use lumisound_media::eqmodel::{Sample, title_hint, train};
use std::collections::BTreeMap;

const CUTS_BASS: [&str; 2] = ["vocal_spotlight", "crystal_air"];

fn load() -> Vec<Sample> {
    let path = std::env::var("LUMI_EQ_TRACKS").expect("LUMI_EQ_TRACKS");
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            let v: Vec<f64> = serde_json::from_str(f.get(4)?).ok()?;
            let (title, artist) = f.get(3)?.split_once(" | ").unwrap_or((f[3], ""));
            Some(Sample { profile: v.try_into().ok()?, title: title.into(), artist: artist.into() })
        })
        .collect()
}

struct Score {
    labelled: usize,
    agree: usize,
    spoken: usize,
    spoken_right: usize,
    music: usize,
    music_cut: usize,
    picks: BTreeMap<String, usize>,
}

fn score(samples: &[Sample], picks: &[String]) -> Score {
    let mut s = Score { labelled: 0, agree: 0, spoken: 0, spoken_right: 0, music: 0, music_cut: 0, picks: BTreeMap::new() };
    for (x, p) in samples.iter().zip(picks) {
        *s.picks.entry(p.clone()).or_default() += 1;
        let label = title_hint(&x.title, &x.artist);
        if let Some(l) = label {
            s.labelled += 1;
            s.agree += (l == p) as usize;
        }
        if label == Some("podcast_clarity") {
            s.spoken += 1;
            s.spoken_right += (p == "podcast_clarity") as usize;
        } else {
            s.music += 1;
            s.music_cut += CUTS_BASS.contains(&p.as_str()) as usize;
        }
    }
    s
}

fn report(name: &str, s: &Score) {
    let mut top: Vec<_> = s.picks.iter().collect();
    top.sort_by(|a, b| b.1.cmp(a.1));
    println!(
        "{name}: blind title agreement {:.0}% of {}; spoken {}/{}; bass cut on music {:.1}%; {:?}",
        100.0 * s.agree as f64 / s.labelled.max(1) as f64,
        s.labelled,
        s.spoken_right,
        s.spoken,
        100.0 * s.music_cut as f64 / s.music.max(1) as f64,
        &top[..top.len().min(6)]
    );
}

#[test]
#[ignore]
fn learned_model_blind_check() {
    let samples = load();
    assert!(samples.len() >= 500, "only {} tracks", samples.len());
    // Blind: no title, no genre, the default target (no model).
    let pick = |x: &Sample| eq_auto_pick(Some(x.profile.to_vec()), None, None, None, None, None).preset_id;
    let before: Vec<String> = samples.iter().map(pick).collect();
    let b = score(&samples, &before);
    report("without the model", &b);
    // Five folds, interleaved (the export is in upload order).
    let mut after = vec![String::new(); samples.len()];
    for fold in 0..5 {
        let train_set: Vec<Sample> = samples.iter().enumerate().filter(|(i, _)| i % 5 != fold).map(|(_, x)| x.clone()).collect();
        let model = train(&train_set, 7).expect("model");
        assert!(eq_model_set(serde_json::to_string(&model).unwrap()));
        for (i, x) in samples.iter().enumerate().filter(|(i, _)| i % 5 == fold) {
            after[i] = pick(x);
        }
    }
    let a = score(&samples, &after);
    report("with the learned model", &a);
    assert!(a.agree > b.agree, "the model should agree with titles more often");
    assert!(a.spoken_right > b.spoken_right);
    assert!(a.music_cut < b.music_cut);
}
