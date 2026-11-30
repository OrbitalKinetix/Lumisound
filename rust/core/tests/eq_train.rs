//! Auto EQ training data (run by hand, ignored in CI):
//! `LUMI_EQ_TRAIN_DIR=<dir of audio files> cargo test -p lumisound-core --release --test eq_train -- --ignored --nocapture`
//! Prints the median ten-band spectral profile of the files (the default
//! Auto EQ target when a listener has no analysed cloud library) and what
//! Auto EQ would pick for each file against it.
use lumisound_media::{analysis as dsp, decode};
use std::path::Path;

#[test]
#[ignore]
fn library_median_profile() {
    let dir = std::env::var("LUMI_EQ_TRAIN_DIR").expect("LUMI_EQ_TRAIN_DIR");
    let mut profiles = vec![];
    for e in std::fs::read_dir(&dir).unwrap().flatten() {
        let p = e.path();
        let dur = decode::probe(&p).map(|x| x.duration).unwrap_or(0.0);
        if dur < 30.0 {
            continue;
        }
        let start = if dur > 60.0 { (dur - 60.0) / 2.0 } else { 0.0 };
        if let Some(s) = decode::mono_pcm(&p, 32000, Some(start), Some(60.0)) {
            if let Some(v) = dsp::spectral_from(&s) {
                profiles.push((p.file_name().unwrap().to_string_lossy().to_string(), v));
            }
        }
    }
    let n = profiles.len();
    assert!(n > 10, "only {n} usable files");
    let median: Vec<f64> = (0..10)
        .map(|i| {
            let mut col: Vec<f64> = profiles.iter().map(|p| p.1[i]).collect();
            col.sort_by(|a, b| a.total_cmp(b));
            col[col.len() / 2]
        })
        .collect();
    let spread: Vec<f64> = (0..10)
        .map(|i| {
            let mut col: Vec<f64> = profiles.iter().map(|p| (p.1[i] - median[i]).abs()).collect();
            col.sort_by(|a, b| a.total_cmp(b));
            col[col.len() / 2]
        })
        .collect();
    println!("FILES {n}");
    println!("MEDIAN {:?}", median.iter().map(|v| (v * 10.0).round() / 10.0).collect::<Vec<_>>());
    println!("MAD    {:?}", spread.iter().map(|v| (v * 10.0).round() / 10.0).collect::<Vec<_>>());
    let mut picks = std::collections::BTreeMap::new();
    for (_, v) in &profiles {
        let m = lumisound_core::engine::eq::eq_spectral_match(v.clone(), median.clone());
        *picks.entry(m.preset_id).or_insert(0) += 1;
    }
    println!("PICKS {picks:?}");
}
