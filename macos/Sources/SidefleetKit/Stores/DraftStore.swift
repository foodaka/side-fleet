import Foundation

/// What you've typed and not sent, by thread, kept when a phone closes the app behind your back.
/// Text only: attached images stay in memory.
@MainActor
public final class DraftStore {
    /// The new-task box.
    public static let newTask = "new"

    private var drafts: [String: String]
    private let defaults: UserDefaults
    private static let key = "sidefleet_drafts"
    private static let keep = 50

    public init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        drafts = (defaults.dictionary(forKey: Self.key) as? [String: String]) ?? [:]
    }

    public subscript(id: String) -> String {
        get { drafts[id] ?? "" }
        set {
            let blank = newValue.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            guard (drafts[id] ?? "") != (blank ? "" : newValue) else { return }
            drafts[id] = blank ? nil : newValue
            // Which ones go doesn't matter much: nobody has fifty half-written replies they miss.
            while drafts.count > Self.keep, let other = drafts.keys.first(where: { $0 != id && $0 != Self.newTask }) { drafts[other] = nil }
            defaults.set(drafts, forKey: Self.key)
        }
    }

    public func clear() {
        drafts = [:]
        defaults.removeObject(forKey: Self.key)
    }
}
