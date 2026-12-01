import Foundation

// The multiple-choice questions Claude Code asks with its AskUserQuestion tool. The control plane
// treats one as an approval whose `tool_name` is "AskUserQuestion": answering approves it with
// `{answers}`, dismissing denies it.

/// One question of an AskUserQuestion call.
public struct AgentQuestion: Sendable, Hashable {
    public struct Option: Sendable, Hashable {
        public var label: String
        public var description: String
        /// Shown under the option when present.
        public var preview: String?

        public init(label: String, description: String = "", preview: String? = nil) {
            self.label = label
            self.description = description
            self.preview = preview
        }
    }

    public var question: String
    /// A short name for it, like "Colour".
    public var header: String
    public var multiSelect: Bool
    public var options: [Option]

    public init(question: String, header: String = "", multiSelect: Bool = false, options: [Option] = []) {
        self.question = question
        self.header = header
        self.multiSelect = multiSelect
        self.options = options
    }

    /// The tool's name in the approval.
    public static let tool = "AskUserQuestion"

    /// The questions in an approval's `input`. Strings can arrive clipped or redacted, so anything
    /// missing becomes empty rather than failing.
    public static func list(_ input: JSONValue) -> [AgentQuestion] {
        (input["questions"]?.array ?? []).compactMap { q in
            guard q.object != nil else { return nil }
            let options = (q["options"]?.array ?? []).compactMap { o -> Option? in
                if let label = o.string { return Option(label: label) }
                guard o.object != nil else { return nil }
                let preview = o["preview"]?.string.flatMap { $0.isEmpty ? nil : $0 }
                return Option(label: o["label"]?.string ?? "", description: o["description"]?.string ?? "", preview: preview)
            }
            return AgentQuestion(question: q["question"]?.string ?? "", header: q["header"]?.string ?? "",
                                 multiSelect: q["multiSelect"]?.bool ?? false, options: options)
        }
    }

    /// The header, else the question itself.
    public var title: String { header.isEmpty ? question : header }

    /// What the reply box asks for while this question is open.
    public var placeholder: String {
        options.isEmpty ? "Type your answer" : "Type your own answer, or leave this blank to use the selected option"
    }
}

extension ApprovalItem {
    /// A question for the person (Claude Code's AskUserQuestion), not a tool call to allow.
    public var isQuestion: Bool { name == AgentQuestion.tool }

    public var questions: [AgentQuestion] { AgentQuestion.list(input) }

    /// The one-line record in the timeline once it's over:
    /// "Answered: Colour → Teal · Style → Flat, Outline".
    public var questionOutcome: String {
        switch status {
        case "approved":
            let qs = questions
            let given = (answers ?? []).enumerated().compactMap { i, a -> String? in
                let a = a.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !a.isEmpty else { return nil }
                let title = i < qs.count ? qs[i].title : ""
                return title.isEmpty ? a : "\(title) → \(a)"
            }
            return given.isEmpty ? "Answered" : "Answered: " + given.joined(separator: " · ")
        case "denied": return "Dismissed"
        case "expired": return "Nobody answered in time"
        case "cancelled": return "Not answered: the run ended"
        default: return "Waiting for your answer"
        }
    }
}

/// Answering a question in the panel above the composer: which question is showing, what's picked
/// and typed for each, and the answers that go to the control plane. Kept per question id while it
/// waits, so switching tasks loses nothing.
public struct QuestionForm: Sendable, Hashable {
    public let id: String
    public let questions: [AgentQuestion]
    /// Which question is showing.
    public private(set) var step = 0
    /// The options picked for each question, by index, in the order they're listed.
    public private(set) var picked: [[Int]]
    /// What the person typed for each question. Not blank, it replaces the options.
    public private(set) var typed: [String]
    /// Folded to one line, to read the chat behind it.
    public var collapsed = false

    public init(id: String, questions: [AgentQuestion]) {
        self.id = id
        self.questions = questions
        picked = Array(repeating: [], count: questions.count)
        typed = Array(repeating: "", count: questions.count)
    }

    public init(_ item: ApprovalItem) { self.init(id: item.id, questions: item.questions) }

    /// How long after a single-select pick the panel moves to the next question.
    public static let advanceDelay: Duration = .milliseconds(200)

    public var count: Int { questions.count }
    public var current: AgentQuestion? { step < count ? questions[step] : nil }
    public var isFirst: Bool { step == 0 }
    public var isLast: Bool { step >= count - 1 }
    /// "1/2", or nothing for a single question.
    public var position: String? { count > 1 ? "\(step + 1)/\(count)" : nil }

    /// "Colour · Which colour should the button be?", for the folded panel.
    public var oneLine: String {
        guard let q = current else { return "" }
        return [q.header, q.question].filter { !$0.isEmpty }.joined(separator: " · ")
    }

    /// The free-text answer to the question showing.
    public var currentTyped: String {
        get { step < count ? typed[step] : "" }
        set { if step < count { typed[step] = newValue } }
    }

    public func isPicked(_ option: Int, question: Int? = nil) -> Bool {
        let q = question ?? step
        return q < count && picked[q].contains(option)
    }

    /// Pick an option of the question showing (multi-select toggles it). True when it was a
    /// single-select pick with a question after it: the panel moves on by itself shortly.
    @discardableResult
    public mutating func pick(_ option: Int) -> Bool {
        guard let q = current, option >= 0, option < q.options.count else { return false }
        if q.multiSelect {
            if let i = picked[step].firstIndex(of: option) {
                picked[step].remove(at: i)
            } else {
                picked[step].append(option)
                picked[step].sort()
            }
            return false
        }
        picked[step] = [option]
        // Picking an option is choosing it: typed words would quietly win over it otherwise.
        typed[step] = ""
        return !isLast
    }

    /// The option a key picks: "1" is the first, up to "9".
    public func option(forKey key: String) -> Int? {
        guard key.count == 1, let n = Int(key), n >= 1, n <= 9, let q = current, n <= q.options.count else { return nil }
        return n - 1
    }

    /// The answer to question `i`: what was typed, else the picked labels joined with ", ", else blank.
    public func answer(_ i: Int) -> String {
        guard i < count else { return "" }
        let own = typed[i].trimmingCharacters(in: .whitespacesAndNewlines)
        if !own.isEmpty { return own }
        let options = questions[i].options
        return picked[i].filter { $0 < options.count }.map { options[$0].label }.joined(separator: ", ")
    }

    /// One per question, in order. Blank means left unanswered.
    public var answers: [String] { (0..<count).map(answer) }

    public func isAnswered(_ i: Int) -> Bool { !answer(i).isEmpty }

    /// The server takes the answers once at least one isn't blank.
    public var canSubmit: Bool { answers.contains { !$0.isEmpty } }

    /// The send button: "Next question" until the last, then "Submit answer(s)".
    public var sendLabel: String {
        if !isLast { return "Next question" }
        return count > 1 ? "Submit answers" : "Submit answer"
    }

    /// The send button can be pressed: it always moves on, and submits once something is answered.
    public var canSend: Bool { !isLast || canSubmit }

    public mutating func next() { if step < count - 1 { step += 1 } }
    public mutating func back() { if step > 0 { step -= 1 } }

    /// Move on after a pick, unless the person already went elsewhere.
    public mutating func advance(from: Int) { if step == from { next() } }

    public mutating func go(to i: Int) { if i >= 0, i < count { step = i } }
}
