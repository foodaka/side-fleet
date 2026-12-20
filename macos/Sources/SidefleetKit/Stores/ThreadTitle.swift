import Foundation

/// The thread being renamed in the Rename sheet.
public struct ThreadRename: Sendable, Hashable, Identifiable {
    public var id: String
    /// What it's called now, which the field starts with.
    public var title: String

    public init(id: String, title: String) {
        self.id = id
        self.title = String(title.prefix(ThreadTitle.maxChars))
    }
}

/// Rules for a thread's title, as the control plane keeps them (crates/server/src/titles.rs) and the
/// page applies them (web/src/lib/sf/topic.ts).
public enum ThreadTitle {
    /// The longest title the control plane keeps.
    public static let maxChars = 80

    /// A title someone typed: one line, spaces collapsed. Nil when nothing is left or it's too long.
    public static func typed(_ s: String) -> String? {
        let line = s.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        return !line.isEmpty && line.count <= maxChars ? line : nil
    }

    /// Whether a thread's agent can write its title again: Claude Code and Codex do; another agent
    /// may be a local model.
    public static func writes(agent: AgentID, latest: AgentID?) -> Bool {
        [agent, latest].contains { $0 == .claude || $0 == .codex }
    }
}
