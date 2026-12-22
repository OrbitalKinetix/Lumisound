import XCTest

/// Drives the app through its main screens and saves a PNG of each.
///
/// Run by .github/workflows/screenshots-ios.yml, which first copies a demo
/// library into the app's Documents folder. Screenshots are written to
/// `SCREENSHOTS_DIR` (passed as `TEST_RUNNER_SCREENSHOTS_DIR` to xcodebuild)
/// and also attached to the test result.
///
/// Each step checks for its element instead of assuming it, and records a
/// failure but carries on, so one missing screen doesn't cost the rest.
final class ScreenshotTests: XCTestCase {
    private let app = XCUIApplication()

    override func setUp() {
        continueAfterFailure = true
        app.launchArguments += ["-LumisoundScreenshotMode", "-LumisoundCalmMotion"]
    }

    func testCaptureScreens() {
        seedDemoLibrary()

        // Pass 2: the seeded data is on disk, so Home builds with it from the start.
        app.launch()
        continueWithoutAccount()
        waitFor(app.staticTexts["Jump Back In"], timeout: 60, what: "seeded Home")
        sleep(4)
        snap("01-home")

        for name in ["02-home-2", "03-home-3", "04-home-4"] {
            app.swipeUp()
            // Tiles fill in their artwork in a `.task` once they appear.
            sleep(3)
            snap(name)
        }

        if tap(tabButton(1, title: "Playing"), what: "Playing tab") {
            sleep(2)
            snap("05-now-playing")
        }
        if tap(tabButton(2, title: "Queue"), what: "Queue tab") {
            sleep(1)
            snap("06-queue")
        }

        if tap(tabButton(0, title: "Library"), what: "Library tab"),
           tap(element("libraryTab.Songs", label: "Songs"), what: "Songs library tab") {
            sleep(2)
            snap("07-songs")
        }

        if tap(tabButton(6, title: "Settings"), what: "Settings tab") {
            sleep(1)
            snap("12-settings")
        }

        // The rest of the library tabs sit off-screen in a horizontally
        // scrolling row that UI tests couldn't reliably scroll or tap (runs
        // 6–9). Relaunch straight onto each one instead.
        for (tab, name) in [("Albums", "08-albums"), ("Artists", "09-artists"), ("Playlists", "10-playlists")] {
            relaunch(libraryTab: tab)
            snap(name)
        }

        relaunch(libraryTab: nil)
        if tap(app.buttons["Customize Home"], what: "Customize Home button") {
            sleep(2)
            snap("11-customize-home")
        }
    }

    // The screens redone on 2026-12-21: Home (hero, quick actions, shortcuts),
    // Songs and Artists (header cards, A–Z, top artists), the Profile tab, and
    // the centred quick menu on Library. Workflow input `tests: revamp`.
    //
    // One test per screen: on a slow simulator one accessibility query can
    // time out ("Failed to get matching snapshots"), which ends that test
    // whatever continueAfterFailure says; this way it costs one screen, not
    // every shot after it. Tests run in name order, so Home seeds the library
    // the others reuse.

    /// Signed in as the test account (when the workflow passes it), so the
    /// Profile shots show a real profile; ScreenshotMode signs it in.
    private func useTestAccount() {
        let env = ProcessInfo.processInfo.environment
        for key in ["LUMI_TEST_USER", "LUMI_TEST_PASSWORD"] {
            if let v = env[key], !v.isEmpty { app.launchEnvironment[key] = v }
        }
    }

    func testRevamp1Home() {
        useTestAccount()
        seedDemoLibrary()
        relaunch(libraryTab: "Home")
        sleep(3)
        snap("60-home")
        for i in 1...3 {
            app.swipeUp()
            sleep(3)
            snap("6\(i)-home-\(i + 1)")
        }
    }

    func testRevamp2Songs() {
        useTestAccount()
        relaunch(libraryTab: "Songs")
        sleep(3)
        snap("64-songs")
        app.swipeUp()
        sleep(2)
        snap("65-songs-scrolled")
        app.swipeDown()
        sleep(1)
        let twoCols = app.buttons.matching(NSPredicate(format: "label CONTAINS[c] %@", "Two columns")).firstMatch
        if twoCols.waitForExistence(timeout: 3), twoCols.isHittable {
            twoCols.tap()
            sleep(3)
            snap("66-songs-grid")
            let list = app.buttons.matching(NSPredicate(format: "label == %@", "List")).firstMatch
            if list.exists, list.isHittable { list.tap(); sleep(1) }
        }
    }

    func testRevamp3Artists() {
        useTestAccount()
        relaunch(libraryTab: "Artists")
        sleep(3)
        snap("67-artists")
        app.swipeUp()
        sleep(2)
        snap("68-artists-scrolled")
        app.swipeUp()
        sleep(2)
        snap("69-artists-scrolled-2")
    }

    func testRevamp4Folders() {
        useTestAccount()
        relaunch(libraryTab: "Folders")
        sleep(2)
        snap("70-folders-quick-menu")
    }

    func testRevamp5Profile() {
        useTestAccount()
        relaunch(libraryTab: nil, mainTab: 5)
        sleep(4)
        snap("71-profile")
        app.swipeUp()
        sleep(10) // the listening card loads its stats when it scrolls into view
        snap("72-profile-scrolled")
        app.swipeUp()
        sleep(2)
        snap("73-profile-scrolled-2")
    }

    /// The Folders tab and one folder's detail screen, at the top and
    /// scrolled. Runs on its own (workflow input `tests: folders`) for quick
    /// before/after checks while that screen is being worked on.
    func testCaptureFolderScreens() {
        seedDemoLibrary()
        relaunch(libraryTab: "Folders")
        snap("20-folders")

        if tap(app.staticTexts["Late Night"].firstMatch, what: "Late Night folder") {
            sleep(3)
            snap("21-folder-detail")
            app.swipeUp()
            sleep(2)
            snap("22-folder-detail-scrolled")
        }
    }

    /// The Albums tab, one album's detail screen, and Now Playing (top,
    /// scrolled to the panels, and the Customize sheet). Runs on its own
    /// with workflow input `tests: albums`.
    func testCaptureAlbumAndNowPlayingScreens() {
        seedDemoLibrary()
        relaunch(libraryTab: "Albums")
        sleep(2)
        snap("30-albums")
        app.swipeUp()
        sleep(2)
        snap("31-albums-scrolled")

        let album = app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", "Glass Meridian")).firstMatch
        if tap(album, what: "Glass Meridian album") {
            sleep(3)
            snap("32-album-detail")
            app.swipeUp()
            sleep(2)
            snap("33-album-detail-scrolled")
        }

        // Straight onto the Playing tab: tapping it after a relaunch onto
        // Library didn't switch tabs in run 18.
        relaunch(libraryTab: nil, mainTab: 1)
        do {
            sleep(3)
            snap("34-now-playing")
            // Screen centre is the artwork style pill — this swipe also
            // checks that a drag starting on it scrolls the screen (a
            // context menu on the pill used to swallow it).
            app.swipeUp()
            sleep(2)
            snap("35-now-playing-scrolled")
            app.swipeUp()
            sleep(2)
            snap("36-now-playing-panels")
            app.swipeDown()
            app.swipeDown()
            app.swipeDown()
            sleep(1)
            let stylePill = app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", "Artwork style")).firstMatch
            if tap(stylePill, what: "artwork style pill") {
                sleep(2)
                snap("37-now-playing-customize")
            }
        }
    }

    /// The loading screen (while loading, then with the account prompt),
    /// Favorites, Artists and Queue. Workflow input `tests: library`.
    func testCaptureLibraryAndQueueScreens() {
        seedDemoLibrary()

        app.terminate()
        sleep(2)
        app.launchArguments = ["-LumisoundScreenshotMode", "-LumisoundCalmMotion", "-selected_tab", "0", "-LumisoundScreenshotLibraryTab", "Favorites"]
        app.launch()
        sleep(1)
        snap("40-launch")
        if app.buttons["Continue without account"].waitForExistence(timeout: 30) {
            sleep(1)
            snap("41-launch-prompt")
        }
        continueWithoutAccount()
        sleep(3)
        snap("42-favorites")
        app.swipeUp()
        sleep(2)
        snap("43-favorites-scrolled")

        relaunch(libraryTab: "Artists")
        sleep(2)
        snap("44-artists")
        app.swipeUp()
        sleep(2)
        snap("45-artists-scrolled")

        relaunch(libraryTab: nil, mainTab: 2)
        sleep(3)
        snap("46-queue")
        app.swipeUp()
        sleep(2)
        snap("47-queue-scrolled")
    }

    /// The Toolbox hub and its screens, each opened straight from launch
    /// (`-LumisoundScreenshotTool <page>`, see ScreenshotMode). Nothing is
    /// signed in, so server-backed screens (Explore, Release Radar, Party)
    /// show their signed-out state. Workflow input `tests: toolbox`.
    func testCaptureToolboxScreens() {
        seedDemoLibrary()
        let pages = ["toolbox", "explore", "downloads", "queues", "vault", "conversion", "tags",
                     "filter", "flowsort", "history", "party", "tracklist", "offload", "radar",
                     "eqstudio", "boost2", "engine", "dlsettings", "closefriends", "soundoptions", "synccenter"]
        for (i, page) in pages.enumerated() {
            app.terminate()
            sleep(2)
            // Tools open as a sheet over any tab; Now Playing underneath keeps
            // the tree small enough to read on CI.
            app.launchArguments = ["-LumisoundScreenshotMode", "-LumisoundCalmMotion", "-selected_tab", "1", "-LumisoundScreenshotTool", page]
            app.launch()
            continueWithoutAccount()
            // The sheet opens 1.5 s after the launch screen goes; heavier
            // pages (Lumisound Audio, Sound Options) took longer than 5 s on
            // Intel CI and were shot before they showed.
            sleep(10)
            snap("\(50 + i)-tool-\(page)")
            if ["toolbox", "conversion", "downloads", "eqstudio", "boost2", "engine", "dlsettings", "soundoptions", "synccenter"].contains(page) {
                app.swipeUp()
                sleep(2)
                snap("\(50 + i)-tool-\(page)-scrolled")
            }
        }
    }

    /// Pass 1: the app scans the demo library and ScreenshotMode seeds play
    /// history, favorites and playlists. Seeding is idempotent, so every
    /// test can start with this.
    private func seedDemoLibrary() {
        // Seeds on the Now Playing tab: seeding runs whatever the tab, and
        // Home's accessibility tree is so big that on CI's Intel Macs one
        // read of it takes about a minute and queries time out.
        app.launchArguments = ["-LumisoundScreenshotMode", "-LumisoundCalmMotion", "-selected_tab", "1"]
        app.launch()
        continueWithoutAccount()
        // The first launch imports the demo files (reading their artwork);
        // let the import run before sending any query.
        sleep(45)
        // Now Playing gets its Play button once seeding has loaded a track,
        // which is its last step. Closing the app before that loses the
        // seed data (and once seemed to break the next launch).
        waitFor(app.descendants(matching: .any).matching(identifier: "np.playPause").firstMatch, timeout: 180, what: "seeding to finish")
        sleep(4) // the playback snapshot is written on a background task
        app.terminate()
        sleep(3)
    }

    /// Relaunches on the Library tab (`-selected_tab 0` overrides the saved
    /// main tab for this launch), optionally opening a specific library tab.
    private func relaunch(libraryTab: String?, mainTab: Int = 0) {
        // No terminate() first: launch() replaces a running copy itself, and
        // terminating one this test didn't start failed ("Failed to terminate
        // com.lumisound.ios:0") and ended the test.
        app.launchArguments = ["-LumisoundScreenshotMode", "-LumisoundCalmMotion", "-selected_tab", "\(mainTab)"]
        if let libraryTab {
            app.launchArguments += ["-LumisoundScreenshotLibraryTab", libraryTab]
        }
        app.launch()
        continueWithoutAccount()
        sleep(4)
    }

    // MARK: Helpers

    /// The launch screen asks a signed-out user to create an account or log
    /// in, on every launch. It overlays the app (whose content is already
    /// loaded and queryable underneath), so without this every screenshot
    /// is of the prompt.
    private func continueWithoutAccount() {
        let skip = app.buttons["Continue without account"]
        guard skip.waitForExistence(timeout: 45) else { return }
        skip.tap()
        sleep(2)
    }

    private func tabButton(_ tag: Int, title: String) -> XCUIElement {
        element("tab.\(tag)", label: title)
    }

    /// By identifier on any element type first: the main tab bar sits in a
    /// Liquid Glass container, which doesn't always expose its children as
    /// plain buttons. Falls back to a button with the visible label.
    private func element(_ identifier: String, label: String) -> XCUIElement {
        let byID = app.descendants(matching: .any).matching(identifier: identifier).firstMatch
        if byID.waitForExistence(timeout: 3) { return byID }
        return app.buttons.matching(NSPredicate(format: "label CONTAINS %@", label)).firstMatch
    }

    private var printedHierarchy = false

    @discardableResult
    private func waitFor(_ element: XCUIElement, timeout: TimeInterval, what: String) -> Bool {
        guard element.waitForExistence(timeout: timeout) else {
            XCTFail("Timed out waiting for \(what)")
            if !printedHierarchy {
                // Lands in the job log, which is easier to get at than the xcresult.
                printedHierarchy = true
                print("ACCESSIBILITY HIERARCHY (first failure):\n\(app.debugDescription)")
            }
            snap("zz-timeout-\(what.replacingOccurrences(of: " ", with: "-"))")
            return false
        }
        return true
    }

    @discardableResult
    private func tap(_ element: XCUIElement, what: String) -> Bool {
        guard waitFor(element, timeout: 10, what: what) else { return false }
        scrollIntoView(element)
        // Visible on screen but reported unhittable (run 9: the library
        // tab chips, with something unseen over them): tap its position.
        if !element.isHittable, app.frame.contains(CGPoint(x: element.frame.midX, y: element.frame.midY)) {
            element.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
            return true
        }
        guard element.isHittable else {
            // `tap()` on an unhittable element is a hard error that ends the
            // whole test; record it and move on to the next screen instead.
            XCTFail("\(what) exists but can't be tapped")
            snap("zz-unhittable-\(what.replacingOccurrences(of: " ", with: "-"))")
            return false
        }
        element.tap()
        return true
    }

    /// The library tab row is a horizontal scroller, so later tabs (Albums,
    /// Artists, Playlists) start off-screen. Swipes the row towards the
    /// target, starting from the visible tab furthest from the edge it
    /// swipes towards (run 8 swiped from the leftmost tab, right at the
    /// screen edge, and the row never moved), then falls back to a fast
    /// drag across the row. Logs positions so a miss can be diagnosed.
    private func scrollIntoView(_ element: XCUIElement) {
        guard !element.isHittable else { return }
        let identifier = element.identifier
        guard let dot = identifier.lastIndex(of: ".") else { return }
        let prefix = String(identifier[...dot])
        let row = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH %@", prefix))
        let width = app.frame.width
        for attempt in 0..<8 where !element.isHittable {
            let target = element.frame
            let towardsLeft = target.midX > width / 2
            let visible = row.allElementsBoundByIndex
                .filter { $0.isHittable }
                .sorted { $0.frame.midX < $1.frame.midX }
            print("scrollIntoView \(identifier) attempt \(attempt): target \(target), visible \(visible.map(\.identifier))")
            if attempt < 4, let anchor = towardsLeft ? visible.last : visible.first {
                if towardsLeft { anchor.swipeLeft() } else { anchor.swipeRight() }
            } else if !target.isEmpty {
                let y = (visible.first?.frame.midY ?? target.midY)
                let origin = app.coordinate(withNormalizedOffset: .zero)
                let from = origin.withOffset(CGVector(dx: towardsLeft ? width * 0.85 : width * 0.15, dy: y))
                let to = origin.withOffset(CGVector(dx: towardsLeft ? width * 0.15 : width * 0.85, dy: y))
                from.press(forDuration: 0.01, thenDragTo: to, withVelocity: .fast, thenHoldForDuration: 0)
            }
            sleep(1)
        }
    }

    private func snap(_ name: String) {
        let shot = XCUIScreen.main.screenshot()

        let attachment = XCTAttachment(screenshot: shot)
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)

        // Simulator test runners can write straight to the host filesystem.
        if let dir = ProcessInfo.processInfo.environment["SCREENSHOTS_DIR"], !dir.isEmpty {
            let folder = URL(fileURLWithPath: dir, isDirectory: true)
            try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try? shot.pngRepresentation.write(to: folder.appendingPathComponent("\(name).png"))
        }
    }
}
