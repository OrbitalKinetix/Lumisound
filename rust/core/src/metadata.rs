//! Online metadata lookup for untagged/partly tagged tracks: iTunes Search,
//! then MusicBrainz, then Deezer — first source with results wins, an exact
//! (case-insensitive) title match is preferred over the first hit. Results
//! (including misses) are cached for the process lifetime; misses are also
//! remembered on disk with a back-off, so a title no source knows isn't
//! re-asked of three APIs on every launch.

use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

#[derive(uniffi::Record, Clone, Debug)]
pub struct MetaCandidate {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub year: Option<String>,
    pub artwork_url: Option<String>,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct MetaLookup {
    /// "itunes" | "musicbrainz" | "deezer"
    pub source: String,
    pub candidates: Vec<MetaCandidate>,
    pub best_index: u32,
}

const MISSES: &str = "metadata_misses";

/// HTTP answers received by `get` (any status). A lookup that got none was
/// offline, not a miss, and must not be remembered as one.
static ANSWERS: AtomicU64 = AtomicU64::new(0);

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Default)]
struct Miss {
    last: f64,
    strikes: u32,
}

/// 1 day, 3 days, then a week per strike. 2.0.0.64 telemetry: 14 titles were
/// looked up 410 times in two days because every relaunch forgot the miss.
fn miss_cooloff(strikes: u32) -> f64 {
    const DAY: f64 = 86_400.0;
    match strikes {
        0 => 0.0,
        1 => DAY,
        2 => 3.0 * DAY,
        _ => 7.0 * DAY,
    }
}

fn miss_fresh(key: &str) -> bool {
    let m = crate::store::load_shared::<HashMap<String, Miss>>(MISSES);
    m.get(key).is_some_and(|x| crate::store::now() - x.last < miss_cooloff(x.strikes))
}

fn note_result(key: &str, found: bool) {
    static LOCK: Mutex<()> = Mutex::new(());
    let _g = LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut m: HashMap<String, Miss> = crate::store::load(MISSES);
    if found {
        if m.remove(key).is_none() {
            return;
        }
    } else {
        let now = crate::store::now();
        let e = m.entry(key.to_string()).or_default();
        e.strikes += 1;
        e.last = now;
        let cutoff = now - 2.0 * miss_cooloff(u32::MAX);
        m.retain(|_, x| x.last > cutoff);
    }
    crate::store::save(MISSES, &m);
}

static CACHE: LazyLock<Mutex<HashMap<String, Option<MetaLookup>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn s(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string).filter(|x| !x.is_empty())
}

fn year(v: &Value) -> Option<String> {
    v.as_str().map(|d| d.chars().take(4).collect()).filter(|y: &String| !y.is_empty())
}

fn best(cands: &[MetaCandidate], title: &str) -> u32 {
    cands.iter().position(|c| c.title.as_deref().is_some_and(|t| t.to_lowercase() == title.to_lowercase())).unwrap_or(0) as u32
}

async fn get(url: &str, ua: Option<&str>) -> Option<Value> {
    let mut rq = crate::client::http_client().get(url).timeout(Duration::from_secs(10));
    if let Some(ua) = ua {
        rq = rq.header("User-Agent", ua);
    }
    let r = rq.send().await.ok()?;
    ANSWERS.fetch_add(1, Ordering::Relaxed);
    if r.status().as_u16() != 200 {
        return None;
    }
    r.json().await.ok()
}

async fn itunes(q: &str) -> Option<Vec<MetaCandidate>> {
    let url = format!("https://itunes.apple.com/search?term={}&entity=song&limit=3&country=US", urlencoding::encode(q));
    let v = get(&url, None).await?;
    let r = v["results"].as_array()?;
    let c: Vec<MetaCandidate> = r
        .iter()
        .map(|x| {
            let a100 = x["artworkUrl100"].as_str().unwrap_or("");
            let a600 = s(&x["artworkUrl600"]).unwrap_or_else(|| a100.replace("100x100bb", "600x600bb"));
            MetaCandidate { title: s(&x["trackName"]), artist: s(&x["artistName"]), album: s(&x["collectionName"]), genre: s(&x["primaryGenreName"]), year: year(&x["releaseDate"]), artwork_url: (!a600.is_empty()).then_some(a600) }
        })
        .collect();
    (!c.is_empty()).then_some(c)
}

async fn musicbrainz(title: &str, artist: &str) -> Option<Vec<MetaCandidate>> {
    let q = if artist.is_empty() { format!("recording:\"{title}\"") } else { format!("recording:\"{title}\" AND artist:\"{artist}\"") };
    let url = format!("https://musicbrainz.org/ws/2/recording?query={}&limit=3&fmt=json", urlencoding::encode(&q));
    let v = get(&url, Some("Lumisound/1.0 (https://github.com/OrbitalKinetix/Lumisound)")).await?;
    let r = v["recordings"].as_array()?;
    let c: Vec<MetaCandidate> = r
        .iter()
        .map(|x| MetaCandidate {
            title: s(&x["title"]),
            artist: x["artist-credit"].as_array().and_then(|a| a.first()).and_then(|a| s(&a["name"])),
            album: x["releases"].as_array().and_then(|a| a.first()).and_then(|a| s(&a["title"])),
            genre: None,
            year: x["releases"].as_array().and_then(|a| a.first()).and_then(|a| year(&a["date"])),
            artwork_url: None,
        })
        .collect();
    (!c.is_empty()).then_some(c)
}

async fn deezer(q: &str) -> Option<Vec<MetaCandidate>> {
    let url = format!("https://api.deezer.com/search?q={}&limit=3", urlencoding::encode(q));
    let v = get(&url, None).await?;
    let r = v["data"].as_array()?;
    let c: Vec<MetaCandidate> = r
        .iter()
        .map(|x| MetaCandidate {
            title: s(&x["title"]),
            artist: s(&x["artist"]["name"]),
            album: s(&x["album"]["title"]),
            genre: None,
            year: None,
            artwork_url: s(&x["album"]["cover_big"]).or_else(|| s(&x["album"]["cover"])),
        })
        .collect();
    (!c.is_empty()).then_some(c)
}

/// Look a track up online (cached, misses included).
#[uniffi::export]
pub async fn metadata_lookup(title: String, artist: String) -> Option<MetaLookup> {
    let (t, a) = (title.trim().to_string(), artist.trim().to_string());
    if t.is_empty() {
        return None;
    }
    let key = format!("{t}|{a}");
    if let Some(hit) = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key) {
        return hit.clone();
    }
    let disk_key = key.to_lowercase();
    if miss_fresh(&disk_key) {
        CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(key, None);
        return None;
    }
    let answers_before = ANSWERS.load(Ordering::Relaxed);
    let res = crate::on_rt(async move {
        let q = [t.as_str(), a.as_str()].iter().filter(|x| !x.is_empty()).copied().collect::<Vec<_>>().join(" ");
        if let Some(c) = itunes(&q).await {
            return Some(MetaLookup { source: "itunes".into(), best_index: best(&c, &t), candidates: c });
        }
        if let Some(c) = musicbrainz(&t, &a).await {
            return Some(MetaLookup { source: "musicbrainz".into(), best_index: best(&c, &t), candidates: c });
        }
        deezer(&q).await.map(|c| MetaLookup { source: "deezer".into(), best_index: best(&c, &t), candidates: c })
    })
    .await;
    if res.is_some() || ANSWERS.load(Ordering::Relaxed) > answers_before {
        note_result(&disk_key, res.is_some());
    }
    {
        // Bounded (2026-12-14): it lived for the whole process, one entry
        // (with its candidate list) per title ever looked up.
        let mut c = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if c.len() >= 4_000 {
            c.clear();
        }
        c.insert(key, res.clone());
    }
    res
}

// ---- artist photos ----------------------------------------------------------------------------

const MB_UA: &str = "Lumisound/1.0 (https://github.com/OrbitalKinetix/Lumisound)";

/// The full credit plus the primary artist before the first feat./&/x/vs.
pub fn artist_candidates(artist: &str) -> Vec<String> {
    let full = artist.trim().to_string();
    let lower = full.to_lowercase();
    let cut = [" feat.", " feat ", " ft.", " ft ", " featuring ", " & ", ", ", " x ", " vs.", " vs "].iter().filter_map(|s| lower.find(s)).min();
    let mut out = vec![full.clone()];
    if let Some(c) = cut {
        let primary = full[..c].trim().to_string();
        if !primary.is_empty() && primary.to_lowercase() != lower {
            out.push(primary);
        }
    }
    out
}

async fn bytes(url: &str) -> Option<Vec<u8>> {
    let r = crate::client::http_client().get(url).timeout(Duration::from_secs(15)).send().await.ok()?;
    if r.status().as_u16() != 200 {
        return None;
    }
    let b = r.bytes().await.ok()?.to_vec();
    (b.len() > 200).then_some(b)
}

/// Deezer's "no photo" picture (a grey silhouette) for artists without one.
/// Older entries point at `images/artist//`; newer ones at this image id.
const DEEZER_PLACEHOLDER_IDS: [&str; 1] = ["324a07b61e1f36f612c006f52bd19b39"];
/// SHA-256 of that silhouette at the sizes the search returns (1000, 500,
/// 250, 56 px), in case it arrives under another id.
const DEEZER_PLACEHOLDER_SHA256: [&str; 4] = [
    "bd8dae144dc585a7eb090e2071fe386bbe0df6ebcc47ee0d96d5ec5c23274530",
    "788f1c0dfecd70cff718aa3056fa41efa140b82d81d2dd83bdd4df4b97354165",
    "0b38774db81d149453e75090a4602c520978314a2db3fc9b190df35cd58c4203",
    "45783de2828b2c9d870849dc03eb00393e2458acea79a81b0b8e6843378a2c5f",
];

/// A Deezer artist picture URL that is a real photo, not the placeholder.
fn deezer_picture_usable(url: &str) -> bool {
    !url.is_empty() && !url.contains("artist//") && !DEEZER_PLACEHOLDER_IDS.iter().any(|id| url.contains(id))
}

fn is_placeholder_image(b: &[u8]) -> bool {
    use sha2::Digest;
    let h = hex::encode(sha2::Sha256::digest(b));
    DEEZER_PLACEHOLDER_SHA256.contains(&h.as_str())
}

async fn deezer_artist(name: &str) -> Option<Vec<u8>> {
    let v = get(&format!("https://api.deezer.com/search/artist?q={}&limit=1", urlencoding::encode(name)), None).await?;
    let first = v["data"].as_array()?.first()?.clone();
    for k in ["picture_xl", "picture_big", "picture_medium"] {
        if let Some(u) = first[k].as_str().filter(|u| deezer_picture_usable(u)) {
            if let Some(b) = bytes(u).await.filter(|b| !is_placeholder_image(b)) {
                return Some(b);
            }
        }
    }
    None
}

async fn commons_url(resource: &str) -> Option<String> {
    if !resource.contains("commons.wikimedia.org") {
        return None;
    }
    let file = &resource[resource.find("File:")?..];
    let v = get(&format!("https://commons.wikimedia.org/w/api.php?action=query&titles={}&prop=imageinfo&iiprop=url&iiurlwidth=500&format=json", urlencoding::encode(file)), Some(MB_UA)).await?;
    let page = v["query"]["pages"].as_object()?.values().next()?.clone();
    let info = page["imageinfo"].as_array()?.first()?.clone();
    s(&info["thumburl"]).or_else(|| s(&info["url"]))
}

async fn musicbrainz_artist(name: &str) -> Option<Vec<u8>> {
    let v = get(&format!("https://musicbrainz.org/ws/2/artist/?query=artist:{}&fmt=json&limit=1", urlencoding::encode(name)), Some(MB_UA)).await?;
    let mbid = v["artists"].as_array()?.first()?["id"].as_str()?.to_string();
    let rel = get(&format!("https://musicbrainz.org/ws/2/artist/{mbid}?inc=url-rels&fmt=json"), Some(MB_UA)).await?;
    for r in rel["relations"].as_array()?.iter().filter(|r| r["type"] == "image") {
        let Some(res) = r["url"]["resource"].as_str() else { continue };
        let url = commons_url(res).await.unwrap_or_else(|| res.to_string());
        if let Some(b) = bytes(&url).await {
            return Some(b);
        }
    }
    None
}

/// Artist photo bytes from Deezer, falling back to MusicBrainz → Wikimedia
/// Commons; each tried for the full credit, then the primary artist.
#[uniffi::export]
pub async fn artist_image_fetch(artist: String) -> Option<Vec<u8>> {
    let a = artist.trim().to_string();
    if a.is_empty() || a.eq_ignore_ascii_case("unknown artist") {
        return None;
    }
    crate::on_rt(async move {
        let names = artist_candidates(&a);
        for n in &names {
            if let Some(b) = deezer_artist(n).await {
                return Some(b);
            }
        }
        for n in &names {
            if let Some(b) = musicbrainz_artist(n).await {
                return Some(b);
            }
        }
        None
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deezer_placeholder_pictures_are_skipped() {
        assert!(!deezer_picture_usable(""));
        assert!(!deezer_picture_usable("https://cdn-images.dzcdn.net/images/artist//1000x1000-000000-80-0-0.jpg"));
        assert!(!deezer_picture_usable(
            "https://cdn-images.dzcdn.net/images/artist/324a07b61e1f36f612c006f52bd19b39/1000x1000-000000-80-0-0.jpg"
        ));
        assert!(deezer_picture_usable(
            "https://cdn-images.dzcdn.net/images/artist/0a1b2c3d4e5f60718293a4b5c6d7e8f9/1000x1000-000000-80-0-0.jpg"
        ));
        assert!(!is_placeholder_image(b"a real photo"));
    }

    #[test]
    fn misses_are_remembered_with_backoff_and_cleared_by_a_hit() {
        let (_g, _d) = crate::store::test_store();
        assert!(!miss_fresh("brawl remix|"));
        note_result("brawl remix|", false);
        assert!(miss_fresh("brawl remix|"));
        note_result("brawl remix|", true);
        assert!(!miss_fresh("brawl remix|"));
        assert_eq!(miss_cooloff(1), 86_400.0);
        assert_eq!(miss_cooloff(7), 7.0 * 86_400.0);
    }
}
