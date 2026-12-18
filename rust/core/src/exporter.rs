//! Export as…: songs, a playlist or an album as standard files anyone can
//! play — the original audio (no quality lost: Lumisound Audio and locked
//! files are unwrapped, not re-encoded), FLAC or WAV — with their tags and
//! artwork, in one zip (or the file itself for a single song) for Files or
//! AirDrop. Runs on its own thread; the app polls `export_progress`.
//!
//! Making FLAC / WAV from a lossy song doesn't add quality: the job counts
//! those so the app can say so.

use lumisound_media::{artwork, export, lock as mlock, lms3, lms3_export, tags};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    Original,
    Flac,
    Wav,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct ExportItem {
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Default)]
pub struct ExportProgress {
    pub done: u32,
    pub total: u32,
    pub current_title: String,
    pub finished: bool,
    pub cancelled: bool,
    /// The zip (or single file) to share, once finished.
    pub out_path: Option<String>,
    /// Lossy songs written as FLAC / WAV (bigger, not better).
    pub lossy_upsized: u32,
    /// Songs that couldn't be exported, with why.
    pub failed: Vec<String>,
}

struct Job {
    p: Mutex<ExportProgress>,
    cancel: AtomicBool,
}

static JOBS: LazyLock<Mutex<HashMap<String, Arc<Job>>>> = LazyLock::new(Default::default);

fn is_lossless_source(path: &Path) -> bool {
    if let Some(h) = lms3::read_header(path) {
        let c = lms3::codec_name(h.codec_type());
        return matches!(c.as_str(), "flac" | "alac") || c.starts_with("pcm");
    }
    let name = path.to_string_lossy().to_lowercase();
    let name = name.strip_suffix(".lms").unwrap_or(&name);
    [".flac", ".wav", ".aif", ".aiff", ".alac"].iter().any(|e| name.ends_with(e))
}

fn file_name(item: &ExportItem, ext: &str, used: &mut HashSet<String>) -> String {
    let stem = if item.artist.trim().is_empty() || item.artist == "Unknown Artist" {
        item.title.clone()
    } else {
        format!("{} - {}", item.artist.trim(), item.title.trim())
    };
    let stem = crate::downloads::safe_filename(stem);
    let mut name = format!("{stem}.{ext}");
    let mut n = 2;
    while !used.insert(name.to_lowercase()) {
        name = format!("{stem} ({n}).{ext}");
        n += 1;
    }
    name
}

/// Write one song in `format` into `tmp`; returns (file, made-by-us).
fn render(item: &ExportItem, format: ExportFormat, tmp: &Path, used: &mut HashSet<String>, cancel: &AtomicBool) -> Result<(PathBuf, String, bool), String> {
    let src = Path::new(&item.path);
    if !src.is_file() {
        return Err("file not on this device".into());
    }
    match format {
        ExportFormat::Original => {
            if lms3::is_lms3(src) {
                let ext = lms3_export::export_ext_of(src).unwrap_or("m4a");
                let name = file_name(item, ext, used);
                let out = tmp.join(&name);
                lms3_export::export_to_path(src, &out).map_err(|e| e.to_string())?;
                Ok((out, name, true))
            } else if mlock::is_locked(src) {
                let fname = src.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
                let ext = mlock::inner_ext(&fname).unwrap_or_else(|| "m4a".into());
                let name = file_name(item, &ext, used);
                let out = tmp.join(&name);
                mlock::unlock_file(src, &out).map_err(|e| e.to_string())?;
                Ok((out, name, true))
            } else {
                let ext = src.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_else(|| "m4a".into());
                let name = file_name(item, &ext, used);
                Ok((src.to_path_buf(), name, false))
            }
        }
        ExportFormat::Flac | ExportFormat::Wav => {
            let ext = if format == ExportFormat::Flac { "flac" } else { "wav" };
            let name = file_name(item, ext, used);
            let out = tmp.join(&name);
            let keep_going = |_: f64| !cancel.load(Ordering::Relaxed);
            let r = if format == ExportFormat::Flac {
                export::to_flac(src, &out, if is_lossless_source(src) { 24 } else { 16 }, keep_going)
            } else {
                export::to_wav(src, &out, keep_going)
            };
            r.map_err(|e| e.to_string())?;
            let f = tags::Fields { title: Some(item.title.clone()), artist: Some(item.artist.clone()), album: item.album.clone(), ..Default::default() };
            let _ = tags::write(&out, &f);
            if let Some(art) = artwork::embedded(src) {
                let _ = tags::write_artwork(&out, &art);
            }
            Ok((out, name, true))
        }
    }
}

fn run(job: Arc<Job>, items: Vec<ExportItem>, format: ExportFormat, out_dir: PathBuf, zip_name: String) {
    let tmp = out_dir.join(format!(".export-{}", uuid::Uuid::new_v4()));
    let _ = std::fs::create_dir_all(&tmp);
    let mut used = HashSet::new();
    let single = items.len() == 1;
    let zip_path = out_dir.join(format!("{}.zip", crate::downloads::safe_filename(zip_name)));
    let mut zip = if single {
        None
    } else {
        match std::fs::File::create(&zip_path) {
            Ok(f) => Some(zip::ZipWriter::new(f)),
            Err(e) => {
                let mut p = job.p.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                p.failed.push(format!("Couldn't create the zip: {e}"));
                p.finished = true;
                return;
            }
        }
    };
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored).large_file(true);
    let mut single_out = None;
    for item in &items {
        if job.cancel.load(Ordering::Relaxed) {
            break;
        }
        job.p.lock().unwrap_or_else(std::sync::PoisonError::into_inner).current_title = item.title.clone();
        match render(item, format, &tmp, &mut used, &job.cancel) {
            Ok((file, name, temp)) => {
                if format != ExportFormat::Original && !is_lossless_source(Path::new(&item.path)) {
                    job.p.lock().unwrap_or_else(std::sync::PoisonError::into_inner).lossy_upsized += 1;
                }
                if let Some(z) = zip.as_mut() {
                    let ok = (|| -> std::io::Result<()> {
                        z.start_file(name.clone(), opts).map_err(std::io::Error::other)?;
                        let mut f = std::fs::File::open(&file)?;
                        std::io::copy(&mut f, z)?;
                        Ok(())
                    })();
                    if let Err(e) = ok {
                        job.p.lock().unwrap_or_else(std::sync::PoisonError::into_inner).failed.push(format!("{}: {e}", item.title));
                    }
                    if temp {
                        let _ = std::fs::remove_file(&file);
                    }
                } else {
                    // One song: the file itself, next to where a zip would go.
                    let dest = out_dir.join(&name);
                    let r = if temp { std::fs::rename(&file, &dest) } else { std::fs::copy(&file, &dest).map(|_| ()) };
                    match r {
                        Ok(()) => single_out = Some(dest),
                        Err(e) => job.p.lock().unwrap_or_else(std::sync::PoisonError::into_inner).failed.push(format!("{}: {e}", item.title)),
                    }
                }
            }
            Err(e) => job.p.lock().unwrap_or_else(std::sync::PoisonError::into_inner).failed.push(format!("{}: {e}", item.title)),
        }
        job.p.lock().unwrap_or_else(std::sync::PoisonError::into_inner).done += 1;
    }
    let cancelled = job.cancel.load(Ordering::Relaxed);
    let out = if let Some(z) = zip {
        let ok = z.finish().map(|mut f| f.flush().is_ok()).unwrap_or(false);
        (ok && !cancelled).then(|| zip_path.clone())
    } else {
        single_out
    };
    if cancelled {
        let _ = std::fs::remove_file(&zip_path);
    }
    let _ = std::fs::remove_dir_all(&tmp);
    let mut p = job.p.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    p.out_path = out.map(|o| o.to_string_lossy().to_string());
    p.cancelled = cancelled;
    p.finished = true;
}

/// One part of a file as FLAC with title/artist tags (split a mix, D13).
pub(crate) fn write_flac_range(src: &str, dst: &str, start: f64, end: f64, title: &str, artist: &str) -> bool {
    let (src, dst) = (Path::new(src), Path::new(dst));
    if let Some(parent) = dst.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let bits = if is_lossless_source(src) { 24 } else { 16 };
    if export::to_flac_range(src, dst, bits, start, Some(end), |_| true).is_err() {
        let _ = std::fs::remove_file(dst);
        return false;
    }
    let f = tags::Fields { title: Some(title.to_string()), artist: Some(artist.to_string()), ..Default::default() };
    let _ = tags::write(dst, &f);
    if let Some(art) = artwork::embedded(src) {
        let _ = tags::write_artwork(dst, &art);
    }
    true
}

/// Start an export into `out_dir` (a temporary folder the app shares from).
/// `name`: the zip's name ("Road Trip"). Returns the job id.
#[uniffi::export]
pub fn export_start(items: Vec<ExportItem>, format: ExportFormat, out_dir: String, name: String) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    let job = Arc::new(Job { p: Mutex::new(ExportProgress { total: items.len() as u32, ..Default::default() }), cancel: AtomicBool::new(false) });
    JOBS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(id.clone(), job.clone());
    let out = PathBuf::from(out_dir);
    let _ = std::fs::create_dir_all(&out);
    let name = if name.trim().is_empty() { "Lumisound Export".to_string() } else { name };
    let _ = std::thread::Builder::new().name("lumisound-export".into()).spawn(move || run(job, items, format, out, name));
    id
}

#[uniffi::export]
pub fn export_progress(id: String) -> Option<ExportProgress> {
    JOBS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&id).map(|j| j.p.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone())
}

#[uniffi::export]
pub fn export_cancel(id: String) {
    if let Some(j) = JOBS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&id) {
        j.cancel.store(true, Ordering::Relaxed);
    }
}

/// Forget a finished job (after the share sheet closed).
#[uniffi::export]
pub fn export_forget(id: String) {
    JOBS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&id);
}

/// How many of these songs are lossy (FLAC / WAV would only make them bigger).
#[uniffi::export]
pub fn export_lossy_count(paths: Vec<String>) -> u32 {
    paths.iter().filter(|p| !is_lossless_source(Path::new(p))).count() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(path: &Path) {
        let rate = 44_100u32;
        let mut data = Vec::new();
        for i in 0..rate as usize * 2 {
            let v = ((i as f64 * 0.05).sin() * 9000.0) as i16;
            data.extend_from_slice(&v.to_le_bytes());
            data.extend_from_slice(&v.to_le_bytes());
        }
        let mut h = Vec::new();
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        h.extend_from_slice(b"WAVEfmt ");
        for v in [16u32] {
            h.extend_from_slice(&v.to_le_bytes());
        }
        h.extend_from_slice(&1u16.to_le_bytes());
        h.extend_from_slice(&2u16.to_le_bytes());
        h.extend_from_slice(&rate.to_le_bytes());
        h.extend_from_slice(&(rate * 4).to_le_bytes());
        h.extend_from_slice(&4u16.to_le_bytes());
        h.extend_from_slice(&16u16.to_le_bytes());
        h.extend_from_slice(b"data");
        h.extend_from_slice(&(data.len() as u32).to_le_bytes());
        h.extend_from_slice(&data);
        std::fs::write(path, h).unwrap();
    }

    fn wait(id: &str) -> ExportProgress {
        for _ in 0..600 {
            let p = export_progress(id.into()).unwrap();
            if p.finished {
                return p;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("export didn't finish");
    }

    #[test]
    fn exports_a_zip_and_a_single_file() {
        let dir = std::env::temp_dir().join(format!("lumi-exporter-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.wav");
        let b = dir.join("b.wav");
        wav(&a);
        wav(&b);
        let item = |p: &Path, t: &str| ExportItem { path: p.to_string_lossy().into(), title: t.into(), artist: "Artist".into(), album: None };
        let out = dir.join("out");
        let id = export_start(vec![item(&a, "Song"), item(&b, "Song"), item(&dir.join("missing.mp3"), "Gone")], ExportFormat::Flac, out.to_string_lossy().into(), "Mix".into());
        let p = wait(&id);
        assert_eq!((p.done, p.total, p.lossy_upsized), (3, 3, 0));
        assert_eq!(p.failed.len(), 1);
        let zip_path = p.out_path.unwrap();
        assert!(zip_path.ends_with("Mix.zip"));
        let mut z = zip::ZipArchive::new(std::fs::File::open(&zip_path).unwrap()).unwrap();
        let names: HashSet<String> = (0..z.len()).map(|i| z.by_index(i).unwrap().name().to_string()).collect();
        assert_eq!(names, ["Artist - Song.flac".to_string(), "Artist - Song (2).flac".to_string()].into_iter().collect());
        let id = export_start(vec![item(&a, "One")], ExportFormat::Original, out.to_string_lossy().into(), String::new());
        let p = wait(&id);
        assert!(p.out_path.unwrap().ends_with("Artist - One.wav"));
        export_forget(id);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
