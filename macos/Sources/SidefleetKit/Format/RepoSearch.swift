import Foundation

// Finding a repo: ports of the search in web/src/lib/sf/ui/RepoPicker.svelte and of the repo menu's
// sections in web/src/lib/sf/repoMenu.ts.

public enum RepoSearch {
    /// What was typed, as words: a repo must hold every one.
    public static func terms(_ query: String) -> [String] {
        query.lowercased().split(whereSeparator: \.isWhitespace).map(String.init)
    }

    /// Searches the readable name and each machine's folder name for the project.
    public static func matches(label: String, folders: [String], terms: [String]) -> Bool {
        let haystack = (label + " " + folders.joined(separator: " ")).lowercased()
        return terms.allSatisfy { haystack.contains($0) }
    }

    /// The name cut into runs, the ones a term matched marked: each term marks where it first appears.
    public static func parts(_ name: String, terms: [String]) -> [(text: String, marked: Bool)] {
        let chars = Array(name)
        var marks = [Bool](repeating: false, count: chars.count)
        for t in terms {
            guard let r = name.range(of: t, options: .caseInsensitive) else { continue }
            let start = name.distance(from: name.startIndex, to: r.lowerBound)
            let end = name.distance(from: name.startIndex, to: r.upperBound)
            for k in start..<min(end, chars.count) { marks[k] = true }
        }
        var out: [(text: String, marked: Bool)] = []
        for (i, c) in chars.enumerated() {
            if let last = out.last, last.marked == marks[i] {
                out[out.count - 1].text.append(c)
            } else {
                out.append((String(c), marks[i]))
            }
        }
        return out
    }

    /// Chosen repos first, then by name: frozen when the picker opens, so rows don't jump while ticking.
    public static func order(_ repos: [String], chosen: Set<String>) -> [String] {
        repos.sorted { a, b in
            let (x, y) = (chosen.contains(a), chosen.contains(b))
            if x != y { return x }
            return Format.repoLabel(a).localizedCompare(Format.repoLabel(b)) == .orderedAscending
        }
    }

    // MARK: The repo menu

    public enum Section: String, Sendable {
        case recent, pinned, all, other, matches

        /// The heading above the section's first row, if it has one.
        public var heading: String? {
            switch self {
            case .recent: "Recent"
            case .pinned: "Pinned"
            case .other: "Other repos"
            case .all, .matches: nil
            }
        }
    }

    public struct Row: Equatable, Sendable {
        public var repo: String
        public var section: Section
        public init(repo: String, section: Section) {
            self.repo = repo
            self.section = section
        }
    }

    /// How many recent repos sit above the pinned ones.
    public static let recentCount = 3

    /// Repos of these runs, newest first and each once.
    public static func recent(_ runs: [(repo: String, at: Date)], limit: Int = recentCount) -> [String] {
        var out: [String] = []
        for r in runs.sorted(by: { $0.at > $1.at }) where !r.repo.isEmpty && !out.contains(r.repo) {
            out.append(r.repo)
            if out.count >= limit { break }
        }
        return out
    }

    /// The menu's rows. With nothing typed: the chosen repo if nothing else lists it, up to three recent
    /// repos, then the other pinned ones, then the rest (only when nothing is pinned; with pins, search
    /// reaches them). Each repo appears once. With a search: every match in one list, names that start
    /// with a word you typed first, then the repos you use.
    public static func rows(repos: [String], pinned: Set<String>, recent: [String], query: String, current: String = "",
                            folders: [String: [String]] = [:]) -> [Row] {
        let known = Set(repos)
        let ts = terms(query)
        let byLabel: (String, String) -> Bool = { Format.repoLabel($0).localizedCompare(Format.repoLabel($1)) == .orderedAscending }
        if !ts.isEmpty {
            let used = pinned.union(recent)
            func starts(_ r: String) -> Bool {
                let name = Format.repoLabel(r).lowercased().split(separator: "/").last.map(String.init) ?? ""
                return ts.contains { name.hasPrefix($0) }
            }
            return repos
                .filter { matches(label: Format.repoLabel($0), folders: folders[$0] ?? [], terms: ts) }
                .sorted { a, b in
                    if starts(a) != starts(b) { return starts(a) }
                    if used.contains(a) != used.contains(b) { return used.contains(a) }
                    return byLabel(a, b)
                }
                .map { Row(repo: $0, section: .matches) }
        }
        var rows: [Row] = []
        var seen = Set<String>()
        func add(_ r: String, _ section: Section) {
            guard known.contains(r), seen.insert(r).inserted else { return }
            rows.append(Row(repo: r, section: section))
        }
        let top = Array(recent.prefix(recentCount))
        let anyPinned = repos.contains { pinned.contains($0) }
        if !current.isEmpty, !(top.contains(current) || pinned.contains(current) || !anyPinned) { add(current, .recent) }
        top.forEach { add($0, .recent) }
        pinned.sorted(by: byLabel).forEach { add($0, .pinned) }
        if !anyPinned {
            let rest: Section = rows.isEmpty ? .all : .other
            repos.sorted(by: byLabel).forEach { add($0, rest) }
        }
        return rows
    }

    /// How many repos only a search finds: the ones the list leaves out while nothing is typed.
    public static func hiddenCount(repos: [String], shown: [Row], query: String) -> Int {
        terms(query).isEmpty ? repos.count - shown.count : 0
    }
}
