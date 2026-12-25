import XCTest

/// Drives the app in demo mode (made-up data, no network) the way a thumb would, and saves a picture of
/// each stop when `SHOTS_DIR` is set (scripts/test.sh sets it).
@MainActor
class DemoCase: XCTestCase {
    static let look = ProcessInfo.processInfo.environment["LOOK"] ?? "light"
    static let shots = ProcessInfo.processInfo.environment["SHOTS_DIR"]
    var app: XCUIApplication!

    override func setUp() async throws { continueAfterFailure = false }

    @discardableResult
    func launch(_ args: String..., size: String? = nil) -> XCUIApplication {
        app = XCUIApplication()
        app.launchArguments = ["--demo", "--appearance", Self.look] + args
        if let size { app.launchArguments += ["-UIPreferredContentSizeCategoryName", size] }
        app.launch()
        return app
    }

    func shot(_ name: String, after seconds: Double = 0.8) {
        guard let dir = Self.shots else { return }
        Thread.sleep(forTimeInterval: seconds)
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent("\(name)-\(Self.look).png"))
    }

    func find(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }

    @discardableResult
    func wait(_ e: XCUIElement, _ what: String, _ seconds: Double = 12, file: StaticString = #filePath, line: UInt = #line) -> XCUIElement {
        XCTAssertTrue(e.waitForExistence(timeout: seconds), "never appeared: \(what)", file: file, line: line)
        return e
    }

    /// The topic has scrolled away, so the bar has to say it: there, and with room for its words.
    func checkTitle(_ part: String, file: StaticString = #filePath, line: UInt = #line) {
        let title = wait(find("nav-title"), "the title in the bar", file: file, line: line)
        XCTAssertTrue(title.label.localizedCaseInsensitiveContains(part), title.label, file: file, line: line)
        XCTAssertGreaterThan(title.frame.width, 120, "the title is cut to nothing", file: file, line: line)
    }

    func text(_ part: String) -> XCUIElement { app.staticTexts.matching(NSPredicate(format: "label CONTAINS[c] %@", part)).firstMatch }
}

/// What you'd do in a day.
final class FlowTests: DemoCase {
    func testAnsweringAHeldCommandFromTheList() {
        launch()
        let approve = wait(find("approve-ap-2"), "the held command's card")
        shot("tasks")
        approve.tap()
        XCTAssertTrue(approve.waitForNonExistence(timeout: 8), "an answered card leaves")
        shot("tasks-answered")
    }

    func testStartingATaskAndReplying() {
        launch()
        wait(find("new-task"), "the pill").tap()
        let box = wait(find("task"), "the task box")
        XCTAssertFalse(find("run").isEnabled, "nothing to run yet")
        shot("new-task", after: 1.4)
        box.typeText("Fix the broken links in the docs")
        shot("new-task-typed")
        find("run").tap()
        let reply = wait(find("reply"), "the new task's thread")
        XCTAssertTrue(text("Fix the broken links").waitForExistence(timeout: 5))
        shot("thread-new", after: 3)
        reply.tap()
        reply.typeText("Also check the README")
        shot("reply-typing")
        find("send").tap()
        wait(text("Also check the README"), "the reply in the conversation")
    }

    func testSkillsAfterASlash() {
        launch("--open", "sidefleet://new")
        wait(find("task"), "the task box").typeText("/")
        wait(find("slash"), "the skills")
        shot("slash", after: 1.5)
    }

    func testApprovingInTheThread() {
        launch("--open", "sidefleet://runs/demo-ledger")
        let approve = wait(find("approve"), "the approval")
        checkTitle("Backfill the ledger")
        shot("thread-approval", after: 1.5)
        approve.tap()
        wait(text("Approved"), "the decision, kept in the thread")
        shot("thread-approved")
    }

    func testReviewingChanges() {
        launch("--open", "sidefleet://runs/demo-checkout")
        wait(find("review-all"), "the review button")
        shot("thread-finished", after: 1.5)
        find("review-all").tap()
        let viewed = wait(find("viewed"), "a file")
        shot("review", after: 1.2)
        viewed.tap()
        wait(app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS '1 of'")).firstMatch, "one viewed")
        shot("review-viewed")
        find("files").tap()
        shot("review-files", after: 1.2)
    }

    func testScrollingUpAndBack() {
        launch("--open", "sidefleet://runs/demo-checkout")
        wait(find("reply"), "the thread")
        let page = find("conversation")
        page.swipeDown(velocity: .fast)
        shot("thread-top", after: 1)
        wait(find("jump"), "the way back down").tap()
        XCTAssertTrue(find("jump").waitForNonExistence(timeout: 6))
    }

    func testOpeningAPullRequest() {
        launch("--open", "sidefleet://runs/demo-checkout")
        wait(find("open-pr"), "the pull request card").tap()
        shot("pr-sheet", after: 1.2)
        app.navigationBars.buttons["Open"].tap()
        wait(app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS[c] 'pull request #'")).firstMatch, "the opened pull request", 20)
        checkTitle("checkout")
        shot("pr-opened", after: 1)
    }

    func testSigningAnAgentIn() {
        launch("--tab", "machines")
        wait(find("sign-in-agent"), "the signed-out banner")
        shot("machines", after: 1.2)
        find("sign-in-agent").tap()
        let code = wait(find("sign-in-code"), "the code box", 20)
        shot("agent-sign-in")
        code.tap()
        code.typeText("abc123")
        find("send-code").tap()
        wait(text("is signed in again"), "it worked", 15)
    }

    func testStoppingAsksFirst() {
        launch("--open", "sidefleet://runs/demo-guide")
        wait(find("stop"), "Stop")
        shot("thread-live", after: 2)
        find("stop").tap()
        wait(app.buttons["Stop"].firstMatch, "the question")
        shot("stop", after: 1)
    }

    func testGettingIn() {
        app = XCUIApplication()
        app.launchArguments = ["--signed-out", "-sidefleet_control_url", "", "-AppleInterfaceStyle", Self.look == "dark" ? "Dark" : "Light"]
        app.launch()
        wait(find("own-server"), "the ways in")
        shot("sign-in", after: 1)
        find("own-server").tap()
        wait(find("address"), "the address").typeText("127.0.0.1:9")
        app.buttons["Continue"].firstMatch.tap()
        wait(find("sign-in-error"), "why it didn't work", 20)
        shot("sign-in-own")
        app.buttons["Back"].firstMatch.tap()
        wait(find("demo"), "the demo").tap()
        wait(find("tasks"), "the demo's tasks")
    }
}

/// The other screens, and the hard cases: big text and other states.
final class LookTests: DemoCase {
    func testThreads() {
        for id in ["demo-rate", "demo-stripe", "demo-coupons", "demo-contrast", "demo-signin", "demo-audit", "demo-restart"] {
            launch("--open", "sidefleet://runs/\(id)")
            wait(find("conversation"), id)
            shot("thread-\(id.dropFirst(5))", after: 2.5)
        }
    }

    func testTabsAndYou() {
        launch("--tab", "pulls")
        wait(app.navigationBars["Pull requests"], "pull requests")
        shot("pulls", after: 1.5)
        launch("--tab", "you")
        wait(find("you-usage"), "you")
        shot("you")
        find("you-usage").tap()
        shot("usage", after: 2)
        app.navigationBars.buttons.firstMatch.tap()
        wait(find("you-rooms"), "you").tap()
        shot("rooms", after: 1.5)
        wait(find("room-room-applepay"), "a room").tap()
        shot("room", after: 1.5)
        launch("--tab", "you")
        wait(find("you-settings"), "you").tap()
        shot("settings", after: 1.2)
        app.navigationBars.buttons.firstMatch.tap()
        wait(find("you-team"), "you").tap()
        shot("team", after: 1.2)
    }

    func testByProject() {
        launch()
        wait(app.buttons["How tasks are listed"].firstMatch, "the list menu").tap()
        wait(app.buttons["By project"].firstMatch, "By project").tap()
        wait(find("tasks"), "tasks").swipeUp()
        find("tasks").swipeUp()
        shot("tasks-projects", after: 1)
        // Swiping a row offers what you'd do to it.
        let rows = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'run-'")).allElementsBoundByIndex
        wait(rows.first { $0.isHittable && $0.frame.minY > 250 && $0.frame.maxY < 600 } ?? rows[0], "a row").swipeLeft(velocity: .slow)
        shot("tasks-swipe", after: 0.6)
    }

    func testPickers() {
        launch("--open", "sidefleet://new")
        wait(find("repo"), "the repo").tap()
        shot("repo-picker", after: 1.2)
        app.buttons["Cancel"].firstMatch.tap()
        wait(find("options"), "options").tap()
        shot("options", after: 1.2)
    }

    func testBigText() {
        let size = "UICTContentSizeCategoryAccessibilityL"
        launch(size: size)
        wait(find("tasks"), "tasks")
        shot("big-tasks", after: 1.5)
        launch("--open", "sidefleet://runs/demo-rate", size: size)
        wait(find("approve"), "the approval")
        shot("big-thread", after: 1.5)
    }
}
