import AppIntents
import SidefleetKit

/// "New Sidefleet task" from Siri, Spotlight, Shortcuts or the Action button: opens the new-task box, with
/// what you said in it. It doesn't start by itself, so a misheard word can't set an agent off.
struct NewTaskIntent: AppIntent {
    static let title: LocalizedStringResource = "New Task"
    static let description = IntentDescription("Opens Sidefleet at a new task, with your words in the box.")
    static let openAppWhenRun = true

    @Parameter(title: "Task", description: "What the agent should do", inputOptions: String.IntentInputOptions(multiline: true))
    var task: String?

    static var parameterSummary: some ParameterSummary { Summary("New task: \(\.$task)") }

    @MainActor
    func perform() async throws -> some IntentResult {
        // Under what's half-written there, not over it.
        if let task, !task.isEmpty, let box = AppSession.shared.stores?.newTask { box.task = [box.task, task].filter { !$0.isEmpty }.joined(separator: "\n\n") }
        AppSession.shared.open(url: URL(string: "sidefleet://new")!)
        return .result()
    }
}

/// "What needs me in Sidefleet?" answered without opening the app.
struct NeedsYouIntent: AppIntent {
    static let title: LocalizedStringResource = "What Needs You"
    static let description = IntentDescription("Says which Sidefleet tasks are waiting on you.")

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        guard let stores = AppSession.shared.stores else { return .result(dialog: "Sign in to Sidefleet first.") }
        let items = try await stores.api.inbox()
        guard !items.isEmpty else { return .result(dialog: "Nothing needs you right now.") }
        let named = items.prefix(3).map { "\($0.title): \($0.label.lowercased())" }.joined(separator: ". ")
        let more = items.count > 3 ? " And \(items.count - 3) more." : ""
        return .result(dialog: "\(Format.plural(items.count, "task needs", "tasks need")) you. \(named).\(more)")
    }
}

struct SidefleetShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(intent: NewTaskIntent(), phrases: ["New \(.applicationName) task", "Start a \(.applicationName) task"], shortTitle: "New Task", systemImageName: "square.and.pencil")
        AppShortcut(intent: NeedsYouIntent(), phrases: ["What needs me in \(.applicationName)", "Check \(.applicationName)"], shortTitle: "What Needs You", systemImageName: "tray")
    }
}
