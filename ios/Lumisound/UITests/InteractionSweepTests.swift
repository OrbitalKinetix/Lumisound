import XCTest

/// Presses through every iPhone screen the way a person would: every button, row,
/// toggle and menu item that's on screen, page by page down the screen, then back.
/// Records, per screen:
///   crash    the app closed after a press or Back
///   error    a press led to an error message ("Couldn't load", "Something went wrong")
///   back     nothing brought the screen back (Back, Done/Cancel/Close, swipe down)
///   dead     a button press that changed nothing at all (no new screen, text or state)
///   toggle   a switch that didn't flip, or didn't flip back when pressed again
///   overlap  two pieces of text / buttons drawn over each other
///   cutoff   text that runs off the side of the screen (not inside a sideways shelf)
///   playback a track didn't start, advance, pause, skip, seek or move on at its end
///   live     the Live Activity is missing, stale, or its buttons don't work
///            (Lock Screen and Dynamic Island; the "playback" screen, SweepPlaybackTests)
/// Every finding has a screenshot; every screen also gets one per page and one of
/// each new screen a press opened. Findings and what each press did are attached as
/// "<screen> sweep.json" and written to SWEEP_DIR when set.
///
/// Account: signed in as the dedicated admin test account (LUMI_TEST_USER /
/// LUMI_TEST_PASSWORD, signed in fresh on every launch by ScreenshotMode), when the
/// secrets are set; otherwise the sweep runs signed out and says so in each report.
/// Toggles are pressed on and back off. Destructive buttons (Delete, Remove, Clear…) are
/// pressed; a confirmation they open is checked and then cancelled, so the demo library
/// survives the run. Delete Account is never pressed (it would end the test account) and
/// Log Out is the last test (testZzSignOutLast).
///
/// Run by .github/workflows/ui-sweep-ios.yml (dispatch only).
class SweepCase: XCTestCase {
    var app = XCUIApplication()

    private var screen = ""
    private var launchArgs: [String] = []
    private var findings: [[String: Any]] = []
    private var presses: [[String: Any]] = []
    /// Information that isn't a finding (e.g. what the CI simulator can't show).
    private var notes: [String] = []
    private var seen = Set<String>()
    private var pressed = Set<String>()
    private var shapeCount: [String: Int] = [:]
    private var shotCount = 0

    private static let destructive = ["delete", "remove", "trash", "log out", "sign out", "erase", "reset", "clear", "unfollow", "block", "report"]
    private static let errorWords = ["couldn't load", "could not load", "something went wrong", "failed to", "error:"]
    private static let dismissLabels = ["Done", "Cancel", "Close", "Back", "Not Now", "OK", "Dismiss"]
    /// Never pressed in the walk: Log Out has its own last test, and deleting the test
    /// account would break every later run.
    private static let neverPress = ["delete account", "delete my account", "log out", "sign out"]
    private static let pressTypes: Set<XCUIElement.ElementType> = [.button, .cell, .link, .switch]
    /// Playback transport: changes what's playing where it is.
    private static let inPlace = ["forward.fill", "backward.fill", "repeat", "shuffle", "next track", "previous track"]
    /// Refresh/rescan: with nothing new on disk or the server, nothing visible changes.
    private static let quietWork = ["arrow.clockwise", "refresh", "profile.jump."]

    override func setUp() {
        continueAfterFailure = true
    }

    // MARK: - Launching

    private var signedIn: Bool {
        let env = ProcessInfo.processInfo.environment
        return !(env["LUMI_TEST_USER"] ?? "").isEmpty && !(env["LUMI_TEST_PASSWORD"] ?? "").isEmpty
    }

    private func start() {
        app = XCUIApplication()
        app.launchArguments = ["-LumisoundScreenshotMode", "-LumisoundCalmMotion"] + launchArgs
        let env = ProcessInfo.processInfo.environment
        for key in ["LUMI_TEST_USER", "LUMI_TEST_PASSWORD"] {
            if let v = env[key], !v.isEmpty { app.launchEnvironment[key] = v }
        }
        app.launch()
        let skip = app.buttons["Continue without account"]
        if skip.waitForExistence(timeout: 30) { skip.tap() }
        sleep(4)
    }

    private func relaunch() {
        app.terminate()
        sleep(1)
        start()
    }

    // MARK: - The tree

    struct Node {
        let type: XCUIElement.ElementType
        let label: String
        let identifier: String
        let value: String
        let frame: CGRect
        let enabled: Bool
        /// Selected (the chosen segment, tab or mode).
        var selected: Bool = false
        /// Scroll views above this one (2+ = a sideways shelf inside the page).
        let scrollDepth: Int
        var name: String { !identifier.isEmpty ? identifier : (!label.isEmpty ? label : "(\(type.rawValue))") }
        var json: [String: Any] {
            ["type": Int(type.rawValue), "label": String(label.prefix(80)), "id": identifier,
             "frame": [Int(frame.minX), Int(frame.minY), Int(frame.width), Int(frame.height)]]
        }
    }

    func nodes() -> [Node] {
        guard app.state == .runningForeground, let snap = try? app.snapshot() else { return [] }
        var out: [Node] = []
        func walk(_ s: XCUIElementSnapshot, _ depth: Int) {
            let d = depth + ((s.elementType == .scrollView || s.elementType == .collectionView || s.elementType == .table) ? 1 : 0)
            out.append(Node(type: s.elementType, label: s.label, identifier: s.identifier,
                            value: (s.value as? String) ?? "\(s.value ?? "")", frame: s.frame,
                            enabled: s.isEnabled, selected: s.isSelected, scrollDepth: d))
            for c in s.children { walk(c, d) }
        }
        walk(snap, 0)
        return out
    }

    private var screenRect: CGRect { app.frame }

    /// Where the page's own content is: below the status bar, above the tab bar and
    /// mini player.
    private func contentArea(_ ns: [Node]) -> CGRect {
        let r = screenRect
        let tabTop = ns.filter { $0.identifier.hasPrefix("tab.") }.map(\.frame.minY).min() ?? (r.maxY - 90)
        let bottom = tabTop - 72
        return CGRect(x: 0, y: 54, width: r.width, height: max(0, bottom - 54))
    }

    private func labels(_ ns: [Node]) -> Set<String> {
        // Selection counts (a segment picked reads as a change); text that
        // changes by itself ("Synced 4 sec ago") doesn't.
        Set(ns.filter { ($0.type == .staticText || $0.type == .button || $0.type == .switch) && !$0.label.isEmpty && !$0.identifier.hasPrefix("tab.")
                && !$0.label.contains("Synced") && !$0.label.contains("Syncing") }
            .map { "\($0.label)|\($0.value)|\($0.selected ? "sel" : "")" })
    }

    private func jaccard(_ a: Set<String>, _ b: Set<String>) -> Double {
        let u = a.union(b).count
        return u == 0 ? 1 : Double(a.intersection(b).count) / Double(u)
    }

    // MARK: - Recording

    func shot(_ name: String) {
        let s = XCUIScreen.main.screenshot()
        let a = XCTAttachment(screenshot: s)
        a.name = String(format: "%@ %03d %@", screen, shotCount, name)
        a.lifetime = .keepAlways
        add(a)
        if let dir = ProcessInfo.processInfo.environment["SWEEP_DIR"], !dir.isEmpty {
            let folder = URL(fileURLWithPath: dir, isDirectory: true)
            try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try? s.pngRepresentation.write(to: folder.appendingPathComponent("\(Self.fileSafe(a.name!)).png"))
        }
        shotCount += 1
        _ = writeReport(complete: false)
    }

    /// File names come from on-screen labels; GitHub artifacts refuse `:` and
    /// friends (a run's upload failed on "Now: Speaker"), so keep it plain.
    static func fileSafe(_ name: String) -> String {
        let bad = CharacterSet(charactersIn: "/\\:*?\"<>|\r\n\t")
        let cleaned = name.unicodeScalars.map { bad.contains($0) ? "-" : String($0) }.joined()
        return String(cleaned.prefix(120))
    }

    /// The report so far, rewritten after every finding: a test that a slow
    /// simulator ends early (a UI query timing out ends it outright) still
    /// leaves what it found. `complete` is set by `finish()`.
    private func writeReport(complete: Bool) -> Data? {
        let report: [String: Any] = ["screen": screen, "signedIn": signedIn, "findings": findings,
                                     "presses": presses, "notes": notes, "complete": complete]
        guard let data = try? JSONSerialization.data(withJSONObject: report, options: [.prettyPrinted, .sortedKeys]) else { return nil }
        if let dir = ProcessInfo.processInfo.environment["SWEEP_DIR"], !dir.isEmpty {
            let folder = URL(fileURLWithPath: dir, isDirectory: true)
            try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try? data.write(to: folder.appendingPathComponent("\(screen) sweep.json"))
        }
        return data
    }

    private func record(_ kind: String, _ message: String, at step: String, nodes extra: [Node] = [], dedupe: String? = nil) {
        let key = "\(kind)|\(dedupe ?? message)"
        guard !seen.contains(key) else { return }
        seen.insert(key)
        let shotName = "\(kind) \(findings.count + 1)"
        if app.state == .runningForeground { shot(shotName) }
        findings.append(["kind": kind, "message": message, "step": step,
                         "shot": String(format: "%@ %03d %@", screen, shotCount - 1, shotName),
                         "nodes": extra.map(\.json)])
        _ = writeReport(complete: false)
        if kind == "crash" || kind == "back" || kind == "error" {
            XCTFail("\(screen): \(message) (\(step))")
        }
    }

    // MARK: - Checks

    private func check(_ ns: [Node], at step: String) {
        let area = contentArea(ns)
        let kinds: Set<XCUIElement.ElementType> = [.button, .staticText, .cell, .link, .switch, .textField, .searchField]
        let cands = ns.filter { n in
            guard kinds.contains(n.type), n.frame.width > 4, n.frame.height > 4, !n.identifier.hasPrefix("tab.") else { return false }
            guard n.type == .button || !n.label.isEmpty else { return false }
            return area.contains(CGPoint(x: n.frame.midX, y: n.frame.midY))
        }
        for i in 0..<cands.count {
            for j in (i + 1)..<cands.count {
                let a = cands[i], b = cands[j]
                // A button around its own label, a row around its texts.
                if a.frame.insetBy(dx: -3, dy: -3).contains(b.frame) || b.frame.insetBy(dx: -3, dy: -3).contains(a.frame) { continue }
                let inter = a.frame.intersection(b.frame)
                guard !inter.isNull, inter.width > 6, inter.height > 6 else { continue }
                let ratio = inter.width * inter.height / min(a.frame.width * a.frame.height, b.frame.width * b.frame.height)
                guard ratio > 0.15 else { continue }
                record("overlap", "“\(a.name.prefix(60))” overlaps “\(b.name.prefix(60))” (\(Int(ratio * 100))%)",
                       at: step, nodes: [a, b], dedupe: "\(a.name.prefix(40))|\(b.name.prefix(40))")
            }
        }
        for n in cands where n.type == .staticText && n.scrollDepth < 2 {
            if n.frame.minX < -2 || n.frame.maxX > screenRect.maxX + 2 {
                record("cutoff", "“\(n.label.prefix(60))” runs off the side of the screen", at: step, nodes: [n], dedupe: n.label)
            }
        }
        for n in ns where n.type == .staticText {
            let l = n.label.lowercased()
            if Self.errorWords.contains(where: { l.contains($0) }) && l.count < 140 {
                record("error", "“\(n.label)” on screen", at: step, nodes: [n], dedupe: n.label)
            }
        }
    }

    // MARK: - Pressing

    private func tap(_ n: Node) {
        // A SwiftUI Toggle with a label is one switch element as wide as its
        // row, and its label doesn't flip it: press the control at the
        // trailing edge, as a finger would (the centre read as "didn't change").
        let x = n.type == .switch ? max(n.frame.midX, n.frame.maxX - 28) : n.frame.midX
        app.coordinate(withNormalizedOffset: .zero)
            .withOffset(CGVector(dx: x, dy: n.frame.midY)).tap()
    }

    private func tap(_ p: CGPoint) {
        app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: p.x, dy: p.y)).tap()
    }

    private func isDestructive(_ label: String) -> Bool {
        let l = label.lowercased()
        return l.split(separator: " ").count <= 5 && Self.destructive.contains { l.contains($0) }
    }

    /// Tries everything that should bring the screen back, best first, until it looks like
    /// `before` again. Returns what worked, or nil.
    private func comeBack(to before: Set<String>) -> String? {
        func home() -> Bool { app.state == .runningForeground && jaccard(before, labels(nodes())) >= 0.5 }
        if home() { return "already" }
        for _ in 0..<3 {
            // A confirmation (action sheet, alert, dialog): its Cancel, wherever it is.
            let cancel = app.buttons.matching(NSPredicate(format: "label == 'Cancel'")).firstMatch
            if cancel.exists, cancel.isHittable { cancel.tap(); sleep(1); if home() { return "cancel" } }
            let alertCancel = app.alerts.buttons["Cancel"].exists ? app.alerts.buttons["Cancel"] : app.sheets.buttons["Cancel"]
            if alertCancel.exists { alertCancel.tap(); sleep(1); if home() { return "cancel" } }
            // A pushed screen: the navigation bar's Back.
            let bar = app.navigationBars.firstMatch
            if bar.exists {
                let back = bar.buttons.element(boundBy: 0)
                if back.exists, back.frame.minX < 80, back.isHittable { back.tap(); sleep(2); if home() { return "back" } }
            }
            // A sheet: Done / Cancel / Close at the top.
            for l in Self.dismissLabels {
                let b = app.buttons.matching(NSPredicate(format: "label == %@", l)).firstMatch
                if b.exists, b.isHittable, b.frame.minY < 160 { b.tap(); sleep(2); if home() { return l } }
            }
            // A sheet without buttons: swipe it down.
            let r = screenRect
            app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: r.midX, dy: 90))
                .press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: r.midX, dy: r.maxY - 80)))
            sleep(2)
            if home() { return "swipe down" }
            // A menu or popover: tap the very top of the screen, off its items.
            tap(CGPoint(x: r.midX, y: 30))
            sleep(1)
            if home() { return "tap outside" }
            // Back by the edge swipe.
            app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: 2, dy: r.midY))
                .press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: r.maxX * 0.8, dy: r.midY)))
            sleep(2)
            if home() { return "edge swipe" }
        }
        return nil
    }

    private func pressAndReturn(_ listed: Node, at step: String) {
        let beforeNodes = nodes()
        let before = labels(beforeNodes)
        // The page can change between listing it and this press (a note under
        // a switch goes away, lyrics take the artwork's place): press the
        // control where it is now, and skip it if it's gone, rather than
        // pressing where it used to be and calling that a dead press.
        let same = beforeNodes.filter {
            $0.type == listed.type && $0.identifier == listed.identifier && $0.label == listed.label && $0.enabled
        }
        guard let n = same.min(by: { abs($0.frame.midY - listed.frame.midY) < abs($1.frame.midY - listed.frame.midY) }),
              pressable(n, in: contentArea(beforeNodes)) else {
            presses.append(["label": listed.name, "step": step, "result": "gone from the page before its turn"])
            return
        }
        tap(n)
        sleep(2)
        guard app.state == .runningForeground else {
            presses.append(["label": n.name, "step": step, "result": "crash"])
            record("crash", "pressing “\(n.name)” closed the app", at: step, nodes: [n])
            relaunch()
            return
        }
        let afterNodes = nodes()
        let after = labels(afterNodes)

        if n.type == .switch {
            var flipped = afterNodes.first { $0.type == .switch && abs($0.frame.midY - n.frame.midY) < 8 && $0.label == n.label }
            if flipped == nil || flipped?.value == n.value {
                // Once more before calling it: the first press on a page that
                // just opened is sometimes lost while it settles on CI.
                tap(n); sleep(2)
                flipped = nodes().first { $0.type == .switch && abs($0.frame.midY - n.frame.midY) < 8 && $0.label == n.label }
            }
            guard let now = flipped, now.value != n.value else {
                record("toggle", "the switch “\(n.name)” didn't change (pressed twice)", at: step, nodes: [n])
                return
            }
            tap(n)
            sleep(2)
            let back = nodes().first { $0.type == .switch && abs($0.frame.midY - n.frame.midY) < 8 && $0.label == n.label }
            let ok = back?.value == n.value
            presses.append(["label": n.name, "step": step, "result": ok ? "switched and back" : "switched, not back"])
            if !ok { record("toggle", "the switch “\(n.name)” didn't switch back", at: step, nodes: [n]) }
            return
        }

        if before == after {
            presses.append(["label": n.name, "step": step, "result": "nothing"])
            // Also: pressing the option that's already chosen.
            let quiet = n.selected || Self.quietWork.contains(where: { n.name.lowercased().hasPrefix($0) })
            if !quiet, n.type == .button || n.type == .cell || n.type == .link {
                record("dead", "pressing “\(n.name)” changed nothing", at: step, nodes: [n], dedupe: n.name)
            }
            return
        }

        // A Library tab chip switches the page (no Back by design): press the
        // chip of the page this sweep is on to return.
        if n.name.hasPrefix("libraryTab."),
           let i = launchArgs.firstIndex(of: "-LumisoundScreenshotLibraryTab"), i + 1 < launchArgs.count {
            let home = app.buttons["libraryTab.\(launchArgs[i + 1])"].firstMatch
            if home.waitForExistence(timeout: 3) { home.tap(); sleep(2) }
            let backOK = jaccard(before, labels(nodes())) >= 0.5
            presses.append(["label": n.name, "step": step, "result": backOK ? "switched tab and back" : "switched tab"])
            if !backOK { relaunch() }
            return
        }
        let fresh = after.subtracting(before)
        let overlay = jaccard(before, after) >= 0.35
        shot("\(overlay ? "menu" : "opened") \(n.name.prefix(40))")
        // A menu covers the screen under it by design: overlap is only
        // checked on whole screens (the Cloud/Friends menus read as overlaps).
        if !overlay { check(afterNodes, at: "\(step), after pressing \(n.name)") }

        if overlay, (1...14).contains(fresh.count) {
            let items = afterNodes.filter { ($0.type == .button || $0.type == .menuItem) && fresh.contains("\($0.label)|\($0.value)") && $0.enabled }
            if !items.isEmpty, items.count == fresh.count || items.count >= 2 {
                // "Close list" is iOS's own dismiss element on an open menu.
                walkMenu(of: n, items: items.map(\.label).filter { $0 != "Close list" }, before: before, at: step)
                return
            }
            // Changed in place (a label, a chip, a counter): press again to undo when it reads like a toggle.
            presses.append(["label": n.name, "step": step, "result": "changed in place"])
            if comeBack(to: before) == nil { tap(n); sleep(1) }
            return
        }

        // Skip, previous and repeat change the queue in place (the whole list
        // shifts, so it reads like a new screen); nothing to go back from.
        if Self.inPlace.contains(where: { n.name.lowercased().hasPrefix($0) }) {
            presses.append(["label": n.name, "step": step, "result": "changed in place"])
            return
        }
        let how = comeBack(to: before)
        presses.append(["label": n.name, "step": step, "result": how.map { "opened, back by \($0)" } ?? "opened, no way back"])
        if how == nil {
            record("back", "nothing brought \(screen) back after “\(n.name)”", at: step, nodes: [n], dedupe: n.name)
            relaunch()
        }
    }

    /// A menu or dialog: each item pressed once (the menu reopened for each), the result
    /// checked, then back. A confirmation a destructive item opens is cancelled.
    private func walkMenu(of n: Node, items: [String], before: Set<String>, at step: String) {
        _ = comeBack(to: before)
        presses.append(["label": n.name, "step": step, "result": "menu: \(items.joined(separator: " | "))"])
        for item in items.prefix(12) {
            let what = "\(n.name) › \(item)"
            if Self.neverPress.contains(where: { item.lowercased().contains($0) }) {
                presses.append(["label": what, "step": step, "result": "left for its own test"])
                continue
            }
            tap(n)
            sleep(1)
            let target = app.buttons.matching(NSPredicate(format: "label == %@", item)).firstMatch
            guard target.waitForExistence(timeout: 3), target.isHittable else {
                record("dead", "couldn't reach “\(item)” in the menu of “\(n.name)”", at: step, dedupe: what)
                _ = comeBack(to: before)
                continue
            }
            target.tap()
            sleep(2)
            guard app.state == .runningForeground else {
                presses.append(["label": what, "step": step, "result": "crash"])
                record("crash", "pressing “\(what)” closed the app", at: step)
                relaunch()
                continue
            }
            let ns = nodes()
            shot("after \(what.prefix(50))")
            check(ns, at: "\(step), after \(what)")
            if isDestructive(item) {
                // Any confirmation it opened was checked above and is cancelled below.
                presses.append(["label": what, "step": step, "result": "destructive: pressed, any confirmation cancelled"])
            } else {
                presses.append(["label": what, "step": step, "result": jaccard(before, labels(ns)) >= 0.5 ? "applied" : "opened"])
            }
            if comeBack(to: before) == nil {
                // Clear Queue and the like remove what was there: the screen
                // can't look the same again, and that's not a lost Back.
                if !isDestructive(item) {
                    record("back", "nothing brought \(screen) back after “\(what)”", at: step, dedupe: what)
                }
                relaunch()
            }
        }
    }

    private func pressable(_ n: Node, in area: CGRect) -> Bool {
        guard n.enabled, Self.pressTypes.contains(n.type) else { return false }
        let l = n.label.lowercased()
        if Self.neverPress.contains(where: { l.contains($0) }) { return false }
        guard !n.identifier.hasPrefix("tab."), area.contains(n.frame.insetBy(dx: 2, dy: 2)) || (n.frame.height > area.height * 0.5 && area.intersects(n.frame)) else { return false }
        guard n.frame.width >= 12, n.frame.height >= 12 else { return false }
        return true
    }

    /// A row or card scrolled partly under a pinned control (the Library chip
    /// row, the search field): where the sweep would tap it is that control,
    /// so the press hit the control instead (2026-12-23: a half-hidden song
    /// tile opened Genres and the sweep reported a lost Back). A finger can't
    /// press the hidden part either, so it's skipped until it scrolls clear.
    /// Buttons inside the element itself (a card's play button) don't count.
    private func covered(_ n: Node, in ns: [Node]) -> Bool {
        let p = CGPoint(x: n.frame.midX, y: n.frame.midY)
        return ns.contains { m in
            m.enabled && Self.pressTypes.contains(m.type) && m.frame != n.frame
                && m.frame.contains(p) && !n.frame.contains(m.frame) && !m.frame.contains(n.frame)
        }
    }

    // MARK: - The sweep

    /// Walks a screen page by page: every pressable thing on the page, then a swipe up.
    /// Rows and cards that repeat (same kind and size) are pressed three times, not all.
    func sweep(_ name: String, args: [String], pages: Int = 6, open: [String] = []) {
        screen = name
        launchArgs = args
        findings = []; presses = []; notes = []; seen = []; pressed = []; shapeCount = [:]; shotCount = 0
        start()
        // A path from the launch screen to the one to sweep (labels or identifiers to press).
        for step in open { openStep(step) }

        var page = 0
        var lastPage = Set<String>()
        while page < pages {
            let ns = nodes()
            let area = contentArea(ns)
            shot("page \(page + 1)")
            check(ns, at: "page \(page + 1)")
            let pageLabels = labels(ns)
            if page > 0 && pageLabels == lastPage { break }
            lastPage = pageLabels

            let todo = ns.filter { pressable($0, in: area) && !covered($0, in: ns) }.sorted { ($0.frame.minY, $0.frame.minX) < ($1.frame.minY, $1.frame.minX) }
            for n in todo {
                let key = "\(n.type.rawValue)|\(n.identifier)|\(n.label)"
                guard !pressed.contains(key) else { continue }
                if n.frame.height >= 50 && n.identifier.isEmpty {
                    let shape = "\(n.type.rawValue)|\(Int(n.frame.width / 10))|\(Int(n.frame.height / 10))"
                    if shapeCount[shape, default: 0] >= 3 { continue }
                    shapeCount[shape, default: 0] += 1
                }
                pressed.insert(key)
                if isDestructive(n.label) && n.type != .switch {
                    // Opens its confirmation: checked and cancelled by pressAndReturn's way back.
                    presses.append(["label": n.name, "step": "page \(page + 1)", "result": "destructive: pressed, any confirmation cancelled"])
                }
                pressAndReturn(n, at: "page \(page + 1)")
                if app.state != .runningForeground { relaunch() }
            }
            // Next page.
            let r = contentArea(nodes())
            app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: r.midX, dy: r.maxY - 40))
                .press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: r.midX, dy: r.minY + 60)))
            sleep(2)
            page += 1
        }
        finish()
    }

    private func openStep(_ step: String) {
        let byID = app.descendants(matching: .any).matching(identifier: step).firstMatch
        let byLabel = app.buttons.matching(NSPredicate(format: "label CONTAINS[c] %@", step)).firstMatch
        for _ in 0..<6 {
            if byID.exists, byID.isHittable { byID.tap(); sleep(3); return }
            if byLabel.exists, byLabel.isHittable { byLabel.tap(); sleep(3); return }
            app.swipeUp()
            sleep(1)
        }
        record("back", "couldn't find “\(step)” on the way to \(screen)", at: "open")
    }

    private func finish() {
        if let data = writeReport(complete: true) {
            let a = XCTAttachment(data: data, uniformTypeIdentifier: "public.json")
            a.name = "\(screen) sweep.json"
            a.lifetime = .keepAlways
            add(a)
        }
        app.terminate()
    }

    /// Log Out, for real, last: Settings → Account → Log Out → its confirmation; then the
    /// app must offer signing in again. Skipped (and reported) when no test account is set.
    func sweepSignOut() {
        screen = "sign out"
        launchArgs = ["-selected_tab", "6"]
        findings = []; presses = []; notes = []; seen = []; shotCount = 0
        guard signedIn else {
            presses.append(["label": "Log Out", "step": "start", "result": "skipped: no test account secrets"])
            finish()
            return
        }
        start()
        openStep("settings.account")  // the card with your name at the top of Settings
        // Log Out sits in the Account page's Security section.
        let security = app.buttons.matching(NSPredicate(format: "label ==[c] 'Security'")).firstMatch
        if security.waitForExistence(timeout: 10) { security.tap(); sleep(2) }
        let logOut = app.buttons.matching(NSPredicate(format: "label CONTAINS[c] 'Log Out'")).firstMatch
        for _ in 0..<8 where !(logOut.exists && logOut.isHittable) { app.swipeUp(); sleep(1) }
        guard logOut.exists, logOut.isHittable else {
            record("back", "couldn't reach Log Out", at: "start")
            finish()
            return
        }
        // Where the page's own Log Out is, read before pressing: afterwards the
        // same query can match the confirmation's Log Out instead.
        let pageLogOutY = logOut.frame.midY
        logOut.tap()
        sleep(2)
        shot("log out dialog")
        check(nodes(), at: "log out dialog")
        let confirm = app.buttons.matching(NSPredicate(format: "label == 'Log Out'")).allElementsBoundByIndex
            .last { $0.isHittable && abs($0.frame.midY - pageLogOutY) > 20 }
        guard let confirm else {
            record("back", "the Log Out confirmation has no Log Out", at: "confirm")
            finish()
            return
        }
        confirm.tap()
        sleep(4)
        guard app.state == .runningForeground else {
            record("crash", "logging out closed the app", at: "confirm")
            finish()
            return
        }
        shot("logged out")
        check(nodes(), at: "logged out")
        let offersSignIn = app.buttons.matching(NSPredicate(format: "label CONTAINS[c] 'Log In' OR label CONTAINS[c] 'Sign In' OR label CONTAINS[c] 'Create'")).firstMatch.waitForExistence(timeout: 8)
        presses.append(["label": "Log Out › Log Out", "step": "confirm", "result": offersSignIn ? "logged out" : "no Log In after"])
        if !offersSignIn { record("back", "after logging out the app doesn't offer Log In", at: "confirm") }
        finish()
    }
}

/// Home and the library's main lists (the revamped screens first).
// MARK: - Playback and the Live Activity

extension SweepCase {
    private var springboard: XCUIApplication { XCUIApplication(bundleIdentifier: "com.apple.springboard") }

    private func el(_ id: String) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: id).firstMatch
    }

    /// The playing song's title: Now Playing's when it's on screen, else the
    /// mini player's ("Title, Artist", one combined element).
    private func nowTitle() -> String {
        let np = el("np.title")
        if np.exists { return np.label }
        let t = el("mini.title")
        return t.waitForExistence(timeout: 3) ? title(prefix: t.label) : ""
    }

    /// Seconds into the track, from the scrubber's "1:12 of 3:41".
    private func position() -> Int? {
        let s = el("np.scrubber")
        guard s.waitForExistence(timeout: 3), let v = s.value as? String,
              let clock = v.components(separatedBy: " of ").first else { return nil }
        let p = clock.split(separator: ":").compactMap { Int($0) }
        return p.count == 2 ? p[0] * 60 + p[1] : nil
    }

    private func waitUntil(_ seconds: Int, _ ok: () -> Bool) -> Bool {
        for _ in 0..<seconds { if ok() { return true }; sleep(1) }
        return ok()
    }

    /// Any Springboard text (Lock Screen card, expanded Dynamic Island) holding `text`.
    private func springboardShows(_ text: String) -> Bool {
        guard !text.isEmpty else { return false }
        return springboard.descendants(matching: .any)
            .matching(NSPredicate(format: "label CONTAINS[c] %@", text)).firstMatch.waitForExistence(timeout: 6)
    }

    /// Plays the demo library and checks the player, then the Live Activity on the
    /// Lock Screen and in the Dynamic Island, including its buttons. Toggles go back
    /// off and playback is paused at the end.
    func sweepPlayback() {
        screen = "playback"
        // Starts on Now Playing (screenshot mode leaves a paused track there):
        // Home's accessibility tree was too slow to read on CI's Intel
        // simulators (one snapshot ~60 s), so every Home query timed out.
        launchArgs = ["-selected_tab", "1"]
        start()
        // A fresh simulator imports the demo files on this first launch; a
        // query sent meanwhile can time out (CI renders in software).
        sleep(45)
        shot("now playing, paused")

        // 1. Start: Play on Now Playing.
        let npPP = el("np.playPause")
        guard npPP.waitForExistence(timeout: 30) else {
            record("playback", "Now Playing has no Play button", at: "start")
            finish(); return
        }
        if npPP.label == "Play" { npPP.tap() }
        let started = waitUntil(20) { npPP.label == "Pause" }  // main-thread stalls of 1-2 s on Intel CI
        presses.append(["label": "Play", "step": "start", "result": started ? "playing" : "not playing"])
        if !started { record("playback", "Play didn't start playback", at: "start") }
        let first = nowTitle()
        shot("playing \(first)")

        // 2. Now Playing: the position moves while playing and stops while paused.
        if let a = position() {
            sleep(5)
            let b = position() ?? a
            presses.append(["label": "position", "step": "playing", "result": "\(a)s -> \(b)s"])
            if b <= a { record("playback", "the position didn't move while playing (\(a)s, then \(b)s)", at: "playing") }
        } else {
            record("playback", "Now Playing shows no position", at: "playing")
        }
        if npPP.exists {
            npPP.tap(); sleep(2)
            let paused = npPP.label == "Play"
            let a = position() ?? 0
            sleep(4)
            let b = position() ?? 0
            presses.append(["label": "Pause", "step": "playing", "result": paused && a == b ? "paused" : "still moving (\(a)s -> \(b)s)"])
            if !paused || b != a { record("playback", "Pause didn't stop the track (\(a)s, then \(b)s)", at: "pause") }
            npPP.tap(); sleep(2)
            if npPP.label != "Pause" { record("playback", "Play didn't resume", at: "pause") }
        }

        // 3. Next and Previous.
        let before = nowTitle()
        el("np.next").tap(); sleep(3)
        let afterNext = nowTitle()
        presses.append(["label": "Next", "step": "skip", "result": "\(before) -> \(afterNext)"])
        if afterNext == before { record("playback", "Next didn't change the track", at: "skip") }
        // Previous restarts a track that's past its first 4 s and goes back
        // only before that. Taps are seconds apart on CI and a double tap is
        // faster than the restart lands, so either outcome is a pass:
        // back a track, or the same track from (near) the start.
        let beforePrev = position() ?? -1
        el("np.previous").tap(); sleep(2)
        let afterPrev = nowTitle()
        let prevPos = position() ?? -1
        let wentBack = afterPrev != afterNext
        // Earlier in the track than just before the press (reads take seconds here).
        let restarted = !wentBack && prevPos >= 0 && beforePrev >= 0 && prevPos < beforePrev
        presses.append(["label": "Previous", "step": "skip",
                        "result": wentBack ? "back to \(afterPrev)" : restarted ? "restarted (\(beforePrev)s -> \(prevPos)s)" : "no change (\(beforePrev)s -> \(prevPos)s)"])
        if !wentBack && !restarted { record("playback", "Previous neither went back nor restarted the track (\(prevPos)s)", at: "skip") }
        shot("after skips")

        // 4. Shuffle and repeat: on, then back to how they were.
        for (id, presses_) in [("np.shuffle", 2), ("np.repeat", 3)] {
            let b = el(id)
            guard b.waitForExistence(timeout: 3) else { continue }
            let was = b.value as? String ?? ""
            for _ in 0..<presses_ { b.tap(); sleep(1) }
            let now = b.value as? String ?? ""
            presses.append(["label": id, "step": "modes", "result": "pressed \(presses_)×, back to \(was == now ? "start" : now)"])
        }

        // 5. Seek to the last seconds: the next track must follow on its own.
        let scrub = el("np.scrubber")
        if scrub.waitForExistence(timeout: 3) {
            let start_ = nowTitle()
            scrub.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
                .press(forDuration: 0.1, thenDragTo: scrub.coordinate(withNormalizedOffset: CGVector(dx: 0.995, dy: 0.5)))
            sleep(1)
            let near = position()
            shot("seeked near the end")
            let moved = waitUntil(25) { nowTitle() != start_ }
            presses.append(["label": "seek to end", "step": "seek", "result": moved ? "next track followed" : "stuck at \(near.map(String.init) ?? "?")s"])
            if !moved { record("playback", "after seeking to the end, the next track didn't start", at: "seek") }
        }

        // 6. The Live Activity: Dynamic Island, then the Lock Screen and its buttons.
        // Just the title: Now Playing's label also carries the artist, engine
        // and format, which the Live Activity doesn't show.
        let song = title(prefix: nowTitle())
        XCUIDevice.shared.press(.home)
        sleep(3)
        shot("home screen, Dynamic Island")
        // Long-press the island to expand it.
        springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.0)).withOffset(CGVector(dx: 0, dy: 20))
            .press(forDuration: 1.2)
        sleep(2)
        shot("Dynamic Island expanded")
        let island = springboardShows(song)
        presses.append(["label": "Dynamic Island", "step": "live", "result": island ? "shows \(song)" : "no title"])
        // The simulator on CI's Intel Macs starts the Live Activity but never
        // draws it (empty island, no Lock Screen card); on an iPhone it shows
        // (checked 2026-12-22). So "not drawn" is information, not a finding;
        // once it is drawn, the checks below count.
        if !island { notes.append("Live Activity not drawn in the expanded island (CI simulator)") }
        XCUIDevice.shared.press(.home)
        sleep(1)

        XCUIDevice.shared.perform(NSSelectorFromString("pressLockButton"))
        sleep(2)
        XCUIDevice.shared.press(.home)   // wakes to the Lock Screen
        sleep(3)
        shot("Lock Screen")
        let onLock = springboardShows(song)
        presses.append(["label": "Lock Screen", "step": "live", "result": onLock ? "shows \(song)" : "no card"])
        if !onLock {
            notes.append("Live Activity not drawn on the Lock Screen (CI simulator)")
        } else {
            // Its buttons drive the app: Next track, then Pause.
            let next = springboard.buttons["Next track"].firstMatch
            if next.waitForExistence(timeout: 4) {
                next.tap()
                let changed = waitUntil(10) { !springboardShows(song) }
                shot("Lock Screen after Next track")
                presses.append(["label": "Live Activity › Next track", "step": "live", "result": changed ? "card moved on" : "card unchanged"])
                if !changed { record("live", "Next track on the Lock Screen didn't change the card", at: "lock screen") }
            } else {
                record("live", "the Lock Screen card has no Next track button", at: "lock screen")
            }
            let pause = springboard.buttons["Pause"].firstMatch
            if pause.waitForExistence(timeout: 4) {
                pause.tap()
                let shown = springboard.buttons["Play"].firstMatch.waitForExistence(timeout: 8)
                presses.append(["label": "Live Activity › Pause", "step": "live", "result": shown ? "card shows Play" : "card still shows Pause"])
                if !shown { record("live", "Pause on the Lock Screen didn't update the card", at: "lock screen") }
            }
        }

        // 7. Back in the app: it agrees with what the card did.
        app.activate()
        sleep(3)
        if app.state != .runningForeground {
            record("crash", "Lumisound wasn't running after the Lock Screen", at: "return"); finish(); return
        }
        shot("back in the app")
        // Still on Now Playing (its own Play/Pause; the mini player hides there).
        let pp = el("np.playPause")
        if pp.waitForExistence(timeout: 5), pp.label == "Pause" {
            if onLock { record("live", "the app kept playing after Pause on the Lock Screen", at: "return") }
            pp.tap(); sleep(1)
        }
        finish()
    }

    /// The title part of "Title, Artist".
    private func title(prefix s: String) -> String {
        s.components(separatedBy: ", ").first ?? s
    }
}

final class SweepPlaybackTests: SweepCase {
    func testPlaybackAndLiveActivity() { sweepPlayback() }
}

final class SweepLibraryTests: SweepCase {
    func testHome() { sweep("home", args: ["-selected_tab", "0", "-LumisoundScreenshotLibraryTab", "Home"], pages: 8) }
    func testSongs() { sweep("songs", args: ["-selected_tab", "0", "-LumisoundScreenshotLibraryTab", "Songs"], pages: 4) }
    func testArtists() { sweep("artists", args: ["-selected_tab", "0", "-LumisoundScreenshotLibraryTab", "Artists"], pages: 4) }
    func testAlbums() { sweep("albums", args: ["-selected_tab", "0", "-LumisoundScreenshotLibraryTab", "Albums"], pages: 3) }
    func testFolders() { sweep("folders", args: ["-selected_tab", "0", "-LumisoundScreenshotLibraryTab", "Folders"], pages: 3) }
    func testPlaylists() { sweep("playlists", args: ["-selected_tab", "0", "-LumisoundScreenshotLibraryTab", "Playlists"], pages: 3) }
}

/// The other tabs: Playing, Queue, Cloud, Friends, Profile, Settings; Log Out last.
final class SweepTabsTests: SweepCase {
    func testPlaying() { sweep("playing", args: ["-selected_tab", "1"], pages: 3) }
    func testQueue() { sweep("queue", args: ["-selected_tab", "2"], pages: 3) }
    func testCloud() { sweep("cloud", args: ["-selected_tab", "3"], pages: 4) }
    func testFriends() { sweep("friends", args: ["-selected_tab", "4"], pages: 5) }
    func testProfile() { sweep("profile", args: ["-selected_tab", "5"], pages: 6) }
    func testSettings() { sweep("settings", args: ["-selected_tab", "6"], pages: 6) }
    func testSoundOptions() { sweep("advanced sound", args: ["-selected_tab", "0", "-LumisoundScreenshotTool", "soundoptions"], pages: 6) }
    // Opened straight (as Advanced Sound is): it lives under Settings › Library.
    func testToolbox() { sweep("toolbox", args: ["-selected_tab", "0", "-LumisoundScreenshotTool", "toolbox"], pages: 6) }
    /// Tests run in name order: this one is last on purpose.
    func testZzSignOutLast() { sweepSignOut() }
}
