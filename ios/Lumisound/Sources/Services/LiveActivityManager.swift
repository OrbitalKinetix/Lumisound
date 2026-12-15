import ActivityKit
import Foundation
import UIKit

/// The Lock Screen + Dynamic Island Live Activity. A thin ActivityKit shell:
/// every decision is the core's `LiveActivityPlanner`
/// (rust/core/src/live_activity.rs) — when to start a card, which one to keep
/// (adopting a card left by an earlier run, ending duplicates and ended
/// leftovers), when an update goes out (coalescing, spacing, a per-minute
/// budget), when a lost update is worth one resend, and the stale date.
///
/// This file only turns snapshots into the core's content, lists the
/// activities iOS has, runs the planner's steps strictly one at a time (never
/// two ActivityKit calls in flight), and reports each result back. Fed only by
/// `WidgetDataService.publish`, so the card shows exactly the snapshot the
/// widgets show. Purely local (no push updates).
///
/// 2026-12-06: this replaced a Swift loop that requested a second card while
/// the first was still being listed, ignored ended cards still on screen, and
/// resent each update up to 6 rounds plus every 5 s whenever the card's
/// read-back state lagged (39,634 updates in 2.0.0.82 telemetry). iOS then
/// throttled the app and dropped the real track changes.
@MainActor
enum LiveActivityManager {
    private typealias LumiActivity = Activity<LumisoundActivityAttributes>

    private static let planner = LiveActivityPlanner()
    /// The snapshot the planner was last given: what a Request/Update sends.
    private static var latest: NowPlayingSnapshot?
    /// Activities this process requested or has seen, by id. Lets the planner
    /// see a fresh request before `Activity.activities` lists it, so it is
    /// never requested twice.
    private static var known: [String: LumiActivity] = [:]
    /// A drain loop is running (all ActivityKit calls happen inside it).
    private static var running = false
    /// When the running drain started, and which one it is. An ActivityKit
    /// call that never returns (seen while the app is suspended) used to keep
    /// `running` set for good: no update went out again that session and the
    /// card stayed on an old song. After `stuckAfter` a new drain takes over
    /// and the old one stops at its next step (2026-12-14).
    private static var runningSince: Date?
    private static var generation = 0
    private static let stuckAfter: TimeInterval = 15
    /// The planner asked to be called again later (coalescing, spacing, budget).
    private static var wakeTask: Task<Void, Never>?
    private static var inIntent = false
    private static var launched = false
    private static var lastVerify: Date?

    // MARK: Telemetry
    //
    // Counters (core `live_activity_count`, summarised by `sendSummary` with the
    // periodic diagnostics snapshot): the planner's notes for every decision,
    // plus immediate events for the moments worth seeing on their own: started,
    // start failed, dismissed by the user, ended by the system, Live Activities
    // turned on/off.

    /// Set while this app ends activities, so a .dismissed/.ended state seen by
    /// the observer can be told apart from the user swiping the card away.
    private static var endingByApp = Set<String>()
    private static var observed = Set<String>()
    private static var enablementTask: Task<Void, Never>?
    private static var loggedTrack: String?

    private static func count(_ kind: String) { liveActivityCount(kind: kind) }

    private static var stateName: String {
        UIApplication.shared.applicationState == .active ? "foreground" : "background"
    }

    /// One `live_activity_summary` event with every counter since the last one,
    /// including the widget extension's marks. Called with the periodic snapshot.
    static func sendSummary() {
        if let url = LiveActivityMarks.fileURL { liveActivityIngestMarks(path: url.path) }
        guard let json = liveActivityTakeSummary(),
              var detail = (try? JSONSerialization.jsonObject(with: Data(json.utf8))) as? [String: Any] else { return }
        let auth = ActivityAuthorizationInfo()
        detail["enabled"] = auth.areActivitiesEnabled
        detail["frequentPushesEnabled"] = auth.frequentPushesEnabled
        detail["activities"] = LumiActivity.activities.count
        detail["settingOn"] = AudioPlayerManager.showsLiveActivity
        RemoteLogger.log(category: "widget", event: "live_activity_summary", message: "Live Activity counters", detail: detail)
    }

    // MARK: Lifecycle

    /// Once at launch, after the player restored its state: adopt (or end)
    /// cards an earlier run left, follow activities iOS lists later, re-check
    /// on becoming active, and end the card when the app is quit.
    static func didLaunch() {
        guard !launched else { return }
        launched = true
        watchEnablement()
        for a in LumiActivity.activities { observe(a) }
        Task { @MainActor in
            for await a in LumiActivity.activityUpdates {
                observe(a)
                pump()
            }
        }
        let center = NotificationCenter.default
        // `willEnterForeground` arrives while still inactive; starting a card
        // needs the app active.
        _ = center.addObserver(forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { pump() }
        }
        _ = center.addObserver(forName: UIApplication.willTerminateNotification, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { endAllForTermination() }
        }
        pump()
    }

    /// The app is being quit (swiped away while playing): the music stops with
    /// it, so the card must not stay behind with a running timer. Blocks for at
    /// most 2 s — the process ends right after this returns.
    private static func endAllForTermination() {
        var all = LumiActivity.activities
        for a in known.values where !all.contains(where: { $0.id == a.id }) { all.append(a) }
        guard !all.isEmpty else { return }
        count("end.terminated")
        for a in all { endingByApp.insert(a.id) }
        let targets = all
        let done = DispatchSemaphore(value: 0)
        Task.detached {
            for a in targets { await a.end(nil, dismissalPolicy: .immediate) }
            done.signal()
        }
        _ = done.wait(timeout: .now() + 2)
    }

    // MARK: Input

    static func publish(_ snapshot: NowPlayingSnapshot) {
        guard snapshot.hasTrack, AudioPlayerManager.showsLiveActivity else {
            end(reason: snapshot.hasTrack ? "setting_off" : "no_track")
            return
        }
        watchEnablement()
        latest = snapshot
        planner.publish(content: coreContent(snapshot), now: Date().timeIntervalSince1970)
        pump()
    }

    /// Ends every card (Lock Screen player switched to the system one, or
    /// nothing to show).
    static func end(reason: String = "stopped") {
        latest = nil
        planner.publish(content: nil, now: Date().timeIntervalSince1970)
        if !LumiActivity.activities.isEmpty || !known.isEmpty { count("end." + reason) }
        pump()
    }

    /// Called every player tick: lets the planner check delivery and retry
    /// what it held back. At most every 2 s; nothing when it's already busy.
    static func verify() {
        guard latest != nil, !running || executorStuck, wakeTask == nil else { return }
        let now = Date()
        if let last = lastVerify, now.timeIntervalSince(last) < 2 { return }
        lastVerify = now
        pump()
    }

    /// Waits (up to ~2 s) until the planner has nothing left to send. Called
    /// before a widget/Live Activity intent returns: iOS redraws the card at
    /// that moment and may suspend the (paused) app right after. While this
    /// runs the planner may start and update the card from the background.
    static func flush() async {
        inIntent = true
        defer { inIntent = false }
        // A command can change the track a turn of the run loop later
        // (engine callbacks hop onto the main actor): let those land first.
        for _ in 0..<3 { await Task.yield() }
        pump()
        for _ in 0..<100 {
            if !running, planner.settled() { return }
            try? await Task.sleep(nanoseconds: 20_000_000)
        }
    }

    /// A seek from the card's tap-to-seek bar or ±15 s buttons (their intents
    /// run in this process). The core says where it lands, or that the card
    /// showed another track; the player's own seek does it.
    static func seek(_ player: AudioPlayerManager, _ request: LiveActivitySeek, trackID: String) -> Bool {
        guard let song = player.currentSong else { return false }
        let duration = player.duration > 0 ? player.duration : song.duration
        if let target = liveActivitySeekTarget(seek: request, intentTrackId: trackID, currentTrackId: song.id,
                                               position: player.position, duration: duration) {
            player.seek(to: target)
        } else {
            count("seek_ignored")
        }
        return true
    }

    // MARK: Executor

    private static var executorStuck: Bool {
        running && (runningSince.map { Date().timeIntervalSince($0) > stuckAfter } ?? false)
    }

    private static func pump() {
        wakeTask?.cancel()
        wakeTask = nil
        if running {
            // The running loop decides again after its current call, unless
            // that call has hung: then start over without it.
            guard executorStuck else { return }
            count("executor_stuck")
            appWarn("LiveActivityManager: an ActivityKit call hung for over \(Int(stuckAfter)) s; starting a fresh update loop", category: "widget")
        }
        running = true
        runningSince = Date()
        generation &+= 1
        let gen = generation
        let bgTask = UIApplication.shared.applicationState == .active ? UIBackgroundTaskIdentifier.invalid : beginBackgroundWork()
        Task { @MainActor in
            await drain(gen)
            if gen == generation {
                running = false
                runningSince = nil
            }
            endBackgroundWork(bgTask)
        }
    }

    private static func wake(after ms: UInt64) {
        wakeTask?.cancel()
        wakeTask = Task { @MainActor in
            try? await Task.sleep(nanoseconds: ms * 1_000_000)
            guard !Task.isCancelled else { return }
            wakeTask = nil
            pump()
        }
    }

    /// Decide → carry out → report, until the planner says idle.
    private static func drain(_ gen: Int) async {
        for _ in 0..<12 {
            // A newer loop took over (this one had hung): stop here.
            guard gen == generation else { return }
            let plan = planner.decide(env: environment())
            for note in plan.notes { count(note) }
            if !plan.endIds.isEmpty {
                appWarn("LiveActivityManager: ending \(plan.endIds.count) card(s) [\(plan.notes.joined(separator: ","))]", category: "widget")
                for id in plan.endIds { await endActivity(id) }
            }
            switch plan.step {
            case .idle:
                if let ms = plan.waitMs { wake(after: ms) }
                return
            case .request:
                request(plan)
            case .update(let id):
                await update(id, plan)
            }
        }
        wake(after: 50)
    }

    private static func environment() -> LiveActivityEnv {
        var seen = Set<String>()
        var handles: [LiveActivityHandle] = []
        for a in LumiActivity.activities + Array(known.values) {
            guard seen.insert(a.id).inserted else { continue }
            let held = a.content.state.now
            handles.append(LiveActivityHandle(id: a.id, phase: phase(a.activityState), revision: held.revision,
                                              trackId: held.trackID, isPlaying: held.isPlaying))
        }
        return LiveActivityEnv(now: Date().timeIntervalSince1970,
                               foreground: UIApplication.shared.applicationState == .active,
                               inIntent: inIntent,
                               enabled: ActivityAuthorizationInfo().areActivitiesEnabled,
                               activities: handles)
    }

    /// Compared rather than switched over: newer SDKs add states (scheduled
    /// activities are pending), which count as showing.
    private static func phase(_ s: ActivityState) -> LiveActivityPhase {
        if s == .active { return .active }
        if s == .stale { return .stale }
        if s == .ended { return .ended }
        if s == .dismissed { return .dismissed }
        return .pending
    }

    private static func activity(_ id: String) -> LumiActivity? {
        known[id] ?? LumiActivity.activities.first(where: { $0.id == id })
    }

    private static func request(_ plan: LiveActivityPlan) {
        let now = Date().timeIntervalSince1970
        // The content moved on while extras were being ended: decide again.
        guard let snapshot = latest, (snapshot.revision ?? 0) == plan.revision else {
            planner.lost(id: "")
            return
        }
        do {
            let a = try LumiActivity.request(
                attributes: LumisoundActivityAttributes(),
                content: activityContent(snapshot, plan),
                pushType: nil
            )
            observe(a)
            planner.requested(id: a.id, revision: plan.revision, now: now)
            count("started")
            RemoteLogger.log(category: "widget", event: "live_activity_started", message: "Live Activity started",
                             detail: ["frequentPushesEnabled": ActivityAuthorizationInfo().frequentPushesEnabled,
                                      "hasAdvanceAt": snapshot.advanceAt != nil, "upNext": snapshot.upNext?.count ?? 0,
                                      "state": stateName, "inIntent": inIntent])
        } catch {
            planner.requestFailed(now: now)
            appError("LiveActivityManager: failed to start activity: \(error.localizedDescription)", category: "widget")
            count("start_failed")
            RemoteLogger.log(category: "widget", event: "live_activity_start_failed", level: "error",
                             message: error.localizedDescription,
                             detail: ["existing": LumiActivity.activities.count, "state": stateName,
                                      "error": String(describing: error)])
        }
    }

    private static func update(_ id: String, _ plan: LiveActivityPlan) async {
        guard let snapshot = latest, (snapshot.revision ?? 0) == plan.revision else {
            planner.lost(id: "")
            return
        }
        guard let a = activity(id) else {
            planner.lost(id: id)
            return
        }
        observe(a)
        await a.update(activityContent(snapshot, plan))
        planner.updated(id: id, revision: plan.revision, now: Date().timeIntervalSince1970)
        if loggedTrack != snapshot.trackID {
            loggedTrack = snapshot.trackID
            appLog("LiveActivityManager: sent \"\(snapshot.title)\" (\(stateName))", category: "widget")
        }
    }

    private static func endActivity(_ id: String) async {
        guard let a = activity(id) else { return }
        endingByApp.insert(id)
        known[id] = nil
        await a.end(nil, dismissalPolicy: .immediate)
    }

    private static func activityContent(_ s: NowPlayingSnapshot, _ plan: LiveActivityPlan) -> ActivityContent<LumisoundActivityAttributes.ContentState> {
        // Stale date (from the core): the next track's takeover, else just
        // after the track ends. iOS redraws the card then, and the view shows
        // what comes next from the snapshot itself (`NowPlayingSnapshot.resolved`)
        // even when the app's own update doesn't get through.
        ActivityContent(
            state: LumisoundActivityAttributes.ContentState(now: s),
            staleDate: plan.staleAt.map { Date(timeIntervalSince1970: $0) },
            relevanceScore: plan.relevance
        )
    }

    private static func coreContent(_ s: NowPlayingSnapshot) -> LiveActivityContent {
        LiveActivityContent(
            trackId: s.trackID,
            title: s.title,
            artist: s.artist,
            detail: s.detail,
            isPlaying: s.isPlaying,
            isFavorite: s.isFavorite,
            position: s.position,
            duration: s.duration,
            rate: s.rate,
            anchor: s.anchor.timeIntervalSince1970,
            advanceAt: s.advanceAt?.timeIntervalSince1970,
            thumbFile: s.thumbFile,
            tint: s.tint,
            artworkAspect: s.artworkAspect,
            upNext: (s.upNext ?? []).map(\.id),
            queueIndex: s.queueIndex.map { Int32(clamping: $0) },
            queueCount: s.queueCount.map { Int32(clamping: $0) },
            revision: s.revision ?? 0
        )
    }

    // MARK: Observers

    /// Follows one activity's lifecycle: who ended it, and when it went stale.
    private static func observe(_ activity: LumiActivity) {
        known[activity.id] = activity
        guard observed.insert(activity.id).inserted else { return }
        let id = activity.id
        Task { @MainActor in
            var wasEnded = false
            for await state in activity.activityStateUpdates {
                switch state {
                case .stale:
                    count("stale")
                case .dismissed, .ended:
                    let byApp = endingByApp.contains(id)
                    let what = state == .dismissed ? "dismissed" : "ended"
                    count(byApp ? "\(what)_by_app" : "\(what)_by_system")
                    if !byApp, !wasEnded {
                        // Swiped away by the listener (dismissed while live),
                        // or ended by iOS (e.g. the 8-hour limit).
                        RemoteLogger.log(category: "widget", event: "live_activity_\(what)", level: "warning",
                                         message: "Live Activity \(what) outside the app",
                                         detail: ["state": stateName, "trackID": activity.content.state.now.trackID])
                        planner.closed(id: id, byUser: state == .dismissed)
                        pump()
                    }
                    wasEnded = true
                    if state == .dismissed {
                        known[id] = nil
                        observed.remove(id)
                        endingByApp.remove(id)
                        return
                    }
                default:
                    break
                }
            }
            known[id] = nil
            observed.remove(id)
            endingByApp.remove(id)
        }
    }

    /// Reports Live Activities being turned off/on for the app in Settings.
    private static func watchEnablement() {
        guard enablementTask == nil else { return }
        enablementTask = Task { @MainActor in
            var last = ActivityAuthorizationInfo().areActivitiesEnabled
            for await enabled in ActivityAuthorizationInfo().activityEnablementUpdates where enabled != last {
                last = enabled
                count(enabled ? "enabled_on" : "enabled_off")
                RemoteLogger.log(category: "widget", event: "live_activity_enablement", level: enabled ? "info" : "warning",
                                 message: enabled ? "Live Activities turned on" : "Live Activities turned off",
                                 detail: ["enabled": enabled])
                pump()
            }
        }
    }

    // MARK: Background time

    private static func beginBackgroundWork() -> UIBackgroundTaskIdentifier {
        var id = UIBackgroundTaskIdentifier.invalid
        id = UIApplication.shared.beginBackgroundTask(withName: "LiveActivityUpdate") {
            UIApplication.shared.endBackgroundTask(id)
        }
        return id
    }

    private static func endBackgroundWork(_ id: UIBackgroundTaskIdentifier) {
        guard id != .invalid else { return }
        UIApplication.shared.endBackgroundTask(id)
    }
}
