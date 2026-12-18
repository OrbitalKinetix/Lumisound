//! Account sync 2 (2026-12-18), client side of `/user/sync2` and friends on
//! the bridge (`routes/plus.rs`). Runs beside the original whole-payload
//! `/user/sync` (which still carries the library), for everything newer:
//! EQ, LumiBoost, Sound Profiles, profile looks, the download set, vault,
//! saved queues, and a mirror of playlists for conflict review.
//!
//! * **Delta sync** — each record has a version from a per-account clock;
//!   a device pulls only what changed since its cursor.
//! * **Live** — the bridge pushes `sync_changed` on /ws/live after every
//!   write; the app calls `sync2_pull` then (no polling).
//! * **Offline journal** — changes made offline queue here (latest change
//!   per record wins) and go up in one batch with an op id; a retried batch
//!   reuses its op id, so the server never applies it twice.
//! * **Battery** — a change waits `sync_coalesce_secs` from the device
//!   budget (5 s normally, 30–60 s on Low Power / low battery) so a burst of
//!   edits is one request.
//! * **Selective sync** — choose which kinds go up and come down.
//! * **End-to-end encrypted vault** — `vault` records are sealed with
//!   AES-256-GCM under a key derived from a passphrase (PBKDF2-HMAC-SHA256,
//!   200,000 rounds); the server only stores ciphertext.
//! * Devices (register, rename, sign out remotely), handoff, conflicts,
//!   restore points, export / import.

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::{LazyLock, Mutex, PoisonError};

const NS_STATE: &str = "sync2_state";
const NS_IDENT: &str = "device_identity";
/// Record kinds the bridge accepts.
pub const KINDS: &[&str] = &["playlist", "favorite", "pref", "extra", "eq", "boost", "profile_look", "download_set", "sound_profile", "vault", "queue", "history"];

// ---- device identity --------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Default)]
struct Ident {
    id: String,
}

static DEVICE_ID: LazyLock<Mutex<Option<String>>> = LazyLock::new(|| Mutex::new(None));

/// This install's id (random, kept in the core store). Sent as
/// `X-Lumi-Device` so the account can list, rename and sign out devices.
#[uniffi::export]
pub fn sync_device_id() -> String {
    let mut g = DEVICE_ID.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(id) = g.as_ref() {
        return id.clone();
    }
    let mut ident: Ident = crate::store::load(NS_IDENT);
    if ident.id.len() < 16 {
        ident.id = uuid::Uuid::new_v4().to_string();
        crate::store::save(NS_IDENT, &ident);
    }
    // Only cache once it's really stored (the store may not be configured yet).
    if crate::store::load::<Ident>(NS_IDENT).id == ident.id {
        *g = Some(ident.id.clone());
    }
    ident.id
}

// ---- state ------------------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Pending {
    kind: String,
    key: String,
    deleted: bool,
    body: Option<Value>,
    base_version: i64,
}

#[derive(Serialize, Deserialize, Default)]
struct State {
    /// Server version this device has pulled up to.
    cursor: i64,
    /// Last version seen per "kind|key".
    versions: BTreeMap<String, i64>,
    /// Changes waiting to go up, keyed "kind|key" (latest wins).
    journal: BTreeMap<String, Pending>,
    /// The batch in flight: its op id and keys (reused on retry).
    inflight_op: Option<String>,
    inflight_keys: Vec<String>,
    /// Kinds turned off (selective sync).
    off: Vec<String>,
    /// Hex of SHA-256(vault key), to check a passphrase on another device.
    vault_check: Option<String>,
    last_push: f64,
    last_pull: f64,
    last_error: Option<String>,
    conflicts_seen: u32,
}

static STATE: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));
/// The vault key for this session (never stored in plain form on disk
/// by sync; the app keeps it in the Keychain and hands it back at launch).
static VAULT_KEY: LazyLock<Mutex<Option<[u8; 32]>>> = LazyLock::new(|| Mutex::new(None));

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let _g = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    let mut s: State = crate::store::load(NS_STATE);
    let r = f(&mut s);
    crate::store::save(NS_STATE, &s);
    r
}

fn read<R>(f: impl FnOnce(&State) -> R) -> R {
    let _g = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    f(&crate::store::load::<State>(NS_STATE))
}

fn rk(kind: &str, key: &str) -> String {
    format!("{kind}|{key}")
}

// ---- recording changes ------------------------------------------------------------------------

/// A record changed on this device. `body_json`: the record as JSON (None
/// with `deleted`). Coalesced; goes up on the next `sync2_flush`.
/// Returns false for an unknown kind, an oversize body or a kind turned off.
#[uniffi::export]
pub fn sync2_record_change(kind: String, key: String, body_json: Option<String>, deleted: bool) -> bool {
    if !KINDS.contains(&kind.as_str()) || key.is_empty() || key.len() > 200 {
        return false;
    }
    let body: Option<Value> = match body_json {
        Some(b) if b.len() <= 512 * 1024 => match serde_json::from_str(&b) {
            Ok(v) => Some(v),
            Err(_) => return false,
        },
        Some(_) => return false,
        None => None,
    };
    if !deleted && body.is_none() {
        return false;
    }
    with(|s| {
        if s.off.contains(&kind) {
            return false;
        }
        let k = rk(&kind, &key);
        let base = s.versions.get(&k).copied().unwrap_or(0);
        s.journal.insert(k, Pending { kind, key, deleted, body, base_version: base });
        true
    }) && {
        schedule_flush();
        true
    }
}

/// One flush per burst of changes, after the device budget's coalescing
/// delay (longer on Low Power / low battery), on the core's runtime.
fn schedule_flush() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static SCHEDULED: AtomicBool = AtomicBool::new(false);
    if cfg!(test) || SCHEDULED.swap(true, Ordering::AcqRel) {
        return;
    }
    crate::RT.spawn(async {
        let wait = crate::devprofile::device_budget().sync_coalesce_secs.max(2) as u64;
        tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
        SCHEDULED.store(false, Ordering::Release);
        let _ = sync2_flush().await;
    });
}

/// Seconds the app should wait before flushing (device budget: longer on
/// Low Power / low battery). 0 = nothing waiting.
#[uniffi::export]
pub fn sync2_flush_delay() -> f64 {
    if read(|s| s.journal.is_empty() && s.inflight_op.is_none()) {
        return 0.0;
    }
    crate::devprofile::device_budget().sync_coalesce_secs as f64
}

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct SyncFlushResult {
    pub sent: u32,
    pub version: i64,
    /// Playlist conflicts the server merged (review them in the Sync Center).
    pub conflicts: u32,
    pub error: Option<String>,
    /// This device was signed out from another device: sign out locally.
    pub signed_out: bool,
}

/// Up to 500 journal entries, the vault ones sealed.
fn take_batch() -> Option<(String, Vec<Pending>)> {
    let key = *VAULT_KEY.lock().unwrap_or_else(PoisonError::into_inner);
    with(|s| {
        if s.inflight_op.is_none() {
            if s.journal.is_empty() {
                return None;
            }
            s.inflight_keys = s.journal.keys().take(500).cloned().collect();
            s.inflight_op = Some(uuid::Uuid::new_v4().to_string());
        }
        let op = s.inflight_op.clone()?;
        let mut batch: Vec<Pending> = s.inflight_keys.iter().filter_map(|k| s.journal.get(k).cloned()).collect();
        for p in batch.iter_mut().filter(|p| p.kind == "vault" && !p.deleted) {
            match (key, &p.body) {
                (Some(k), Some(b)) => p.body = seal(&k, b),
                // No key on this device: vault records wait (never sent in clear).
                _ => p.body = None,
            }
        }
        batch.retain(|p| p.deleted || p.body.is_some());
        Some((op, batch))
    })
}

#[uniffi::export]
pub async fn sync2_flush() -> SyncFlushResult {
    let Some((op, batch)) = take_batch() else { return SyncFlushResult::default() };
    if batch.is_empty() {
        with(|s| {
            s.inflight_op = None;
            s.inflight_keys.clear();
        });
        return SyncFlushResult::default();
    }
    let body = json!({"device_id": sync_device_id(), "op_id": op, "changes": batch.iter().map(|p| json!({
        "kind": p.kind, "key": p.key, "deleted": p.deleted, "body": p.body, "base_version": p.base_version
    })).collect::<Vec<_>>()});
    let res = crate::on_rt(async move { crate::bridge::call("POST", "/user/sync2", serde_json::to_vec(&body).ok(), 30.0).await }).await;
    match res {
        Ok((200, b)) => {
            let v: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
            let version = v["version"].as_i64().unwrap_or(0);
            let conflicts = v["conflicts"].as_array().map(|a| a.len() as u32).unwrap_or(0);
            with(|s| {
                for a in v["applied"].as_array().into_iter().flatten() {
                    let k = rk(a["kind"].as_str().unwrap_or(""), a["key"].as_str().unwrap_or(""));
                    if let Some(ver) = a["version"].as_i64() {
                        s.versions.insert(k, ver);
                    }
                }
                // Drop exactly what was sent; a newer edit made meanwhile stays queued.
                for k in std::mem::take(&mut s.inflight_keys) {
                    if let Some(p) = s.journal.get(&k)
                        && batch.iter().any(|b| rk(&b.kind, &b.key) == k && strip_seal(b) == strip_seal(p))
                    {
                        s.journal.remove(&k);
                    }
                }
                s.inflight_op = None;
                s.last_push = crate::store::now();
                s.last_error = None;
                s.conflicts_seen += conflicts;
            });
            SyncFlushResult { sent: batch.len() as u32, version, conflicts, error: None, signed_out: false }
        }
        Ok((401, _)) => SyncFlushResult { signed_out: true, error: Some("Signed out from another device".into()), ..Default::default() },
        Ok((s, b)) => {
            let msg = serde_json::from_slice::<Value>(&b).ok().and_then(|v| v["detail"].as_str().map(str::to_string)).unwrap_or_else(|| format!("HTTP {s}"));
            // 4xx other than 429: the batch itself is bad; drop the op so the next try re-batches.
            with(|st| {
                st.last_error = Some(msg.clone());
                if (400..500).contains(&s) && s != 429 {
                    st.inflight_op = None;
                    st.inflight_keys.clear();
                }
            });
            SyncFlushResult { error: Some(msg), ..Default::default() }
        }
        Err(e) => {
            with(|s| s.last_error = Some(e.to_string()));
            SyncFlushResult { error: Some(e.to_string()), ..Default::default() }
        }
    }
}

/// Journal entries compare by kind, key and deletion (vault bodies differ once sealed).
fn strip_seal(p: &Pending) -> (String, String, bool, Option<String>) {
    let b = if p.kind == "vault" { None } else { p.body.as_ref().map(Value::to_string) };
    (p.kind.clone(), p.key.clone(), p.deleted, b)
}

// ---- pulling ----------------------------------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct SyncRecord {
    pub kind: String,
    pub key: String,
    pub deleted: bool,
    /// JSON (vault records decrypted; None when this device has no vault key yet).
    pub body_json: Option<String>,
    pub version: i64,
    /// Written by this device (the app can skip re-applying).
    pub from_this_device: bool,
}

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct SyncPullResult {
    pub records: Vec<SyncRecord>,
    pub version: i64,
    pub error: Option<String>,
    pub signed_out: bool,
}

/// Everything that changed since this device's cursor (all pages), for the
/// app to apply. Kinds turned off are skipped; a local edit still waiting to
/// go up wins over the server's copy (it's newer).
#[uniffi::export]
pub async fn sync2_pull() -> SyncPullResult {
    let me = sync_device_id();
    let mut out = SyncPullResult::default();
    for _ in 0..20 {
        let since = read(|s| s.cursor);
        let path = format!("/user/sync2?since={since}&limit=1000");
        let res = crate::on_rt(async move { crate::bridge::call("GET", &path, None, 30.0).await }).await;
        let v: Value = match res {
            Ok((200, b)) => serde_json::from_slice(&b).unwrap_or(Value::Null),
            Ok((401, _)) => return SyncPullResult { signed_out: true, error: Some("Signed out from another device".into()), ..out },
            Ok((s, _)) => return SyncPullResult { error: Some(format!("HTTP {s}")), ..out },
            Err(e) => return SyncPullResult { error: Some(e.to_string()), ..out },
        };
        let key = *VAULT_KEY.lock().unwrap_or_else(PoisonError::into_inner);
        let (off, pending): (Vec<String>, Vec<String>) = read(|s| (s.off.clone(), s.journal.keys().cloned().collect()));
        for r in v["records"].as_array().into_iter().flatten() {
            let kind = r["kind"].as_str().unwrap_or("").to_string();
            let rkey = r["key"].as_str().unwrap_or("").to_string();
            let version = r["version"].as_i64().unwrap_or(0);
            with(|s| s.versions.insert(rk(&kind, &rkey), version));
            if off.contains(&kind) || pending.contains(&rk(&kind, &rkey)) {
                continue;
            }
            let mut body = r.get("body").filter(|b| !b.is_null()).cloned();
            if kind == "vault" {
                body = body.and_then(|b| key.and_then(|k| open(&k, &b)));
            }
            out.records.push(SyncRecord {
                kind,
                key: rkey,
                deleted: r["deleted"].as_bool().unwrap_or(false),
                body_json: body.map(|b| b.to_string()),
                version,
                from_this_device: r["device_id"].as_str() == Some(me.as_str()),
            });
        }
        let ver = v["version"].as_i64().unwrap_or(since);
        out.version = ver;
        with(|s| {
            s.cursor = s.cursor.max(ver);
            s.last_pull = crate::store::now();
        });
        if !v["more"].as_bool().unwrap_or(false) {
            break;
        }
    }
    apply_local(&out.records);
    out
}

/// Records the core itself owns are applied here; the app applies the rest
/// (playlists, favorites, prefs…) from the returned list.
fn apply_local(recs: &[SyncRecord]) {
    for r in recs.iter().filter(|r| !r.from_this_device) {
        let body = r.body_json.as_deref();
        match r.kind.as_str() {
            "eq" if r.key == "studio" && !r.deleted => {
                if let Some(b) = body {
                    crate::eqstudio::apply_remote(b);
                }
            }
            "boost" if !r.deleted => {
                if let Some(b) = body {
                    crate::boostplus::apply_remote(&r.key, b);
                }
            }
            "sound_profile" => crate::lumisys::apply_remote(&r.key, body, r.deleted),
            _ => {}
        }
    }
}

/// Start over (after restoring a point or signing in to another account).
#[uniffi::export]
pub fn sync2_reset_cursor() {
    with(|s| {
        s.cursor = 0;
        s.versions.clear();
    });
}

/// Sign out: forget the journal, cursor and vault key.
#[uniffi::export]
pub fn sync2_forget() {
    with(|s| *s = State::default());
    *VAULT_KEY.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

// ---- selective sync ---------------------------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct SyncKindChoice {
    pub kind: String,
    pub title: String,
    pub on: bool,
}

fn kind_title(k: &str) -> &'static str {
    match k {
        "playlist" => "Playlists",
        "favorite" => "Favourites",
        "pref" => "Settings",
        "extra" => "Ratings, start points and locks",
        "eq" => "Equalizer",
        "boost" => "LumiBoost",
        "profile_look" => "Profile looks",
        "download_set" => "Download on all devices",
        "sound_profile" => "Sound Profiles",
        "vault" => "Private Vault (encrypted)",
        "queue" => "Saved queues",
        "history" => "Listening history",
        _ => "Other",
    }
}

#[uniffi::export]
pub fn sync2_kinds() -> Vec<SyncKindChoice> {
    let off = read(|s| s.off.clone());
    KINDS.iter().map(|k| SyncKindChoice { kind: (*k).into(), title: kind_title(k).into(), on: !off.iter().any(|o| o == k) }).collect()
}

#[uniffi::export]
pub fn sync2_set_kind(kind: String, on: bool) {
    with(|s| {
        s.off.retain(|k| k != &kind);
        if !on && KINDS.contains(&kind.as_str()) {
            s.off.push(kind.clone());
            // Queued changes of that kind stay on this device.
            s.journal.retain(|_, p| p.kind != kind);
        }
    });
}

// ---- E2E vault --------------------------------------------------------------------------------

fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let inner = Sha256::new().chain_update(ipad).chain_update(msg).finalize();
    Sha256::new().chain_update(opad).chain_update(inner).finalize().into()
}

/// PBKDF2-HMAC-SHA256, one 32-byte block.
pub(crate) fn pbkdf2(pass: &[u8], salt: &[u8], rounds: u32) -> [u8; 32] {
    let mut s = salt.to_vec();
    s.extend_from_slice(&1u32.to_be_bytes());
    let mut u = hmac_sha256(pass, &s);
    let mut out = u;
    for _ in 1..rounds {
        u = hmac_sha256(pass, &u);
        for i in 0..32 {
            out[i] ^= u[i];
        }
    }
    out
}

const VAULT_ROUNDS: u32 = 200_000;

fn seal(key: &[u8; 32], v: &Value) -> Option<Value> {
    let cipher = Aes256Gcm::new_from_slice(key).ok()?;
    let nonce_bytes: [u8; 12] = uuid::Uuid::new_v4().as_bytes()[..12].try_into().ok()?;
    let ct = cipher.encrypt(Nonce::from_slice(&nonce_bytes), v.to_string().as_bytes()).ok()?;
    let mut blob = nonce_bytes.to_vec();
    blob.extend(ct);
    Some(json!({"enc": base64::engine::general_purpose::STANDARD.encode(blob), "v": 1}))
}

fn open(key: &[u8; 32], v: &Value) -> Option<Value> {
    let blob = base64::engine::general_purpose::STANDARD.decode(v["enc"].as_str()?).ok()?;
    if blob.len() < 13 {
        return None;
    }
    let cipher = Aes256Gcm::new_from_slice(key).ok()?;
    let pt = cipher.decrypt(Nonce::from_slice(&blob[..12]), &blob[12..]).ok()?;
    serde_json::from_slice(&pt).ok()
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct VaultKeyResult {
    pub ok: bool,
    /// The derived key (hex) for the app to keep in the Keychain.
    pub key_hex: Option<String>,
    pub error: Option<String>,
}

/// Set (first device) or enter (other devices) the vault passphrase. The
/// salt is the account id, so every device derives the same key; a check
/// value (hash of the key) catches a mistyped passphrase on a second device.
#[uniffi::export]
pub fn sync2_vault_unlock(passphrase: String, account_id: String) -> VaultKeyResult {
    if passphrase.chars().count() < 8 {
        return VaultKeyResult { ok: false, key_hex: None, error: Some("Use at least 8 characters".into()) };
    }
    let key = pbkdf2(passphrase.as_bytes(), format!("lumisound-vault|{account_id}").as_bytes(), VAULT_ROUNDS);
    let check = hex::encode(Sha256::digest(key));
    let stored = read(|s| s.vault_check.clone());
    if let Some(c) = stored
        && c != check
    {
        return VaultKeyResult { ok: false, key_hex: None, error: Some("That passphrase doesn't match the one your vault uses".into()) };
    }
    with(|s| s.vault_check = Some(check));
    *VAULT_KEY.lock().unwrap_or_else(PoisonError::into_inner) = Some(key);
    VaultKeyResult { ok: true, key_hex: Some(hex::encode(key)), error: None }
}

/// The key from the Keychain at launch.
#[uniffi::export]
pub fn sync2_vault_restore_key(key_hex: String) -> bool {
    let Ok(b) = hex::decode(key_hex.trim()) else { return false };
    let Ok(k) = <[u8; 32]>::try_from(b.as_slice()) else { return false };
    if read(|s| s.vault_check.clone()).is_some_and(|c| c != hex::encode(Sha256::digest(k))) {
        return false;
    }
    *VAULT_KEY.lock().unwrap_or_else(PoisonError::into_inner) = Some(k);
    true
}

#[uniffi::export]
pub fn sync2_vault_ready() -> bool {
    VAULT_KEY.lock().unwrap_or_else(PoisonError::into_inner).is_some()
}

// ---- status -----------------------------------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct SyncDeviceSeen {
    pub device_id: String,
    pub name: String,
    pub last_seen: String,
    pub this_device: bool,
}

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct SyncKindCount {
    pub kind: String,
    pub title: String,
    pub count: i64,
    pub updated: Option<String>,
}

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct SyncStatus {
    pub pending: u32,
    pub last_push: f64,
    pub last_pull: f64,
    pub last_error: Option<String>,
    pub server_version: i64,
    pub local_version: i64,
    pub kinds: Vec<SyncKindCount>,
    pub devices: Vec<SyncDeviceSeen>,
    pub open_conflicts: u32,
    pub vault_ready: bool,
}

#[uniffi::export]
pub async fn sync2_status() -> SyncStatus {
    let me = sync_device_id();
    let (pending, last_push, last_pull, last_error, cursor) = read(|s| (s.journal.len() as u32, s.last_push, s.last_pull, s.last_error.clone(), s.cursor));
    let mut st = SyncStatus { pending, last_push, last_pull, last_error, local_version: cursor, vault_ready: sync2_vault_ready(), ..Default::default() };
    if let Ok((200, b)) = crate::on_rt(async { crate::bridge::call("GET", "/user/sync2/status", None, 15.0).await }).await
        && let Ok(v) = serde_json::from_slice::<Value>(&b)
    {
        st.server_version = v["version"].as_i64().unwrap_or(0);
        st.open_conflicts = v["open_conflicts"].as_u64().unwrap_or(0) as u32;
        st.kinds = v["kinds"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|k| {
                let kind = k["kind"].as_str().unwrap_or("").to_string();
                SyncKindCount { title: kind_title(&kind).into(), kind, count: k["count"].as_i64().unwrap_or(0), updated: k["updated"].as_str().map(str::to_string) }
            })
            .collect();
        st.devices = v["devices"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|d| SyncDeviceSeen {
                device_id: d["device_id"].as_str().unwrap_or("").into(),
                name: d["name"].as_str().unwrap_or("").into(),
                last_seen: d["last_seen"].as_str().unwrap_or("").into(),
                this_device: d["device_id"].as_str() == Some(me.as_str()),
            })
            .collect();
    }
    st
}

// ---- conflicts --------------------------------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct SyncConflict {
    pub id: String,
    pub kind: String,
    pub key: String,
    pub name: String,
    /// Song ids in each version.
    pub server_songs: Vec<String>,
    pub device_songs: Vec<String>,
    pub merged_songs: Vec<String>,
    pub at: String,
}

fn songs_of(v: &Value) -> Vec<String> {
    v["songs"].as_array().into_iter().flatten().filter_map(|s| s.as_str().map(str::to_string)).collect()
}

#[uniffi::export]
pub async fn sync2_conflicts() -> Vec<SyncConflict> {
    let Ok((200, b)) = crate::on_rt(async { crate::bridge::call("GET", "/user/sync2/conflicts", None, 15.0).await }).await else { return Vec::new() };
    let v: Vec<Value> = serde_json::from_slice(&b).unwrap_or_default();
    v.into_iter()
        .map(|c| SyncConflict {
            id: c["id"].as_str().unwrap_or("").into(),
            kind: c["kind"].as_str().unwrap_or("").into(),
            key: c["key"].as_str().unwrap_or("").into(),
            name: c["merged"]["name"].as_str().or(c["server"]["name"].as_str()).unwrap_or("").into(),
            server_songs: songs_of(&c["server"]),
            device_songs: songs_of(&c["device"]),
            merged_songs: songs_of(&c["merged"]),
            at: c["at"].as_str().unwrap_or("").into(),
        })
        .collect()
}

/// choice: "merged", "server" or "device".
#[uniffi::export]
pub async fn sync2_conflict_resolve(id: String, choice: String) -> bool {
    if !matches!(choice.as_str(), "merged" | "server" | "device") {
        return false;
    }
    let path = format!("/user/sync2/conflicts/{}/resolve", urlencoding::encode(&id));
    let body = serde_json::to_vec(&json!({"choice": choice})).ok();
    matches!(crate::on_rt(async move { crate::bridge::call("POST", &path, body, 15.0).await }).await, Ok((200, _)))
}

// ---- devices ----------------------------------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct AccountDevice {
    pub device_id: String,
    pub name: String,
    pub model: String,
    pub platform: String,
    pub first_seen: String,
    pub last_seen: String,
    pub this_device: bool,
}

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct DeviceRegisterResult {
    pub ok: bool,
    pub new_device: bool,
    pub signed_out: bool,
}

/// At sign-in and launch. `model`: hw.machine is read here when empty.
#[uniffi::export]
pub async fn sync2_register_device(name: String, model: String, platform: String) -> DeviceRegisterResult {
    let model = if model.is_empty() { crate::bugreport::model_name(&crate::devprofile::device_class().model_identifier) } else { model };
    let body = serde_json::to_vec(&json!({"device_id": sync_device_id(), "name": name, "model": model, "platform": platform})).ok();
    match crate::on_rt(async move { crate::bridge::call("POST", "/user/sync2/devices/register", body, 15.0).await }).await {
        Ok((200, b)) => {
            let v: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
            DeviceRegisterResult { ok: true, new_device: v["new"].as_bool().unwrap_or(false), signed_out: false }
        }
        Ok((401, _)) => DeviceRegisterResult { ok: false, new_device: false, signed_out: true },
        _ => DeviceRegisterResult::default(),
    }
}

#[uniffi::export]
pub async fn sync2_devices() -> Vec<AccountDevice> {
    let me = sync_device_id();
    let Ok((200, b)) = crate::on_rt(async { crate::bridge::call("GET", "/user/sync2/devices", None, 15.0).await }).await else { return Vec::new() };
    let v: Vec<Value> = serde_json::from_slice(&b).unwrap_or_default();
    v.into_iter()
        .map(|d| AccountDevice {
            this_device: d["device_id"].as_str() == Some(me.as_str()),
            device_id: d["device_id"].as_str().unwrap_or("").into(),
            name: d["name"].as_str().unwrap_or("").into(),
            model: d["model"].as_str().unwrap_or("").into(),
            platform: d["platform"].as_str().unwrap_or("").into(),
            first_seen: d["first_seen"].as_str().unwrap_or("").into(),
            last_seen: d["last_seen"].as_str().unwrap_or("").into(),
        })
        .collect()
}

#[uniffi::export]
pub async fn sync2_device_rename(device_id: String, name: String) -> bool {
    let path = format!("/user/sync2/devices/{}", urlencoding::encode(&device_id));
    let body = serde_json::to_vec(&json!({"name": name})).ok();
    matches!(crate::on_rt(async move { crate::bridge::call("PUT", &path, body, 15.0).await }).await, Ok((200, _)))
}

/// Sign another device out (it gets a 401 on its next request).
#[uniffi::export]
pub async fn sync2_device_sign_out(device_id: String) -> bool {
    if device_id == sync_device_id() {
        return false;
    }
    let path = format!("/user/sync2/devices/{}", urlencoding::encode(&device_id));
    matches!(crate::on_rt(async move { crate::bridge::call("DELETE", &path, None, 15.0).await }).await, Ok((200, _)))
}

/// A /ws/live "device_revoked" event: is it about this device?
#[uniffi::export]
pub fn sync2_event_signs_me_out(event_json: String) -> bool {
    serde_json::from_str::<Value>(&event_json).ok().is_some_and(|v| v["type"] == "device_revoked" && v["device_id"].as_str() == Some(sync_device_id().as_str()))
}

// ---- handoff ----------------------------------------------------------------------------------

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct HandoffState {
    /// The queue as song keys (source ids or file keys) and the index playing.
    pub queue: Vec<String>,
    pub index: u32,
    pub position_secs: f64,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub was_playing: bool,
    /// Sound settings that travel (EQ preset id, boost dB, Sound Profile id).
    pub eq_preset: Option<String>,
    pub boost_db: Option<f32>,
    pub sound_profile: Option<String>,
}

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct HandoffOffer {
    pub device_name: String,
    pub state: HandoffState,
    pub updated_at: String,
}

/// Publish what's playing (on pause, every ~30 s while playing, and on
/// going to the background). Keeps at most 500 queue entries.
#[uniffi::export]
pub async fn handoff_publish(state: HandoffState) -> bool {
    let mut st = state;
    if st.queue.len() > 500 {
        let start = (st.index as usize).saturating_sub(100).min(st.queue.len() - 500);
        st.queue = st.queue[start..start + 500].to_vec();
        st.index -= start as u32;
    }
    let body = serde_json::to_vec(&st).ok();
    matches!(crate::on_rt(async move { crate::bridge::call("PUT", "/user/handoff", body, 15.0).await }).await, Ok((200, _)))
}

/// Another device's session to continue here (None when it's this device's own or older than 12 h).
#[uniffi::export]
pub async fn handoff_fetch() -> Option<HandoffOffer> {
    let Ok((200, b)) = crate::on_rt(async { crate::bridge::call("GET", "/user/handoff", None, 15.0).await }).await else { return None };
    let v: Value = serde_json::from_slice(&b).ok()?;
    if v.is_null() {
        return None;
    }
    Some(HandoffOffer {
        device_name: v["device_name"].as_str().unwrap_or("another device").into(),
        state: serde_json::from_value(v["state"].clone()).ok()?,
        updated_at: v["updated_at"].as_str().unwrap_or("").into(),
    })
}

// ---- restore points ---------------------------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct RestorePoint {
    pub id: String,
    pub day: String,
    pub records: u32,
}

#[uniffi::export]
pub async fn sync2_restore_points() -> Vec<RestorePoint> {
    let Ok((200, b)) = crate::on_rt(async { crate::bridge::call("GET", "/user/sync2/snapshots", None, 15.0).await }).await else { return Vec::new() };
    let v: Vec<Value> = serde_json::from_slice(&b).unwrap_or_default();
    v.into_iter().map(|p| RestorePoint { id: p["id"].as_str().unwrap_or("").into(), day: p["day"].as_str().unwrap_or("").into(), records: p["records"].as_u64().unwrap_or(0) as u32 }).collect()
}

#[uniffi::export]
pub async fn sync2_restore_point_now() -> bool {
    matches!(crate::on_rt(async { crate::bridge::call("POST", "/user/sync2/snapshots", None, 15.0).await }).await, Ok((200, _)))
}

/// Restores the account to a point (today's state is saved first). The app
/// pulls afterwards; this resets the cursor so everything comes down again.
#[uniffi::export]
pub async fn sync2_restore(point_id: String) -> bool {
    let path = format!("/user/sync2/snapshots/{}/restore", urlencoding::encode(&point_id));
    let ok = matches!(crate::on_rt(async move { crate::bridge::call("POST", &path, None, 60.0).await }).await, Ok((200, _)));
    if ok {
        sync2_reset_cursor();
    }
    ok
}

// ---- download on all devices ------------------------------------------------------------------

/// Mark songs (source ids like "youtube:abc") to download on every device.
#[uniffi::export]
pub fn download_everywhere(source_ids: Vec<String>, on: bool) -> u32 {
    let mut n = 0;
    for id in source_ids.into_iter().filter(|s| !s.is_empty()).take(2000) {
        let body = on.then(|| json!({"source_id": id, "added": crate::store::now()}).to_string());
        if sync2_record_change("download_set".into(), id, body, !on) {
            n += 1;
        }
    }
    n
}

// ---- export / import --------------------------------------------------------------------------

/// Writes the whole account (server export + this device's core extras) to
/// a zip at `path`. Returns an error message.
#[uniffi::export]
pub async fn account_export(path: String) -> Option<String> {
    let res = crate::on_rt(async { crate::bridge::call("GET", "/user/sync2/export", None, 120.0).await }).await;
    let server = match res {
        Ok((200, b)) => b,
        Ok((429, _)) => return Some("You can export a few times a day — try again tomorrow".into()),
        Ok((s, _)) => return Some(format!("The server said {s}")),
        Err(e) => return Some(e.to_string()),
    };
    let extras = crate::extras::sync_blob().unwrap_or_else(|| "{}".into());
    let readme = "Lumisound account export\n\naccount.json  — profile, synced records, playlists, listening history\nextras.json   — ratings, start/end points, saved queues and locks from this device\n\nImport it in Settings → Account → Import, on any device.\n";
    let out = (|| -> std::io::Result<()> {
        let f = std::fs::File::create(&path)?;
        let mut z = zip::ZipWriter::new(f);
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        use std::io::Write;
        for (name, bytes) in [("account.json", server.as_slice()), ("extras.json", extras.as_bytes()), ("README.txt", readme.as_bytes())] {
            z.start_file(name, opts).map_err(std::io::Error::other)?;
            z.write_all(bytes)?;
        }
        z.finish().map_err(std::io::Error::other)?;
        Ok(())
    })();
    out.err().map(|e| e.to_string())
}

/// Imports an export zip (or a bare account.json). Adds and updates, never deletes.
#[uniffi::export]
pub async fn account_import(path: String) -> Option<String> {
    let (account, extras) = match read_export(&path) {
        Ok(x) => x,
        Err(e) => return Some(e),
    };
    let v: Value = match serde_json::from_slice(&account) {
        Ok(v) => v,
        Err(_) => return Some("That isn't a Lumisound export".into()),
    };
    if v["format"] != "lumisound-account" {
        return Some("That isn't a Lumisound export".into());
    }
    let body = serde_json::to_vec(&json!({"format": "lumisound-account", "records": v["records"]})).ok();
    match crate::on_rt(async move { crate::bridge::call("POST", "/user/sync2/import", body, 120.0).await }).await {
        Ok((200, _)) => {}
        Ok((s, _)) => return Some(format!("The server said {s}")),
        Err(e) => return Some(e.to_string()),
    }
    if let Some(x) = extras {
        crate::extras::merge_sync_blob(&String::from_utf8_lossy(&x));
    }
    sync2_reset_cursor();
    None
}

fn read_export(path: &str) -> Result<(Vec<u8>, Option<Vec<u8>>), String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    if bytes.starts_with(b"PK") {
        use std::io::Read;
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_| "That zip can't be read".to_string())?;
        let mut get = |name: &str| -> Option<Vec<u8>> {
            let mut f = z.by_name(name).ok()?;
            if f.size() > 256 * 1024 * 1024 {
                return None;
            }
            let mut b = Vec::new();
            f.read_to_end(&mut b).ok()?;
            Some(b)
        };
        let account = get("account.json").ok_or("No account.json in that zip")?;
        Ok((account, get("extras.json")))
    } else {
        Ok((bytes, None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pbkdf2_matches_rfc_vector() {
        // RFC 7914 §11 PBKDF2-HMAC-SHA256 ("passwd", "salt", c = 1): first 32 bytes.
        let k = pbkdf2(b"passwd", b"salt", 1);
        assert_eq!(hex::encode(k), "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc");
    }

    #[test]
    fn seal_round_trip_and_wrong_key() {
        let k = [7u8; 32];
        let v = json!({"songs": ["a", "b"]});
        let s = seal(&k, &v).unwrap();
        assert!(s["enc"].is_string());
        assert_eq!(open(&k, &s), Some(v));
        assert_eq!(open(&[8u8; 32], &s), None);
    }

    #[test]
    fn journal_coalesces_and_respects_selective_sync() {
        let (_g, _d) = crate::store::test_store();
        sync2_forget();
        assert!(sync2_record_change("eq".into(), "custom".into(), Some(r#"{"bands":[1]}"#.into()), false));
        assert!(sync2_record_change("eq".into(), "custom".into(), Some(r#"{"bands":[2]}"#.into()), false));
        assert!(!sync2_record_change("nope".into(), "x".into(), Some("{}".into()), false));
        assert!(!sync2_record_change("eq".into(), "x".into(), None, false), "a body or a delete");
        assert_eq!(read(|s| s.journal.len()), 1);
        assert_eq!(read(|s| s.journal["eq|custom"].body.clone()), Some(json!({"bands": [2]})));
        sync2_set_kind("eq".into(), false);
        assert_eq!(read(|s| s.journal.len()), 0);
        assert!(!sync2_record_change("eq".into(), "custom".into(), Some("{}".into()), false));
        assert!(!sync2_kinds().iter().find(|k| k.kind == "eq").unwrap().on);
        sync2_set_kind("eq".into(), true);
        assert!(sync2_kinds().iter().all(|k| k.on));
    }

    #[test]
    fn vault_records_never_leave_unsealed() {
        let (_g, _d) = crate::store::test_store();
        sync2_forget();
        sync2_record_change("vault".into(), "songs".into(), Some(r#"{"ids":["a"]}"#.into()), false);
        sync2_record_change("pref".into(), "x".into(), Some("1".into()), false);
        let (_, batch) = take_batch().unwrap();
        assert_eq!(batch.len(), 1, "no key: vault waits");
        assert_eq!(batch[0].kind, "pref");
        with(|s| {
            s.inflight_op = None;
            s.inflight_keys.clear();
        });
        let r = sync2_vault_unlock("correct horse".into(), "acct".into());
        assert!(r.ok);
        let (_, batch) = take_batch().unwrap();
        let v = batch.iter().find(|p| p.kind == "vault").unwrap();
        assert!(v.body.as_ref().unwrap()["enc"].is_string());
        assert!(!sync2_vault_unlock("wrong pass!".into(), "acct".into()).ok, "check value catches a typo");
        assert!(sync2_vault_restore_key(r.key_hex.unwrap()));
    }

    #[test]
    fn revoke_event_matches_this_device_only() {
        let (_g, _d) = crate::store::test_store();
        let me = sync_device_id();
        assert!(sync2_event_signs_me_out(json!({"type": "device_revoked", "device_id": me}).to_string()));
        assert!(!sync2_event_signs_me_out(json!({"type": "device_revoked", "device_id": "other"}).to_string()));
    }
}
