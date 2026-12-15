//! Live Activity (Lock Screen card + Dynamic Island) for the now-playing track.
//!
//! Two parts:
//!
//! 1. [`LiveActivityPlanner`]: every decision about the activity: when to
//!    start one, which one to keep (adopting cards left by an earlier run,
//!    ending duplicates and ended leftovers), when an update goes out
//!    (coalescing, per-change spacing and a sliding update budget), when a
//!    lost update is worth one resend, and what stale date and relevance the
//!    content carries. The app's `LiveActivityManager` is a thin ActivityKit
//!    shell that runs the planner's steps one at a time and reports back.
//!    Plus [`live_activity_seek_target`] for the card's tap-to-seek bar and
//!    ±15 s buttons.
//! 2. Telemetry: counters for everything the app's `LiveActivityManager` and
//!    the Live Activity / Control intents do, plus the marks the widget
//!    extension leaves in the App Group (it can't reach the network, and
//!    doesn't link this core). Summarised into one `live_activity_summary`
//!    event; the rare important moments (start failed, dismissed, Live
//!    Activities turned off) are sent at once by the app.
//!
//! Counters persist (store namespace `live_activity_counts`), so activity in
//! the background — where most Live Activity trouble happens — survives the
//! app being killed before the next summary.

use crate::store;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};

const NS: &str = "live_activity_counts";
static LOCK: Mutex<()> = Mutex::new(());

#[derive(Serialize, Deserialize, Default)]
struct Counts {
    since: f64,
    counts: BTreeMap<String, u64>,
}

fn bump(kind: &str, by: u64) {
    if kind.is_empty() || by == 0 {
        return;
    }
    let _g = LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut c: Counts = store::load(NS);
    if c.since == 0.0 {
        c.since = store::now();
    }
    *c.counts.entry(kind.to_string()).or_default() += by;
    store::save(NS, &c);
}

/// Count one occurrence of `kind` (e.g. "started", "delivered_bg", "intent.next").
#[uniffi::export]
pub fn live_activity_count(kind: String) {
    bump(&kind, 1);
}

/// Folds the widget extension's marks file into the counters and deletes it.
/// Lines are "<unix seconds> <kind> <key>"; each kind counts its lines as
/// "widget.<kind>" and its distinct keys as "widget.<kind>.distinct".
#[uniffi::export]
pub fn live_activity_ingest_marks(path: String) {
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    let _ = std::fs::remove_file(&path);
    let mut lines: BTreeMap<String, u64> = BTreeMap::new();
    let mut keys: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for line in text.lines() {
        let mut it = line.splitn(3, ' ');
        let (Some(ts), Some(kind)) = (it.next(), it.next()) else { continue };
        if ts.parse::<f64>().is_err() || kind.is_empty() || kind.len() > 40 {
            continue;
        }
        *lines.entry(kind.to_string()).or_default() += 1;
        keys.entry(kind.to_string()).or_default().insert(it.next().unwrap_or("").to_string());
    }
    for (kind, n) in lines {
        bump(&format!("widget.{kind}"), n);
        bump(&format!("widget.{kind}.distinct"), keys.get(&kind).map_or(0, |k| k.len() as u64));
    }
}

/// JSON {"periodSeconds": …, "counts": {…}} of everything counted since the
/// last summary, then starts over. None when nothing was counted.
#[uniffi::export]
pub fn live_activity_take_summary() -> Option<String> {
    let _g = LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let c: Counts = store::load(NS);
    if c.counts.values().all(|v| *v == 0) {
        return None;
    }
    store::save(NS, &Counts::default());
    let period = if c.since > 0.0 { (store::now() - c.since).max(0.0).round() } else { 0.0 };
    Some(serde_json::json!({"periodSeconds": period, "counts": c.counts}).to_string())
}

// MARK: - Planner
//
// Why this exists (2.0.0.82 telemetry: 39,634 updates in 203 five-minute
// summaries, `resend_bg` 5,184, cards stacking up). The Swift manager used to:
// - decide to `request` a new activity whenever none was listed as
//   active/stale, so the one it had just requested (not listed yet, or still
//   pending) got a twin on the next publish of the same track change;
// - ignore activities iOS had ended but still showed (the 8-hour limit, or an
//   earlier run's card), and request a second card beside them;
// - read each activity's `content` back right after `update` and resend up to
//   6 rounds whenever it hadn't caught up yet, plus every 5 s from the player
//   tick. In the background that readback lags, so it resent forever, used up
//   the update budget, and iOS then dropped the real track changes;
// - not end the card when the app was quit, and bring a card the listener
//   swiped away straight back.
//
// The planner keeps one primary activity, never requests while one exists or
// a request is in flight, ends every other card, spaces updates by how much
// they matter, caps them per minute, and resends a lost update at most once
// (twice in the foreground) per revision.

/// Coalescing: changes landing within this window go out as one update
/// (track change + artwork + play state).
const COALESCE_SECS: f64 = 0.04;
/// A just-requested activity can be missing from `Activity.activities` (or
/// pending) for a moment; it stays the primary meanwhile.
const REQUEST_GRACE_SECS: f64 = 10.0;
/// A request the app never reported back on stops blocking after this.
const REQUEST_TIMEOUT_SECS: f64 = 5.0;
/// After a failed request (e.g. the app wasn't really in the foreground).
const REQUEST_COOLDOWN_SECS: f64 = 60.0;
/// How long after an update the card's own state is checked against it.
const VERIFY_AFTER_SECS: f64 = 3.0;
/// Resends of one revision while the card shows the wrong track or play
/// state, as waits since the previous try (2026-12-14). It used to be one
/// resend in the background and then nothing until the next change, so a
/// track change iOS dropped left the card a song behind for the rest of the
/// track (or longer, with long tracks). Still bounded: four tries over ~4 min.
const RESEND_WAITS_BG: [f64; 4] = [VERIFY_AFTER_SECS, 15.0, 60.0, 180.0];
const RESEND_WAITS_FG: [f64; 3] = [VERIFY_AFTER_SECS, 10.0, 30.0];
/// Sliding window for the update budget.
const WINDOW_SECS: f64 = 60.0;
/// Seeks land this far before the end at most, so a tap on the last segment
/// doesn't end the track before the listener sees where it went.
const SEEK_END_GUARD_SECS: f64 = 1.0;

/// What the card shows: the app's `NowPlayingSnapshot`, field for field
/// where it matters to the card. Times are unix seconds.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct LiveActivityContent {
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub detail: Option<String>,
    pub is_playing: bool,
    pub is_favorite: bool,
    /// Seconds into the track at `anchor`.
    pub position: f64,
    pub duration: f64,
    /// Playback speed (1 = normal).
    pub rate: f64,
    pub anchor: f64,
    /// When the next queue track takes over if nothing changes.
    pub advance_at: Option<f64>,
    pub thumb_file: Option<String>,
    pub tint: Option<u32>,
    pub artwork_aspect: f64,
    /// Up-next track ids, in order.
    pub up_next: Vec<String>,
    pub queue_index: Option<i32>,
    pub queue_count: Option<i32>,
    /// The snapshot's publish stamp (strictly increasing).
    pub revision: i64,
}

/// `ActivityState`, plus `Pending` for anything else (scheduled, or a state
/// newer than this build knows): counted as showing.
#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveActivityPhase {
    Active,
    Stale,
    Pending,
    Ended,
    Dismissed,
}

/// One entry of `Activity<…>.activities`, as the app sees it now.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct LiveActivityHandle {
    pub id: String,
    pub phase: LiveActivityPhase,
    /// Revision of the snapshot the activity holds (`content.state.now.revision`).
    pub revision: Option<i64>,
    pub track_id: String,
    pub is_playing: bool,
}

/// Everything about the app's situation a decision depends on.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct LiveActivityEnv {
    /// Unix seconds.
    pub now: f64,
    /// The app is active (in the foreground).
    pub foreground: bool,
    /// A widget / Live Activity intent is running: iOS lets the app start and
    /// update activities from the background meanwhile, and the listener is
    /// waiting on the result.
    pub in_intent: bool,
    /// Live Activities are allowed for the app (Settings).
    pub enabled: bool,
    pub activities: Vec<LiveActivityHandle>,
}

#[derive(uniffi::Enum, Clone, Debug, PartialEq)]
pub enum LiveActivityStep {
    /// Nothing to send now. See `LiveActivityPlan::wait_ms`.
    Idle,
    /// Start one activity with the latest content.
    Request,
    /// Update this activity with the latest content.
    Update { id: String },
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct LiveActivityPlan {
    pub step: LiveActivityStep,
    /// End these first, with immediate dismissal: duplicates, ended cards
    /// still on screen, or every card when nothing should show.
    pub end_ids: Vec<String>,
    /// Revision of the content to send (0 with `Idle`).
    pub revision: i64,
    /// `ActivityContent.staleDate` (unix seconds): the next track's takeover,
    /// else just after the track's end; None while paused.
    pub stale_at: Option<f64>,
    /// `ActivityContent.relevanceScore`.
    pub relevance: f64,
    /// Ask again after this many ms (coalescing, spacing, budget, or a
    /// delivery check). None: wait for the next change.
    pub wait_ms: Option<u64>,
    /// Telemetry counters to bump (core `live_activity_count`).
    pub notes: Vec<String>,
}

/// How much a change matters to someone looking at the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Change {
    None,
    /// Up next, queue position, engine line, art shape.
    Minor,
    /// Seek / drift, speed, duration, next-track timing.
    Timeline,
    /// Track, play state, favourite, title/artist, artwork.
    Major,
}

impl Change {
    /// Minimum time since the previous update.
    fn spacing(self, foreground: bool) -> f64 {
        match (self, foreground) {
            (Change::None, _) => f64::INFINITY,
            (Change::Major, true) => 0.0,
            (Change::Major, false) => 1.0,
            (Change::Timeline, true) => 1.0,
            (Change::Timeline, false) => 5.0,
            (Change::Minor, true) => 2.0,
            (Change::Minor, false) => 20.0,
        }
    }

    /// Updates allowed per `WINDOW_SECS` (all kinds counted) before this kind waits.
    fn cap(self, foreground: bool) -> usize {
        match (self, foreground) {
            (_, true) => 30,
            (Change::Major, false) => 10,
            (Change::Timeline, false) => 6,
            (_, false) => 3,
        }
    }
}

fn safe_rate(r: f64) -> f64 {
    if r.is_finite() && r > 0.05 {
        r
    } else {
        1.0
    }
}

fn clamp_to_track(t: f64, duration: f64) -> f64 {
    let t = if t.is_finite() { t.max(0.0) } else { 0.0 };
    if duration > 0.0 {
        t.min(duration)
    } else {
        t
    }
}

/// Track position at `now`, clamped to the track (`NowPlayingSnapshot.elapsed`).
fn elapsed_at(c: &LiveActivityContent, now: f64) -> f64 {
    if !c.is_playing {
        return clamp_to_track(c.position, c.duration);
    }
    clamp_to_track(c.position + (now - c.anchor) * safe_rate(c.rate), c.duration)
}

/// When the track finishes if nothing changes; None while paused.
fn end_at(c: &LiveActivityContent) -> Option<f64> {
    if !c.is_playing || c.duration <= 0.0 {
        return None;
    }
    Some(c.anchor + (c.duration.max(c.position) - c.position) / safe_rate(c.rate))
}

/// The card goes stale (iOS redraws it) when the next track takes over, or
/// just after the track ends: the view then shows what comes next by itself.
/// Kept for the test that pins this rule; real plans use `stale_at_from`.
#[cfg(test)]
fn stale_at(c: &LiveActivityContent) -> Option<f64> {
    if !c.is_playing {
        return None;
    }
    c.advance_at.or_else(|| end_at(c).map(|e| e + 0.75))
}

/// `stale_at` as of `now`: a planned advance that is already due (playback
/// stalled after it was planned) or a track end already past would make the
/// card go stale at once and jump ahead of what is playing; use the next
/// moment that is still ahead, else none.
fn stale_at_from(c: &LiveActivityContent, now: f64) -> Option<f64> {
    if !c.is_playing {
        return None;
    }
    if let Some(a) = c.advance_at
        && a > now + 0.5
    {
        return Some(a);
    }
    end_at(c).map(|e| e + 0.75).filter(|e| *e > now + 0.5)
}

fn opt_secs_differ(a: Option<f64>, b: Option<f64>, tolerance: f64) -> bool {
    match (a, b) {
        (None, None) => false,
        (Some(x), Some(y)) => (x - y).abs() > tolerance,
        _ => true,
    }
}

fn classify(shown: &LiveActivityContent, next: &LiveActivityContent, now: f64) -> Change {
    if shown.track_id != next.track_id
        || shown.is_playing != next.is_playing
        || shown.is_favorite != next.is_favorite
        || shown.title != next.title
        || shown.artist != next.artist
        || shown.thumb_file != next.thumb_file
        || shown.tint != next.tint
    {
        return Change::Major;
    }
    if (shown.rate - next.rate).abs() > 0.001
        || (shown.duration - next.duration).abs() > 1.0
        || opt_secs_differ(shown.advance_at, next.advance_at, 1.0)
        || (elapsed_at(shown, now) - elapsed_at(next, now)).abs() > 1.5
    {
        return Change::Timeline;
    }
    if shown.detail != next.detail
        || shown.up_next != next.up_next
        || shown.queue_index != next.queue_index
        || shown.queue_count != next.queue_count
        || (shown.artwork_aspect - next.artwork_aspect).abs() > 0.01
    {
        return Change::Minor;
    }
    Change::None
}

fn showing(phase: LiveActivityPhase) -> bool {
    matches!(phase, LiveActivityPhase::Active | LiveActivityPhase::Stale | LiveActivityPhase::Pending)
}

fn phase_rank(phase: LiveActivityPhase) -> u8 {
    match phase {
        LiveActivityPhase::Active => 0,
        LiveActivityPhase::Stale => 1,
        _ => 2,
    }
}

/// Seconds → a wake-up delay in ms (at least 1).
fn ms(secs: f64) -> u64 {
    (secs.max(0.0) * 1000.0).round().clamp(1.0, 3_600_000.0) as u64
}

#[derive(Default)]
struct PlannerState {
    /// What should show; None = no card at all.
    content: Option<LiveActivityContent>,
    /// When `content` first differed from what the primary was sent.
    dirty_since: Option<f64>,
    /// The one activity this app keeps.
    primary: Option<String>,
    /// When this app requested `primary` (it may not be listed yet).
    requested_at: Option<f64>,
    /// A `Request` step was handed out and not reported back yet.
    requesting_since: Option<f64>,
    request_failed_at: Option<f64>,
    /// End every listed activity before the next request (after a failure:
    /// orphans can fill the per-app cap).
    purge: bool,
    /// Content handed out with the last Request/Update step.
    in_flight: Option<LiveActivityContent>,
    /// That step was a resend (doesn't renew the resend allowance).
    in_flight_resend: bool,
    /// What the primary was last sent, and when.
    sent: Option<LiveActivityContent>,
    sent_at: f64,
    /// Resends of `sent` so far.
    resends: u32,
    /// Resends ran out for `sent`'s revision (noted once).
    gave_up: bool,
    /// Recent update times, for the budget.
    recent: VecDeque<f64>,
    /// Ids this app ended (never adopted or updated again).
    ended: BTreeSet<String>,
    /// The listener swiped the card away while this track showed: no new
    /// card until the track changes or playback starts again.
    dismissed_track: Option<String>,
    was_foreground: bool,
    /// (reason, track) of the last skipped start, so each counts once per track.
    last_skip: Option<(String, String)>,
    /// Revision whose throttling was already noted.
    throttled_rev: Option<i64>,
}

impl PlannerState {
    fn publish(&mut self, content: Option<LiveActivityContent>, now: f64) {
        let lift = match (self.dismissed_track.as_deref(), content.as_ref()) {
            (Some(track), Some(c)) => {
                let resumed = c.is_playing && !self.content.as_ref().is_some_and(|p| p.is_playing);
                track != c.track_id || resumed
            }
            _ => false,
        };
        if lift {
            self.dismissed_track = None;
        }
        if content.is_some() && self.dirty_since.is_none() {
            self.dirty_since = Some(now);
        }
        self.content = content;
    }

    fn skip(&mut self, reason: &str, track: &str, notes: &mut Vec<String>) {
        let key = (reason.to_string(), track.to_string());
        if self.last_skip.as_ref() != Some(&key) {
            notes.push(format!("skipped_{reason}"));
            self.last_skip = Some(key);
        }
    }

    fn end_listed(&mut self, ids: impl IntoIterator<Item = String>, note: &str, plan: &mut LiveActivityPlan) {
        for id in ids {
            if self.ended.insert(id.clone()) {
                plan.end_ids.push(id);
                plan.notes.push(note.to_string());
            }
        }
    }

    fn forget_primary(&mut self) {
        self.primary = None;
        self.requested_at = None;
        self.sent = None;
        self.resends = 0;
        self.gave_up = false;
    }

    fn decide(&mut self, env: &LiveActivityEnv) -> LiveActivityPlan {
        let now = env.now;
        let mut plan = LiveActivityPlan {
            step: LiveActivityStep::Idle,
            end_ids: Vec::new(),
            revision: 0,
            stale_at: None,
            relevance: 0.0,
            wait_ms: None,
            notes: Vec::new(),
        };
        let came_forward = env.foreground && !self.was_foreground;
        self.was_foreground = env.foreground;
        if came_forward {
            // A request refused in the background (from an intent) doesn't
            // hold the card back once the app is open.
            self.request_failed_at = None;
        }
        let fg = env.foreground || env.in_intent;
        while self.recent.front().is_some_and(|t| now - *t >= WINDOW_SECS) {
            self.recent.pop_front();
        }
        // Ids this app ended stay listed for a while; forget them once gone.
        self.ended.retain(|id| env.activities.iter().any(|a| &a.id == id));
        if self.requesting_since.is_some_and(|t| now - t >= REQUEST_TIMEOUT_SECS) {
            self.requesting_since = None;
            self.in_flight = None;
        }

        // Cards iOS ended (8-hour limit, an earlier run) stay on the Lock
        // Screen for hours unless dismissed: they would sit beside the live one.
        let leftovers: Vec<String> = env
            .activities
            .iter()
            .filter(|a| a.phase == LiveActivityPhase::Ended && !self.ended.contains(&a.id))
            .map(|a| a.id.clone())
            .collect();
        self.end_listed(leftovers, "ended_leftover", &mut plan);

        let live: Vec<&LiveActivityHandle> =
            env.activities.iter().filter(|a| showing(a.phase) && !self.ended.contains(&a.id)).collect();

        let Some(content) = self.content.clone() else {
            // Nothing should show (no track, or the Lock Screen player setting).
            // Includes a just-requested primary that isn't listed yet.
            let mut all: Vec<String> = live.iter().map(|a| a.id.clone()).collect();
            if let Some(p) = self.primary.clone()
                && !all.contains(&p)
                && !self.ended.contains(&p)
            {
                all.push(p);
            }
            self.end_listed(all, "ended_no_content", &mut plan);
            self.forget_primary();
            self.dirty_since = None;
            return plan;
        };

        // Keep the primary while it's listed as showing, or briefly while a
        // fresh request hasn't been listed yet.
        if let Some(p) = self.primary.clone() {
            let keep = match env.activities.iter().find(|a| a.id == p) {
                Some(a) => showing(a.phase) && !self.ended.contains(&p),
                None => !self.ended.contains(&p) && self.requested_at.is_some_and(|t| now - t < REQUEST_GRACE_SECS),
            };
            if !keep {
                self.forget_primary();
            }
        }
        // Adopt one that's already showing (an earlier run's card, or one
        // that was listed late): the most current one wins.
        if self.primary.is_none() {
            let best = live
                .iter()
                .min_by_key(|a| (phase_rank(a.phase), std::cmp::Reverse(a.revision.unwrap_or(i64::MIN))))
                .map(|a| a.id.clone());
            if let Some(id) = best {
                self.primary = Some(id);
                self.requested_at = None;
                self.sent = None;
                self.resends = 0;
                self.gave_up = false;
                plan.notes.push("adopted".into());
            }
        }
        // Every other showing card is a duplicate.
        let primary = self.primary.clone();
        let extras: Vec<String> =
            live.iter().filter(|a| Some(&a.id) != primary.as_ref()).map(|a| a.id.clone()).collect();
        self.end_listed(extras, "duplicate_ended", &mut plan);

        let Some(primary) = primary else {
            self.plan_request(env, &content, fg, &mut plan);
            return plan;
        };
        if self.requesting_since.is_some() {
            // A request is being carried out: its report comes first.
            plan.wait_ms = Some(50);
            return plan;
        }

        let handle = env.activities.iter().find(|a| a.id == primary);
        let shown_rev = handle.and_then(|h| h.revision);
        // Adopted (or just listed): it may already hold the latest content.
        if self.sent.is_none() && shown_rev == Some(content.revision) {
            self.sent = Some(content.clone());
            self.sent_at = now;
        }
        // Back in the foreground: a card still on an older revision than the
        // one it was sent gets it again (once), whatever the budget said.
        if came_forward {
            self.resends = 0;
            self.gave_up = false;
            if let (Some(s), Some(r)) = (self.sent.as_ref(), shown_rev)
                && r != s.revision
            {
                self.sent = None;
            }
        }

        let change = match self.sent.as_ref() {
            None => Change::Major,
            Some(s) => classify(s, &content, now),
        };

        if change == Change::None {
            self.dirty_since = None;
            self.check_delivery(env, handle, &primary, &content, fg, &mut plan);
            return plan;
        }

        // Coalesce a burst of publishes into one update.
        if let Some(dirty) = self.dirty_since
            && now - dirty < COALESCE_SECS
        {
            plan.wait_ms = Some(ms(COALESCE_SECS - (now - dirty)));
            return plan;
        }
        if self.sent.is_some() {
            let spacing = if env.in_intent { 0.0 } else { change.spacing(fg) };
            let since = now - self.sent_at;
            if since < spacing {
                plan.wait_ms = Some(ms(spacing - since));
                return plan;
            }
        }
        if self.recent.len() >= change.cap(fg) {
            if self.throttled_rev != Some(content.revision) {
                self.throttled_rev = Some(content.revision);
                plan.notes.push(if fg { "throttled_fg" } else { "throttled_bg" }.into());
            }
            let oldest = self.recent.front().copied().unwrap_or(now);
            plan.wait_ms = Some(ms(oldest + WINDOW_SECS - now));
            return plan;
        }

        plan.notes.push("update_sent".into());
        if self.sent.as_ref().is_some_and(|s| s.track_id != content.track_id) {
            plan.notes.push("update_track".into());
        }
        self.hand_out(LiveActivityStep::Update { id: primary }, &content, false, now, &mut plan);
        plan
    }

    /// No primary: start one if iOS and the listener allow it.
    fn plan_request(&mut self, env: &LiveActivityEnv, content: &LiveActivityContent, fg: bool, plan: &mut LiveActivityPlan) {
        let now = env.now;
        if self.requesting_since.is_some() {
            plan.wait_ms = Some(50);
            return;
        }
        if self.purge {
            // After a failed request, orphans (pending, or from earlier runs)
            // may fill the per-app cap: clear everything listed.
            self.purge = false;
            let all: Vec<String> = env
                .activities
                .iter()
                .filter(|a| a.phase != LiveActivityPhase::Dismissed)
                .map(|a| a.id.clone())
                .collect();
            self.end_listed(all, "orphan_ended", plan);
        }
        let blocked = if !env.enabled {
            Some("disabled")
        } else if self.dismissed_track.as_deref() == Some(content.track_id.as_str()) {
            Some("dismissed")
        } else if !content.is_playing {
            // A card starts with playback, not on launch/restore or while paused.
            Some("paused")
        } else if !fg {
            // iOS only lets an app start one from the foreground or an intent.
            Some("background")
        } else {
            None
        };
        if let Some(reason) = blocked {
            self.skip(reason, &content.track_id, &mut plan.notes);
            self.dirty_since = None;
            return;
        }
        if let Some(failed) = self.request_failed_at {
            let left = REQUEST_COOLDOWN_SECS - (now - failed);
            if left > 0.0 {
                self.skip("cooldown", &content.track_id, &mut plan.notes);
                self.dirty_since = None;
                plan.wait_ms = Some(ms(left));
                return;
            }
        }
        // Coalesce: a track change publishes several times in a few ms.
        if let Some(dirty) = self.dirty_since
            && now - dirty < COALESCE_SECS
        {
            plan.wait_ms = Some(ms(COALESCE_SECS - (now - dirty)));
            return;
        }
        self.requesting_since = Some(now);
        self.hand_out(LiveActivityStep::Request, content, false, now, plan);
    }

    /// The card holds an older revision than the one it was sent: resend the
    /// latest on a short schedule (`RESEND_WAITS_*`), and only while it shows
    /// the wrong track or play state. Never a loop.
    fn check_delivery(
        &mut self,
        env: &LiveActivityEnv,
        handle: Option<&LiveActivityHandle>,
        primary: &str,
        content: &LiveActivityContent,
        fg: bool,
        plan: &mut LiveActivityPlan,
    ) {
        let (Some(h), Some(sent)) = (handle, self.sent.as_ref()) else { return };
        let Some(shown) = h.revision else { return };
        if shown == sent.revision || self.gave_up {
            return;
        }
        let wrong = h.track_id != sent.track_id || h.is_playing != sent.is_playing;
        if !wrong {
            return;
        }
        let waits: &[f64] = if fg { &RESEND_WAITS_FG } else { &RESEND_WAITS_BG };
        let Some(&wait) = waits.get(self.resends as usize) else {
            self.gave_up = true;
            plan.notes.push("resend_gave_up".into());
            return;
        };
        let since = env.now - self.sent_at;
        if since < wait {
            plan.wait_ms = Some(ms(wait - since));
            return;
        }
        if self.recent.len() >= Change::Major.cap(fg) {
            return;
        }
        self.resends += 1;
        plan.notes.push(if fg { "resend_fg" } else { "resend_bg" }.into());
        plan.notes.push("update_sent".into());
        self.hand_out(LiveActivityStep::Update { id: primary.to_string() }, content, true, env.now, plan);
    }

    fn hand_out(&mut self, step: LiveActivityStep, content: &LiveActivityContent, resend: bool, now: f64, plan: &mut LiveActivityPlan) {
        plan.step = step;
        plan.revision = content.revision;
        plan.stale_at = stale_at_from(content, now);
        plan.relevance = if content.is_playing { 100.0 } else { 50.0 };
        self.in_flight = Some(content.clone());
        self.in_flight_resend = resend;
    }

    fn take_in_flight(&mut self, revision: i64) -> Option<LiveActivityContent> {
        let c = self.in_flight.take();
        match c {
            Some(c) if c.revision == revision => Some(c),
            _ => self.content.clone().filter(|c| c.revision == revision),
        }
    }

    fn delivered(&mut self, revision: i64, now: f64) {
        let resend = std::mem::take(&mut self.in_flight_resend);
        if let Some(c) = self.take_in_flight(revision) {
            self.sent = Some(c);
        }
        self.sent_at = now;
        self.recent.push_back(now);
        if !resend {
            self.resends = 0;
            self.gave_up = false;
        }
        let latest = self.content.as_ref().map(|c| c.revision);
        self.dirty_since = if latest == Some(revision) { None } else { Some(now) };
    }

    fn settled(&self) -> bool {
        self.dirty_since.is_none() && self.requesting_since.is_none()
    }
}

/// Decides everything about the now-playing Live Activity; the app's
/// `LiveActivityManager` executes the steps (ActivityKit) one at a time and
/// reports what happened.
///
/// Loop on the app side: after every `publish` (and on a timer when a plan
/// says `wait_ms`), call `decide` with the current `Activity.activities`; end
/// `end_ids`; run the step; report `requested` / `request_failed` /
/// `updated` / `lost`; call `decide` again until it says `Idle`.
#[derive(uniffi::Object, Default)]
pub struct LiveActivityPlanner {
    state: Mutex<PlannerState>,
}

#[uniffi::export]
impl LiveActivityPlanner {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// What the card should show now; None ends every card (no track, or
    /// the Lock Screen player setting is off).
    pub fn publish(&self, content: Option<LiveActivityContent>, now: f64) {
        self.lock().publish(content, now);
    }

    /// The next step.
    pub fn decide(&self, env: LiveActivityEnv) -> LiveActivityPlan {
        self.lock().decide(&env)
    }

    /// `Activity.request` succeeded.
    pub fn requested(&self, id: String, revision: i64, now: f64) {
        let mut s = self.lock();
        s.requesting_since = None;
        s.request_failed_at = None;
        s.primary = Some(id);
        s.requested_at = Some(now);
        s.sent = None;
        s.in_flight_resend = false;
        s.delivered(revision, now);
        s.resends = 0;
        s.gave_up = false;
    }

    /// `Activity.request` threw.
    pub fn request_failed(&self, now: f64) {
        let mut s = self.lock();
        s.requesting_since = None;
        s.in_flight = None;
        s.in_flight_resend = false;
        s.request_failed_at = Some(now);
        s.purge = true;
    }

    /// `update` returned for `id`.
    pub fn updated(&self, id: String, revision: i64, now: f64) {
        let mut s = self.lock();
        if s.primary.as_deref() == Some(id.as_str()) {
            s.delivered(revision, now);
        } else {
            s.in_flight = None;
        }
    }

    /// The app couldn't find `id` to update (or had nothing to send): forget
    /// it as the primary. No penalty.
    pub fn lost(&self, id: String) {
        let mut s = self.lock();
        s.in_flight = None;
        s.requesting_since = None;
        if s.primary.as_deref() == Some(id.as_str()) {
            s.forget_primary();
        }
    }

    /// An activity ended outside the app: swiped away by the listener
    /// (`by_user`), or ended by iOS. A swiped-away card isn't brought back
    /// until the track changes or playback starts again.
    pub fn closed(&self, id: String, by_user: bool) {
        let mut s = self.lock();
        if by_user {
            s.dismissed_track = s.content.as_ref().map(|c| c.track_id.clone());
        }
        if s.primary.as_deref() == Some(id.as_str()) {
            s.forget_primary();
        }
    }

    /// Nothing is waiting to go out (used before an intent returns).
    pub fn settled(&self) -> bool {
        self.lock().settled()
    }
}

impl LiveActivityPlanner {
    fn lock(&self) -> std::sync::MutexGuard<'_, PlannerState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Track position of `content` at `now` (unix seconds), clamped to the track.
#[uniffi::export]
pub fn live_activity_elapsed(content: LiveActivityContent, now: f64) -> f64 {
    elapsed_at(&content, now)
}

/// A seek from the Live Activity: the bar's segments jump to a fraction of
/// the track, the ±15 s buttons move by seconds.
#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq)]
pub enum LiveActivitySeek {
    ToFraction { fraction: f64 },
    By { seconds: f64 },
}

/// Where a Live Activity seek lands (seconds), or None to ignore it: the
/// card showed a different track than the one playing now (`intent_track_id`
/// non-empty and not `current_track_id`), the length is unknown, or the
/// input isn't a number. Lands at least 1 s before the end.
#[uniffi::export]
pub fn live_activity_seek_target(
    seek: LiveActivitySeek,
    intent_track_id: String,
    current_track_id: String,
    position: f64,
    duration: f64,
) -> Option<f64> {
    if current_track_id.is_empty() || (!intent_track_id.is_empty() && intent_track_id != current_track_id) {
        return None;
    }
    if !duration.is_finite() || duration <= 0.0 {
        return None;
    }
    let last = (duration - SEEK_END_GUARD_SECS).max(0.0);
    let target = match seek {
        LiveActivitySeek::ToFraction { fraction } if fraction.is_finite() => fraction.clamp(0.0, 1.0) * duration,
        LiveActivitySeek::By { seconds } if seconds.is_finite() && position.is_finite() => position + seconds,
        _ => return None,
    };
    Some(target.clamp(0.0, last))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_marks_and_summary() {
        let (_g, d) = store::test_store();
        live_activity_count("started".into());
        live_activity_count("started".into());
        live_activity_count("delivered_bg".into());
        let marks = d.join("LiveActivityMarks.log");
        std::fs::write(&marks, "1700000000 self_advance a->b\n1700000001 self_advance a->b\n1700000002 self_advance b->c\njunk\n1 finished x\n").unwrap();
        live_activity_ingest_marks(marks.to_string_lossy().into_owned());
        assert!(!marks.exists());
        let s: serde_json::Value = serde_json::from_str(&live_activity_take_summary().unwrap()).unwrap();
        let c = &s["counts"];
        assert_eq!((c["started"].as_u64(), c["delivered_bg"].as_u64()), (Some(2), Some(1)));
        assert_eq!((c["widget.self_advance"].as_u64(), c["widget.self_advance.distinct"].as_u64()), (Some(3), Some(2)));
        assert_eq!(c["widget.finished"].as_u64(), Some(1));
        assert!(live_activity_take_summary().is_none());
    }

    // MARK: Planner

    const T0: f64 = 1_800_000_000.0;

    fn track(id: &str, rev: i64, playing: bool, at: f64) -> LiveActivityContent {
        LiveActivityContent {
            track_id: id.into(),
            title: format!("Title {id}"),
            artist: "Artist".into(),
            detail: None,
            is_playing: playing,
            is_favorite: false,
            position: 0.0,
            duration: 200.0,
            rate: 1.0,
            anchor: at,
            advance_at: None,
            thumb_file: Some(format!("thumb-{id}.jpg")),
            tint: Some(0x336699),
            artwork_aspect: 1.0,
            up_next: vec![],
            queue_index: Some(1),
            queue_count: Some(10),
            revision: rev,
        }
    }

    fn handle(id: &str, phase: LiveActivityPhase, rev: Option<i64>, track: &str) -> LiveActivityHandle {
        LiveActivityHandle { id: id.into(), phase, revision: rev, track_id: track.into(), is_playing: true }
    }

    fn env(now: f64, fg: bool, acts: Vec<LiveActivityHandle>) -> LiveActivityEnv {
        LiveActivityEnv { now, foreground: fg, in_intent: false, enabled: true, activities: acts }
    }

    fn is_update(p: &LiveActivityPlan, id: &str) -> bool {
        p.step == LiveActivityStep::Update { id: id.into() }
    }

    /// Runs `decide` (and reports each step as carried out) until idle.
    /// Returns every step taken.
    fn drive(p: &LiveActivityPlanner, e: &LiveActivityEnv) -> Vec<LiveActivityPlan> {
        let mut out = Vec::new();
        for _ in 0..10 {
            let plan = p.decide(e.clone());
            let step = plan.step.clone();
            let rev = plan.revision;
            out.push(plan);
            match step {
                LiveActivityStep::Idle => break,
                LiveActivityStep::Request => p.requested("new".into(), rev, e.now),
                LiveActivityStep::Update { id } => p.updated(id, rev, e.now),
            }
        }
        out
    }

    #[test]
    fn starts_once_and_never_twins_a_fresh_request() {
        let p = LiveActivityPlanner::new();
        p.publish(Some(track("a", 1, true, T0)), T0);
        // Coalescing first.
        let first = p.decide(env(T0, true, vec![]));
        assert_eq!(first.step, LiveActivityStep::Idle);
        assert_eq!(first.wait_ms, Some(40));
        let req = p.decide(env(T0 + 0.05, true, vec![]));
        assert_eq!(req.step, LiveActivityStep::Request);
        assert_eq!(req.revision, 1);
        // Asked again before the app reported back: no second request.
        assert_eq!(p.decide(env(T0 + 0.06, true, vec![])).step, LiveActivityStep::Idle);
        p.requested("x1".into(), 1, T0 + 0.07);
        // The same track change publishes again (artwork) while the new
        // activity isn't listed yet: it's updated, not requested again.
        p.publish(Some(LiveActivityContent { thumb_file: Some("other.jpg".into()), ..track("a", 2, true, T0) }), T0 + 0.1);
        let steps = drive(&p, &env(T0 + 0.2, true, vec![]));
        assert!(steps.iter().all(|s| s.step != LiveActivityStep::Request));
        assert!(is_update(&steps[0], "x1"));
        // Listed late as pending: still the primary, nothing ended.
        let plan = p.decide(env(T0 + 0.3, true, vec![handle("x1", LiveActivityPhase::Pending, Some(2), "a")]));
        assert_eq!(plan.step, LiveActivityStep::Idle);
        assert!(plan.end_ids.is_empty());
    }

    #[test]
    fn ends_duplicates_and_keeps_the_newest() {
        let p = LiveActivityPlanner::new();
        p.publish(Some(track("b", 50, true, T0)), T0);
        let acts = vec![
            handle("old", LiveActivityPhase::Active, Some(10), "a"),
            handle("newer", LiveActivityPhase::Active, Some(40), "a"),
            handle("stale", LiveActivityPhase::Stale, Some(45), "a"),
            handle("gone", LiveActivityPhase::Dismissed, Some(5), "a"),
        ];
        let plan = p.decide(env(T0 + 0.05, true, acts.clone()));
        let mut ended = plan.end_ids.clone();
        ended.sort();
        assert_eq!(ended, vec!["old".to_string(), "stale".to_string()]);
        assert!(is_update(&plan, "newer"));
        assert!(plan.notes.contains(&"adopted".to_string()));
        assert_eq!(plan.notes.iter().filter(|n| *n == "duplicate_ended").count(), 2);
        p.updated("newer".into(), 50, T0 + 0.06);
        // The ended ones are still listed for a moment: not ended twice, not adopted.
        let again = p.decide(env(T0 + 0.1, true, acts));
        assert!(again.end_ids.is_empty());
        assert_eq!(again.step, LiveActivityStep::Idle);
    }

    #[test]
    fn relaunch_adopts_the_old_card_and_dismisses_ended_leftovers() {
        let p = LiveActivityPlanner::new();
        p.publish(Some(track("c", 900, false, T0)), T0);
        let acts = vec![
            handle("prev-run", LiveActivityPhase::Active, Some(800), "c"),
            handle("eight-hours", LiveActivityPhase::Ended, Some(100), "z"),
        ];
        let plan = p.decide(env(T0 + 0.05, false, acts));
        assert_eq!(plan.end_ids, vec!["eight-hours".to_string()]);
        // Paused and in the background: an existing card is still updated.
        assert!(is_update(&plan, "prev-run"));
        assert!(plan.notes.contains(&"ended_leftover".to_string()));
    }

    #[test]
    fn nothing_to_show_ends_every_card() {
        let p = LiveActivityPlanner::new();
        p.publish(None, T0);
        let acts = vec![handle("a1", LiveActivityPhase::Active, Some(1), "a"), handle("a2", LiveActivityPhase::Stale, Some(2), "a")];
        let plan = p.decide(env(T0, true, acts));
        assert_eq!(plan.end_ids.len(), 2);
        assert_eq!(plan.step, LiveActivityStep::Idle);
        assert!(p.settled());
    }

    #[test]
    fn stopping_right_after_a_request_ends_the_unlisted_card() {
        let p = LiveActivityPlanner::new();
        p.publish(Some(track("a", 1, true, T0)), T0);
        assert_eq!(p.decide(env(T0 + 0.05, true, vec![])).step, LiveActivityStep::Request);
        p.requested("fresh".into(), 1, T0 + 0.05);
        p.publish(None, T0 + 0.1);
        let plan = p.decide(env(T0 + 0.1, true, vec![]));
        assert_eq!(plan.end_ids, vec!["fresh".to_string()]);
        assert!(p.settled());
    }

    #[test]
    fn track_switch_goes_out_after_coalescing() {
        let p = LiveActivityPlanner::new();
        p.publish(Some(track("a", 1, true, T0)), T0);
        let acts = vec![handle("la", LiveActivityPhase::Active, Some(1), "a")];
        // Adopted, already holds revision 1.
        assert_eq!(p.decide(env(T0, false, acts.clone())).step, LiveActivityStep::Idle);
        p.publish(Some(track("b", 2, true, T0 + 100.0)), T0 + 100.0);
        assert_eq!(p.decide(env(T0 + 100.0, false, acts.clone())).wait_ms, Some(40));
        let plan = p.decide(env(T0 + 100.05, false, acts));
        assert!(is_update(&plan, "la"));
        assert_eq!(plan.revision, 2);
        assert!(plan.notes.contains(&"update_track".to_string()));
        // Stale date: the track's end (+0.75 s) without a planned advance.
        assert_eq!(plan.stale_at, Some(T0 + 100.0 + 200.0 + 0.75));
        assert_eq!(plan.relevance, 100.0);
    }

    #[test]
    fn rapid_skips_send_only_the_last_track() {
        let p = LiveActivityPlanner::new();
        p.publish(Some(track("a", 1, true, T0)), T0);
        let acts = vec![handle("la", LiveActivityPhase::Active, Some(1), "a")];
        p.decide(env(T0, true, acts.clone()));
        for (i, id) in ["b", "c", "d", "e", "f"].iter().enumerate() {
            let t = T0 + 50.0 + i as f64 * 0.005;
            p.publish(Some(track(id, 10 + i as i64, true, t)), t);
            let plan = p.decide(env(t, true, acts.clone()));
            assert_eq!(plan.step, LiveActivityStep::Idle, "skip {id} waits for the burst");
        }
        let plan = p.decide(env(T0 + 50.05, true, acts));
        assert!(is_update(&plan, "la"));
        assert_eq!(plan.revision, 14);
    }

    #[test]
    fn pause_resume_and_spacing() {
        let p = LiveActivityPlanner::new();
        p.publish(Some(track("a", 1, true, T0)), T0);
        let acts = vec![handle("la", LiveActivityPhase::Active, Some(1), "a")];
        p.decide(env(T0, false, acts.clone()));
        // Pause in the background goes out (major change).
        p.publish(Some(LiveActivityContent { position: 30.0, ..track("a", 2, false, T0 + 30.0) }), T0 + 30.0);
        let steps = drive(&p, &env(T0 + 30.1, false, acts.clone()));
        assert!(is_update(&steps[0], "la"));
        assert_eq!(steps[0].stale_at, None);
        assert_eq!(steps[0].relevance, 50.0);
        // Resume 0.3 s later in the background: waits out the 1 s spacing.
        p.publish(Some(LiveActivityContent { position: 30.0, ..track("a", 3, true, T0 + 30.4) }), T0 + 30.4);
        let wait = p.decide(env(T0 + 30.45, false, acts.clone()));
        assert_eq!(wait.step, LiveActivityStep::Idle);
        assert_eq!(wait.wait_ms, Some(650));
        assert!(!p.settled());
        let plan = p.decide(env(T0 + 31.2, false, acts.clone()));
        assert!(is_update(&plan, "la"));
        // Same content again (a republish): nothing sent.
        p.updated("la".into(), 3, T0 + 31.2);
        p.publish(Some(LiveActivityContent { position: 30.0, ..track("a", 4, true, T0 + 30.4) }), T0 + 32.0);
        let none = p.decide(env(T0 + 32.1, false, acts));
        assert_eq!(none.step, LiveActivityStep::Idle);
        assert!(p.settled());
    }

    #[test]
    fn background_budget_caps_timeline_corrections() {
        let p = LiveActivityPlanner::new();
        p.publish(Some(track("a", 1, true, T0)), T0);
        let acts = vec![handle("la", LiveActivityPhase::Active, Some(1), "a")];
        p.decide(env(T0, false, acts.clone()));
        let mut sent = 0;
        // A stalled stream re-anchors every second for a minute.
        for i in 1..=60 {
            let t = T0 + i as f64;
            p.publish(Some(LiveActivityContent { position: 0.0, ..track("a", 1 + i, true, t) }), t);
            if let LiveActivityStep::Update { id } = p.decide(env(t + 0.05, false, acts.clone())).step {
                p.updated(id, 1 + i, t + 0.05);
                sent += 1;
            }
        }
        // 5 s spacing and at most 6 per minute in the background.
        assert!(sent <= 6, "sent {sent}");
        assert!(sent >= 5, "sent {sent}");
        // Minor changes in the background: at most one every 20 s.
        let q = LiveActivityPlanner::new();
        q.publish(Some(track("a", 1, true, T0)), T0);
        q.decide(env(T0, false, acts.clone()));
        let mut minor = 0;
        for i in 1..=60 {
            let t = T0 + i as f64;
            q.publish(Some(LiveActivityContent { up_next: vec![format!("n{i}")], ..track("a", 1 + i, true, T0) }), t);
            if let LiveActivityStep::Update { id } = q.decide(env(t + 0.05, false, acts.clone())).step {
                q.updated(id, 1 + i, t + 0.05);
                minor += 1;
            }
        }
        assert!(minor <= 3, "minor {minor}");
    }

    #[test]
    fn lost_background_update_is_resent_once_not_forever() {
        let p = LiveActivityPlanner::new();
        p.publish(Some(track("a", 1, true, T0)), T0);
        // The card never takes anything: it keeps showing revision 1 / track a.
        let acts = vec![handle("la", LiveActivityPhase::Active, Some(1), "a")];
        p.decide(env(T0, false, acts.clone()));
        p.publish(Some(track("b", 2, true, T0 + 10.0)), T0 + 10.0);
        let mut updates = 0;
        let mut t = T0 + 10.05;
        while t < T0 + 600.0 {
            let plan = p.decide(env(t, false, acts.clone()));
            if let LiveActivityStep::Update { id } = plan.step {
                p.updated(id, plan.revision, t);
                updates += 1;
            }
            t += 0.5; // the player tick
        }
        // The track change plus four spaced resends (3 s, 15 s, 60 s, 180 s),
        // then nothing for the rest of the ten minutes.
        assert_eq!(updates, 5);
        // Back in the foreground: one more try.
        let plan = p.decide(env(t, true, acts.clone()));
        assert!(is_update(&plan, "la"));
        p.updated("la".into(), plan.revision, t);
        let mut more = 0;
        for k in 1..200 {
            let tt = t + k as f64 * 0.5;
            let plan = p.decide(env(tt, true, acts.clone()));
            if let LiveActivityStep::Update { id } = plan.step {
                p.updated(id, plan.revision, tt);
                more += 1;
            }
        }
        // Foreground: at most three more (3 s, 10 s, 30 s).
        assert!(more <= 3, "foreground resends {more}");
    }

    #[test]
    fn delivered_update_is_not_resent() {
        let p = LiveActivityPlanner::new();
        p.publish(Some(track("a", 1, true, T0)), T0);
        p.decide(env(T0, false, vec![handle("la", LiveActivityPhase::Active, Some(1), "a")]));
        p.publish(Some(track("b", 2, true, T0 + 5.0)), T0 + 5.0);
        let plan = p.decide(env(T0 + 5.05, false, vec![handle("la", LiveActivityPhase::Active, Some(1), "a")]));
        assert!(is_update(&plan, "la"));
        p.updated("la".into(), 2, T0 + 5.05);
        // The readback lags for a moment: a delivery check is scheduled, nothing sent.
        let lag = p.decide(env(T0 + 5.1, false, vec![handle("la", LiveActivityPhase::Active, Some(1), "a")]));
        assert_eq!(lag.step, LiveActivityStep::Idle);
        assert!(lag.wait_ms.is_some());
        // Then it holds revision 2: nothing more.
        for k in 0..20 {
            let plan = p.decide(env(T0 + 9.0 + k as f64, false, vec![handle("la", LiveActivityPhase::Active, Some(2), "b")]));
            assert_eq!(plan.step, LiveActivityStep::Idle);
        }
    }

    #[test]
    fn start_rules_background_paused_disabled_intent() {
        let p = LiveActivityPlanner::new();
        // Paused (launch restore): no card.
        p.publish(Some(track("a", 1, false, T0)), T0);
        let plan = p.decide(env(T0 + 0.1, true, vec![]));
        assert_eq!(plan.step, LiveActivityStep::Idle);
        assert_eq!(plan.notes, vec!["skipped_paused".to_string()]);
        // Counted once per track and reason.
        assert!(p.decide(env(T0 + 0.2, true, vec![])).notes.is_empty());
        // Playing in the background: iOS wouldn't allow it.
        p.publish(Some(track("a", 2, true, T0 + 1.0)), T0 + 1.0);
        assert_eq!(p.decide(env(T0 + 1.1, false, vec![])).notes, vec!["skipped_background".to_string()]);
        // From an intent (a widget's play button) it may start.
        let mut e = env(T0 + 1.2, false, vec![]);
        e.in_intent = true;
        // (No burst pending: the skip settled it, so no coalescing wait.)
        assert_eq!(p.decide(e).step, LiveActivityStep::Request);
        // Live Activities turned off.
        let q = LiveActivityPlanner::new();
        q.publish(Some(track("a", 1, true, T0)), T0);
        let mut off = env(T0 + 0.1, true, vec![]);
        off.enabled = false;
        assert_eq!(q.decide(off).notes, vec!["skipped_disabled".to_string()]);
    }

    #[test]
    fn failed_request_cools_down_and_clears_orphans() {
        let p = LiveActivityPlanner::new();
        p.publish(Some(track("a", 1, true, T0)), T0);
        assert_eq!(p.decide(env(T0 + 0.05, true, vec![])).step, LiveActivityStep::Request);
        p.request_failed(T0 + 0.05);
        let orphans = vec![handle("o1", LiveActivityPhase::Ended, None, "x"), handle("o2", LiveActivityPhase::Dismissed, None, "x")];
        let plan = p.decide(env(T0 + 1.0, true, orphans.clone()));
        assert_eq!(plan.end_ids, vec!["o1".to_string()]);
        assert_eq!(plan.step, LiveActivityStep::Idle);
        assert!(plan.notes.contains(&"skipped_cooldown".to_string()));
        assert!(plan.wait_ms.unwrap() > 50_000);
        p.publish(Some(track("a", 2, true, T0 + 61.0)), T0 + 61.0);
        assert_eq!(p.decide(env(T0 + 61.1, true, vec![])).step, LiveActivityStep::Request);
    }

    #[test]
    fn swiped_away_card_stays_away_until_the_track_changes() {
        let p = LiveActivityPlanner::new();
        p.publish(Some(track("a", 1, true, T0)), T0);
        assert_eq!(p.decide(env(T0 + 0.05, true, vec![])).step, LiveActivityStep::Request);
        p.requested("la".into(), 1, T0 + 0.05);
        p.closed("la".into(), true);
        let gone = vec![handle("la", LiveActivityPhase::Dismissed, Some(1), "a")];
        p.publish(Some(track("a", 2, true, T0 + 5.0)), T0 + 5.0);
        let plan = p.decide(env(T0 + 5.1, true, gone.clone()));
        assert_eq!(plan.step, LiveActivityStep::Idle);
        assert!(plan.notes.contains(&"skipped_dismissed".to_string()));
        p.publish(Some(track("b", 3, true, T0 + 200.0)), T0 + 200.0);
        assert_eq!(p.decide(env(T0 + 200.1, true, gone)).step, LiveActivityStep::Request);
    }

    #[test]
    fn system_ended_card_is_dismissed_and_replaced() {
        let p = LiveActivityPlanner::new();
        p.publish(Some(track("a", 1, true, T0)), T0);
        p.decide(env(T0, true, vec![handle("la", LiveActivityPhase::Active, Some(1), "a")]));
        p.closed("la".into(), false);
        let plan = p.decide(env(T0 + 1.0, true, vec![handle("la", LiveActivityPhase::Ended, Some(1), "a")]));
        assert_eq!(plan.end_ids, vec!["la".to_string()]);
        assert_eq!(plan.step, LiveActivityStep::Request);
    }

    #[test]
    fn coming_back_to_the_foreground_repairs_a_stale_card() {
        let p = LiveActivityPlanner::new();
        p.publish(Some(track("a", 1, true, T0)), T0);
        let old = vec![handle("la", LiveActivityPhase::Active, Some(1), "a")];
        p.decide(env(T0, true, old.clone()));
        p.decide(env(T0 + 1.0, false, old.clone()));
        // A minor change in the background waits out its 20 s spacing.
        p.publish(Some(LiveActivityContent { detail: Some("x".into()), ..track("a", 2, true, T0) }), T0 + 2.0);
        let plan = p.decide(env(T0 + 2.1, false, old.clone()));
        assert_eq!(plan.step, LiveActivityStep::Idle);
        // Coming forward, it goes out with the foreground spacing.
        let fwd = p.decide(env(T0 + 30.0, true, old.clone()));
        assert!(is_update(&fwd, "la"));
        p.updated("la".into(), 2, T0 + 30.0);
        p.decide(env(T0 + 31.0, false, old.clone()));
        // Card still shows 1, sent 2 (same track & play state, so no resend in the background)...
        assert_eq!(p.decide(env(T0 + 40.0, false, old.clone())).step, LiveActivityStep::Idle);
        // ...but coming forward re-sends it.
        assert!(is_update(&p.decide(env(T0 + 50.0, true, old)), "la"));
    }

    #[test]
    fn in_intent_skips_spacing_for_a_seek() {
        let p = LiveActivityPlanner::new();
        p.publish(Some(track("a", 1, true, T0)), T0);
        let acts = vec![handle("la", LiveActivityPhase::Active, Some(1), "a")];
        p.decide(env(T0, false, acts.clone()));
        p.publish(Some(LiveActivityContent { position: 120.0, ..track("a", 2, true, T0 + 10.0) }), T0 + 10.0);
        let mut e = env(T0 + 10.05, false, acts);
        e.in_intent = true;
        let plan = p.decide(e);
        assert!(is_update(&plan, "la"));
        assert!(!plan.notes.contains(&"update_track".to_string()));
    }

    #[test]
    fn stale_date_prefers_the_planned_advance() {
        let c = LiveActivityContent { advance_at: Some(T0 + 150.0), position: 20.0, ..track("a", 1, true, T0) };
        assert_eq!(stale_at(&c), Some(T0 + 150.0));
        let half = LiveActivityContent { rate: 2.0, position: 100.0, ..track("a", 1, true, T0) };
        assert_eq!(end_at(&half), Some(T0 + 50.0));
        assert_eq!(live_activity_elapsed(half.clone(), T0 + 10.0), 120.0);
        assert_eq!(live_activity_elapsed(half, T0 + 500.0), 200.0);
        let paused = LiveActivityContent { position: 42.0, ..track("a", 1, false, T0) };
        assert_eq!(stale_at(&paused), None);
        assert_eq!(live_activity_elapsed(paused, T0 + 99.0), 42.0);
    }

    #[test]
    fn stale_date_never_in_the_past() {
        // Planned advance already due (a stall after it was planned): use the
        // track end if still ahead, else no stale date.
        let c = LiveActivityContent { advance_at: Some(T0 + 10.0), ..track("a", 1, true, T0) };
        assert_eq!(stale_at_from(&c, T0 + 20.0), Some(T0 + 200.75));
        assert_eq!(stale_at_from(&c, T0 + 300.0), None);
        assert_eq!(stale_at_from(&c, T0), Some(T0 + 10.0));
    }

    #[test]
    fn resends_are_spaced_and_bounded_in_the_background() {
        let p = LiveActivityPlanner::new();
        p.publish(Some(track("a", 1, true, T0)), T0);
        let acts = vec![handle("la", LiveActivityPhase::Active, Some(1), "a")];
        p.decide(env(T0, false, acts.clone()));
        p.publish(Some(track("b", 2, true, T0 + 10.0)), T0 + 10.0);
        let mut times = Vec::new();
        let mut t = T0 + 10.05;
        while t < T0 + 1200.0 {
            let plan = p.decide(env(t, false, acts.clone()));
            if let LiveActivityStep::Update { id } = plan.step {
                p.updated(id, plan.revision, t);
                times.push(t - (T0 + 10.05));
            }
            t += 0.5;
        }
        assert_eq!(times.len(), 5, "{times:?}");
        let gaps: Vec<f64> = times.windows(2).map(|w| w[1] - w[0]).collect();
        for (g, want) in gaps.iter().zip([3.0, 15.0, 60.0, 180.0]) {
            assert!((g - want).abs() <= 0.6, "gaps {gaps:?}");
        }
    }

    #[test]
    fn seek_targets() {
        let to = |f| LiveActivitySeek::ToFraction { fraction: f };
        let by = |s| LiveActivitySeek::By { seconds: s };
        assert_eq!(live_activity_seek_target(to(0.25), "a".into(), "a".into(), 10.0, 200.0), Some(50.0));
        assert_eq!(live_activity_seek_target(to(0.0), "a".into(), "a".into(), 10.0, 200.0), Some(0.0));
        assert_eq!(live_activity_seek_target(to(1.0), "a".into(), "a".into(), 10.0, 200.0), Some(199.0));
        assert_eq!(live_activity_seek_target(to(7.0), "".into(), "a".into(), 10.0, 200.0), Some(199.0));
        // The card showed another track.
        assert_eq!(live_activity_seek_target(to(0.5), "b".into(), "a".into(), 10.0, 200.0), None);
        assert_eq!(live_activity_seek_target(by(15.0), "".into(), "a".into(), 10.0, 200.0), Some(25.0));
        assert_eq!(live_activity_seek_target(by(-15.0), "".into(), "a".into(), 10.0, 200.0), Some(0.0));
        assert_eq!(live_activity_seek_target(by(15.0), "".into(), "a".into(), 195.0, 200.0), Some(199.0));
        assert_eq!(live_activity_seek_target(by(15.0), "".into(), "a".into(), 10.0, 0.0), None);
        assert_eq!(live_activity_seek_target(to(f64::NAN), "".into(), "a".into(), 10.0, 200.0), None);
        assert_eq!(live_activity_seek_target(by(15.0), "".into(), "".into(), 10.0, 200.0), None);
    }
}
