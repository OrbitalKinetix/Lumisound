//! Instant search: recent online search results (YouTube, YouTube Music,
//! SoundCloud…) kept in memory for a few minutes, so typing back over a
//! query, switching source tabs or going back shows results at once
//! instead of waiting for the network again. Library results come from
//! the local index (search.rs) on every key press.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

const CAPACITY: usize = 80;
const TTL_SECS: f64 = 15.0 * 60.0;

struct Entry {
    at: f64,
    json: String,
}

static CACHE: LazyLock<Mutex<HashMap<String, Entry>>> = LazyLock::new(Default::default);

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// Same key for queries that differ only in case and spacing.
fn key(source: &str, query: &str) -> String {
    let q: Vec<&str> = query.split_whitespace().collect();
    format!("{}\u{1}{}", source.trim().to_lowercase(), q.join(" ").to_lowercase())
}

/// The cached results (JSON as the server sent them) for this query, if
/// they are recent.
#[uniffi::export]
pub fn search_cache_get(source: String, query: String) -> Option<String> {
    let k = key(&source, &query);
    let mut c = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    match c.get(&k) {
        Some(e) if now() - e.at <= TTL_SECS => Some(e.json.clone()),
        Some(_) => {
            c.remove(&k);
            None
        }
        None => None,
    }
}

/// Remember results for this query (the oldest go when it's full).
#[uniffi::export]
pub fn search_cache_put(source: String, query: String, json: String) {
    if query.trim().is_empty() || json.len() > 512 * 1024 {
        return;
    }
    let mut c = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if c.len() >= CAPACITY {
        let t = now();
        c.retain(|_, e| t - e.at <= TTL_SECS);
        while c.len() >= CAPACITY {
            let Some(oldest) = c.iter().min_by(|a, b| a.1.at.total_cmp(&b.1.at)).map(|(k, _)| k.clone()) else { break };
            c.remove(&oldest);
        }
    }
    c.insert(key(&source, &query), Entry { at: now(), json });
}

/// Forget everything (sign-out, cookies changed).
#[uniffi::export]
pub fn search_cache_clear() {
    CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caches_by_normalised_query_and_evicts() {
        search_cache_clear();
        search_cache_put("youtube".into(), "Daft  Punk ".into(), "[1]".into());
        assert_eq!(search_cache_get("YouTube".into(), "daft punk".into()).as_deref(), Some("[1]"));
        assert_eq!(search_cache_get("soundcloud".into(), "daft punk".into()), None);
        search_cache_put("youtube".into(), "   ".into(), "[2]".into());
        assert_eq!(search_cache_get("youtube".into(), "".into()), None);
        for i in 0..(CAPACITY + 5) {
            search_cache_put("x".into(), format!("q{i}"), "[]".into());
        }
        assert!(CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).len() <= CAPACITY);
        search_cache_clear();
    }
}
