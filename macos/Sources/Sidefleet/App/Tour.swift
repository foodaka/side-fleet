import AppKit
import SidefleetKit
import SwiftUI

/// `--demo --tour <folder> [--dark]`: walks the screens and saves a PNG of the window at each stop, so
/// how the app looks can be checked and shown (a build machine, a pull request) without anyone clicking.
@MainActor
enum Tour {
    private static var started = false

    static func startIfAsked(stores: Stores) {
        let args = CommandLine.arguments
        guard !started, stores.isDemo, let i = args.firstIndex(of: "--tour"), i + 1 < args.count else { return }
        started = true
        let folder = URL(fileURLWithPath: args[i + 1], isDirectory: true)
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        if args.contains("--dark") { stores.prefs.appearance = .dark }
        if args.contains("--light") { stores.prefs.appearance = .light }
        let suffix = args.contains("--dark") ? "dark" : "light"

        Task {
            let stops: [(String, Route)] = [
                // The first run past connecting a machine: the safety level, then the first task.
                ("onboarding-safety", .newTask),
                ("first-task", .newTask),
                ("new-task", .newTask),
                // The heading on another of its verbs.
                ("new-task-verb", .newTask),
                // opencode's models, searched.
                ("model-search", .newTask),
                // The repo menu: recent repos, then pinned ones, and a search for the rest.
                ("repo-menu", .newTask),
                // Antigravity on the VPS, with a Gemini model from its Google sign-in; the VPS is short of memory.
                ("new-task-antigravity", .newTask),
                ("thread-finished", .thread("demo-checkout")),
                // Renaming it, from the menu beside its title (or its row's).
                ("rename-thread", .thread("demo-checkout")),
                ("thread-approval", .thread("demo-rate")),
                // A push to main blocked by a policy, then a query on production held for an OK.
                ("thread-policy", .thread("demo-ledger")),
                ("thread-live", .thread("demo-guide")),
                ("thread-failed", .thread("demo-stripe")),
                // Its machine restarted before the agent started: Try again, and a reply starts a new session.
                ("thread-no-session", .thread("demo-restart")),
                // A page the agent showed (show_html), under its tool call, then open full size.
                ("thread-page", .thread("demo-contrast")),
                ("page-sheet", .thread("demo-contrast")),
                ("thread-scheduled", .thread("demo-audit")),
                // An open pull request: a failed check, changes requested, a conflict.
                ("thread-pr", .thread("demo-coupons")),
                // The pull request card dismissed, with Show PR in the header.
                ("thread-pr-dismissed", .thread("demo-coupons")),
                // The sheet that picks the files and the title before a pull request opens.
                ("pr-sheet", .thread("demo-checkout")),
                ("pull-requests", .pullRequests),
                // The review at an edited markdown file, shown as the document with its edits marked. After
                // another screen, so the thread opens fresh rather than under the pull request sheet's dimming.
                ("review-markdown", .thread("demo-checkout")),
                // The review at an added HTML file, shown rendered with Preview/Code and Open.
                ("review-html", .thread("demo-contrast")),
                // The sidebar By project, scrolled to a task in a group, then the icon picker over it.
                ("sidebar-projects", .thread("demo-coupons")),
                ("machines", .machines),
                // Signing Claude Code in on a machine, at the step that asks for the code.
                ("sign-in", .machines),
                // Claude Code's one-year sign-in, before it starts: what it means.
                ("sign-in-year", .machines),
                // Removing the Mac mini's one-year sign-in, before it goes.
                ("sign-in-remove", .machines),
                ("overview", .overview),
                // Watch mode's card: what Balanced would have asked about or stopped.
                ("overview-insight", .overview),
                ("usage", .usage),
                ("benchmarks", .benchmarks),
                ("benchmark-detail", .benchmark("demo-benchmark-1")),
                ("rooms", .rooms),
                ("room", .room("room-applepay")),
                ("team", .team),
                ("chat-apps", .chatApps),
                // The control plane's pages (the demo org is in Balanced, so there's something in them).
                ("control-dashboard", .control(.dashboard)),
                ("control-agents", .control(.agents)),
                ("control-agent", .control(.agent("ag-mac-claude"))),
                // Suspending an agent: what stops, and what can't be.
                ("control-suspend", .control(.agent("ag-mac-claude"))),
                // An agent nobody owns: Claim, or Assign owner.
                ("control-agent-unowned", .control(.agent("ag-mac-codex"))),
                ("control-activity", .control(.activity)),
                ("control-approvals", .control(.approvals)),
                ("control-policies", .control(.policies)),
                ("control-audit", .control(.audit)),
                // Last, as it adds a task: Codex suspended on its machine, the composer warns,
                // then the task says why it waits.
                ("new-task-suspended", .newTask),
            ]
            try? await Task.sleep(for: .seconds(2))
            for (name, route) in stops {
                stores.newTask.verb = name == "new-task-verb" ? 1 : 0
                if name == "sidebar-projects" { stores.fleet.projects.setView(.project) }
                if name == "thread-pr-dismissed" { stores.dismissedPRs.dismiss("demo-coupons") }
                if name == "pr-sheet" { stores.prSheetThread = "demo-checkout" }
                if name == "review-markdown" {
                    stores.reviewFocus = "docs/checkout.md"
                    stores.reviewThread = "demo-checkout"
                }
                if name == "review-html" {
                    stores.reviewFocus = "docs/contrast.html"
                    stores.reviewThread = "demo-contrast"
                }
                if name == "page-sheet" { stores.openPage = "page-contrast" }
                if name == "control-suspend" { stores.suspendAgent = "ag-mac-claude" }
                if name == "rename-thread" {
                    let shown = stores.fleet.runs.first { $0.id == "demo-checkout" }?.run.topic ?? "Fix the flaky checkout test"
                    stores.renamingThread = ThreadRename(id: "demo-checkout", title: shown)
                }
                if name == "sign-in" { stores.signInTarget = SignInTarget(workerID: "hetzner-vps", machine: "Hetzner VPS", agent: .claude) }
                if name == "sign-in-year" { stores.signInTarget = SignInTarget(workerID: "hetzner-vps", machine: "Hetzner VPS", agent: .claude, mode: .longLived) }
                if name == "sign-in-remove" { stores.signInTarget = SignInTarget(workerID: "mac-mini", machine: "Mac mini", agent: .claude, mode: .signOut) }
                if name == "new-task-suspended" {
                    _ = try? await stores.api.suspendAgent("ag-mac-codex", reason: "Pushed to main twice without review.", revokeCredentials: false, cancelRunning: false)
                    await stores.fleet.refresh()
                    stores.newTask.pick(repo: "github.com/acme/docs")
                    stores.newTask.pick(agent: .codex)
                    stores.newTask.task = "Fix the broken links in the API reference"
                }
                if name == "model-search" {
                    stores.newTask.pick(repo: "github.com/acme/storefront")
                    stores.newTask.pick(agent: .opencode)
                }
                if name == "new-task-antigravity" {
                    stores.newTask.pick(repo: "github.com/acme/storefront")
                    stores.newTask.pick(agent: .antigravity)
                    stores.newTask.pick(model: "gemini-4-neon-high")
                    stores.newTask.task = "Find why the checkout total is off by a cent and fix it"
                }
                if name == "onboarding-safety" { stores.onboardingPreview = .safety }
                if name == "first-task" { stores.onboardingPreview = .firstTask }
                if name == "overview-insight" {
                    await stores.fleet.setEnforcement(.watch, quiet: true)
                    // Leave Overview first, so it opens again at the top where the card is.
                    stores.route = .pullRequests
                    try? await Task.sleep(for: .seconds(1))
                }
                stores.route = route
                // The sign-in sheet reaches the step that asks for the code after a few seconds.
                try? await Task.sleep(for: .seconds(name == "sign-in" ? 6 : name == "sidebar-projects" ? 3.5 : 2.5))
                if name.hasPrefix("sign-in") {
                    captureSheet(folder.appendingPathComponent("\(name)-\(suffix).png"))
                    stores.signInTarget = nil
                    try? await Task.sleep(for: .seconds(1))
                    continue
                }
                if name == "model-search" {
                    stores.modelSearchPreview = "deepseek"
                    try? await Task.sleep(for: .seconds(2))
                    captureWithPopovers(folder.appendingPathComponent("\(name)-\(suffix).png"))
                    stores.modelSearchPreview = nil
                    // Back as it was: the composer on Claude Code.
                    stores.newTask.pick(agent: .claude)
                    try? await Task.sleep(for: .seconds(1))
                    continue
                }
                if name == "rename-thread" {
                    captureSheet(folder.appendingPathComponent("\(name)-\(suffix).png"))
                    stores.renamingThread = nil
                    try? await Task.sleep(for: .seconds(1))
                    continue
                }
                if name == "repo-menu" {
                    stores.repoMenuPreview = true
                    try? await Task.sleep(for: .seconds(2))
                    captureWithPopovers(folder.appendingPathComponent("\(name)-\(suffix).png"))
                    stores.repoMenuPreview = false
                    try? await Task.sleep(for: .seconds(1))
                    continue
                }
                if name == "control-suspend" {
                    captureSheet(folder.appendingPathComponent("\(name)-\(suffix).png"))
                    stores.suspendAgent = nil
                    try? await Task.sleep(for: .seconds(1))
                    continue
                }
                if name == "pr-sheet" || name == "page-sheet" {
                    captureSheet(folder.appendingPathComponent("\(name)-\(suffix).png"))
                    // Close it: the next stop is another screen.
                    if let w = mainWindow, let sheet = w.attachedSheet { w.endSheet(sheet) }
                    try? await Task.sleep(for: .seconds(1))
                    continue
                }
                capture(folder.appendingPathComponent("\(name)-\(suffix).png"))
                if name == "thread-pr-dismissed" { stores.dismissedPRs.restore("demo-coupons") }
                if name == "onboarding-safety" || name == "first-task" { stores.onboardingPreview = nil }
                if name == "new-task-antigravity" {
                    // Back as it was: the composer on Claude Code, empty.
                    stores.newTask.task = ""
                    stores.newTask.pick(agent: .claude)
                }
                // Back to the demo's own level, which the rest of the tour (and the next run) expects.
                if name == "overview-insight" { await stores.fleet.setEnforcement(.balanced, quiet: true) }
                if name == "new-task-suspended" {
                    if let id = await stores.newTask.run() {
                        await stores.fleet.refresh()
                        stores.route = .thread(id)
                        try? await Task.sleep(for: .seconds(2.5))
                        capture(folder.appendingPathComponent("thread-suspended-\(suffix).png"))
                    }
                    // Back as it was: the agent active again, the composer on Claude Code.
                    try? await stores.api.reactivateAgent("ag-mac-codex")
                    stores.newTask.pick(agent: .claude)
                    await stores.fleet.refresh()
                }
                if name == "new-task" {
                    // The menu of skills a slash opens.
                    stores.newTask.task = "/"
                    try? await Task.sleep(for: .seconds(2.5))
                    capture(folder.appendingPathComponent("new-task-slash-\(suffix).png"))
                    stores.newTask.task = ""
                    // New project, from the repo menu, with a name typed.
                    stores.newProjectOpen = true
                    try? await Task.sleep(for: .seconds(1.5))
                    stores.newProject.machineID = "mac-mini"
                    stores.newProject.name = "Recipe Box"
                    try? await Task.sleep(for: .seconds(1))
                    captureSheet(folder.appendingPathComponent("new-project-\(suffix).png"))
                    stores.newProjectOpen = false
                    try? await Task.sleep(for: .seconds(1))
                }
                if name == "sidebar-projects" {
                    stores.fleet.projects.picking = "github.com/acme/storefront"
                    try? await Task.sleep(for: .seconds(2.5))
                    captureSheet(folder.appendingPathComponent("project-icon-\(suffix).png"))
                    stores.fleet.projects.picking = nil
                    // Back to the default, which the rest of the tour (and the next run) expects.
                    stores.fleet.projects.setView(.time)
                    try? await Task.sleep(for: .seconds(1))
                }
            }
            NSApp.terminate(nil)
        }
    }

    private static var mainWindow: NSWindow? {
        NSApp.windows.first { $0.isVisible && $0.contentView != nil && $0.frame.width > 400 && $0.sheetParent == nil }
    }

    /// The sheet open on the main window, which the window's own picture leaves out; the window if there is none.
    private static func captureSheet(_ url: URL) {
        capture(url, window: mainWindow?.attachedSheet ?? mainWindow)
    }

    /// The main window with the popovers open over it, which are windows of their own.
    private static func captureWithPopovers(_ url: URL) {
        guard let main = mainWindow else { return }
        let popovers = NSApp.windows.filter { $0.isVisible && $0 !== main && String(describing: type(of: $0)).contains("Popover") }
        // Front to back: the popovers over the window.
        var ids = (popovers + [main]).map { UnsafeRawPointer(bitPattern: UInt($0.windowNumber)) }
        guard let array = CFArrayCreate(kCFAllocatorDefault, &ids, ids.count, nil),
              let image = CGImage(windowListFromArrayScreenBounds: .null, windowArray: array, imageOption: [.boundsIgnoreFraming, .bestResolution])
        else { return capture(url) }
        try? NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])?.write(to: url)
    }

    private static func capture(_ url: URL) {
        capture(url, window: mainWindow)
    }

    private static func capture(_ url: URL, window: NSWindow?) {
        guard let window else { return }
        // The window server's picture, because `cacheDisplay` leaves out the sidebar's glass and the
        // toolbar and sometimes comes back blank. An app's own windows need no screen recording permission.
        guard let image = CGWindowListCreateImage(.null, .optionIncludingWindow, CGWindowID(window.windowNumber), [.boundsIgnoreFraming, .bestResolution]) else { return }
        try? NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])?.write(to: url)
    }
}
