import Foundation
import XCTest
@testable import SidefleetKit

/// Claude Code's AskUserQuestion: an approval whose tool is "AskUserQuestion", answered in a panel
/// above the composer.
final class QuestionTests: XCTestCase {
    private let input: JSONValue = ["questions": [
        ["question": "Which colour should the button be?", "header": "Colour", "multiSelect": false, "options": [
            ["label": "Red", "description": "Red button"],
            ["label": "Teal", "description": "Teal button", "preview": "<button class=teal>"],
        ]],
        ["question": "Which style?", "header": "Style", "multiSelect": true, "options": [
            ["label": "Flat", "description": ""], ["label": "Outline"], ["label": "Shadow"],
        ]],
    ]]

    private func turn() -> Turn {
        let run = try! JSONDecoder().decode(Run.self, from: Data(#"{"id":"r1","task":"t","status":"running","created_at":"2026-11-30T10:00:00Z"}"#.utf8))
        return Turn(run: run)
    }

    private func event(_ seq: Int, _ kind: String, _ payload: JSONValue) -> RunEvent {
        RunEvent(runID: "r1", seq: seq, kind: kind, payload: payload, at: Date(timeIntervalSince1970: 1000))
    }

    private func asked(_ t: inout Turn) -> ApprovalItem? {
        t.apply(event(1, "approval_requested", [
            "id": "q1", "tool_name": "AskUserQuestion", "summary": "Which colour should the button be? (+1 more)",
            "input": input, "status": "pending", "expires_at": "2026-11-30T10:11:00Z",
        ]))
        if case .approval(let a)? = t.items.last { return a }
        return nil
    }

    func testTheEventsDecodeIntoAQuestion() throws {
        var t = turn()
        let item = try XCTUnwrap(asked(&t))
        XCTAssertTrue(item.isQuestion)
        XCTAssertEqual(t.activity, "Waiting for your answer")
        let qs = item.questions
        XCTAssertEqual(qs.count, 2)
        XCTAssertEqual(qs[0].header, "Colour")
        XCTAssertFalse(qs[0].multiSelect)
        XCTAssertEqual(qs[0].options.map(\.label), ["Red", "Teal"])
        XCTAssertEqual(qs[0].options[1].preview, "<button class=teal>")
        XCTAssertNil(qs[0].options[0].preview)
        XCTAssertTrue(qs[1].multiSelect)
        XCTAssertEqual(qs[1].options[1].description, "", "a missing description is empty")
        XCTAssertEqual(item.questionOutcome, "Waiting for your answer")

        t.apply(event(2, "approval_decided", ["id": "q1", "tool_name": "AskUserQuestion", "status": "approved", "decided_by": "ada", "answers": ["Teal", "Flat, Outline"]]))
        guard case .approval(let done)? = t.items.last else { return XCTFail() }
        XCTAssertEqual(done.answers, ["Teal", "Flat, Outline"])
        XCTAssertEqual(done.questionOutcome, "Answered: Colour → Teal · Style → Flat, Outline")
        XCTAssertEqual(t.activity, "Thinking")
    }

    func testEveryWayItCanEnd() throws {
        var t = turn()
        _ = asked(&t)
        t.apply(event(2, "approval_decided", ["id": "q1", "status": "approved", "answers": ["", "my own words"]]))
        guard case .approval(let some)? = t.items.last else { return XCTFail() }
        XCTAssertEqual(some.questionOutcome, "Answered: Style → my own words", "a blank answer is left out")

        for (status, line) in [("denied", "Dismissed"), ("expired", "Nobody answered in time")] {
            var t = turn()
            _ = asked(&t)
            t.apply(event(2, "approval_decided", ["id": "q1", "status": .string(status), "answers": .null]))
            guard case .approval(let a)? = t.items.last else { return XCTFail() }
            XCTAssertEqual(a.questionOutcome, line)
            XCTAssertNil(a.answers)
        }

        var ended = turn()
        _ = asked(&ended)
        ended.apply(event(2, "status", ["status": "stopped"]))
        guard case .approval(let cancelled)? = ended.items.first(where: { if case .approval = $0 { true } else { false } }) else { return XCTFail() }
        XCTAssertEqual(cancelled.questionOutcome, "Not answered: the run ended")
    }

    func testAClippedOrRedactedInputStillDecodes() {
        let qs = AgentQuestion.list(["questions": [["question": "Pick one", "options": ["A", ["label": "B"], 3]], "junk"]])
        XCTAssertEqual(qs.count, 1)
        XCTAssertEqual(qs[0].options.map(\.label), ["A", "B"])
        XCTAssertEqual(qs[0].title, "Pick one", "no header: the question stands in")
        XCTAssertTrue(AgentQuestion.list(["questions": "[redacted]"]).isEmpty)
        XCTAssertEqual(AgentQuestion(question: "Name?").placeholder, "Type your answer")
        XCTAssertEqual(qs[0].placeholder, "Type your own answer, or leave this blank to use the selected option")
    }

    func testTheAnswerDecodes() throws {
        let d = try JSONDecoder().decode(ApprovalDecision.self, from: Data(#"{"id":"q1","status":"approved","decided_by":"ada","answers":["Teal",""]}"#.utf8))
        XCTAssertEqual(d.answers, ["Teal", ""])
        let plain = try JSONDecoder().decode(ApprovalDecision.self, from: Data(#"{"id":"a1","status":"denied","message":null}"#.utf8))
        XCTAssertNil(plain.answers)
    }

    func testTheStepper() {
        var form = QuestionForm(id: "q1", questions: AgentQuestion.list(input))
        XCTAssertEqual(form.position, "1/2")
        XCTAssertEqual(form.oneLine, "Colour · Which colour should the button be?")
        XCTAssertTrue(form.isFirst)
        XCTAssertFalse(form.canSubmit)
        XCTAssertEqual(form.sendLabel, "Next question")
        XCTAssertTrue(form.canSend, "moving on without an answer is fine")

        // A single-select pick fills at once and moves on by itself.
        XCTAssertTrue(form.pick(1))
        XCTAssertTrue(form.isPicked(1))
        XCTAssertEqual(form.answers, ["Teal", ""])
        XCTAssertTrue(form.canSubmit)
        form.advance(from: 0)
        XCTAssertEqual(form.position, "2/2")
        XCTAssertEqual(form.sendLabel, "Submit answers")
        form.advance(from: 0)
        XCTAssertEqual(form.position, "2/2", "a late move-on after the person went elsewhere does nothing")

        // Multi-select toggles, waits for the person, and joins the labels in their listed order.
        XCTAssertFalse(form.pick(2))
        XCTAssertFalse(form.pick(0))
        XCTAssertEqual(form.answer(1), "Flat, Shadow")
        form.pick(2)
        XCTAssertEqual(form.answer(1), "Flat")
        form.pick(1)
        XCTAssertEqual(form.answers, ["Teal", "Flat, Outline"])
        XCTAssertFalse(form.pick(7), "no such option")

        // Going back keeps what was given.
        form.back()
        XCTAssertEqual(form.position, "1/2")
        XCTAssertTrue(form.isPicked(1))
        // Typed words replace the option.
        form.currentTyped = "  my own words "
        XCTAssertEqual(form.answers, ["my own words", "Flat, Outline"])
        // Picking an option again is choosing it over the words.
        form.pick(0)
        XCTAssertEqual(form.currentTyped, "")
        XCTAssertEqual(form.answer(0), "Red")
        form.next()
        form.next()
        XCTAssertEqual(form.position, "2/2", "no step past the last")
    }

    func testTheLastSingleSelectDoesNotSubmitByItself() {
        var form = QuestionForm(id: "q", questions: [AgentQuestion(question: "Ship it?", header: "Ship", options: [.init(label: "Yes"), .init(label: "No")])])
        XCTAssertNil(form.position, "one question needs no count")
        XCTAssertEqual(form.sendLabel, "Submit answer")
        XCTAssertFalse(form.canSend)
        XCTAssertFalse(form.pick(0), "nothing to move on to")
        XCTAssertTrue(form.canSend)
        XCTAssertEqual(form.answers, ["Yes"])
    }

    func testKeysPickOptions() {
        let form = QuestionForm(id: "q1", questions: AgentQuestion.list(input))
        XCTAssertEqual(form.option(forKey: "1"), 0)
        XCTAssertEqual(form.option(forKey: "2"), 1)
        XCTAssertNil(form.option(forKey: "3"), "only two options")
        XCTAssertNil(form.option(forKey: "0"))
        XCTAssertNil(form.option(forKey: "a"))
        XCTAssertNil(form.option(forKey: "12"))
    }

    func testNoQuestionsCanOnlyBeDismissed() {
        let form = QuestionForm(id: "q", questions: [])
        XCTAssertNil(form.current)
        XCTAssertFalse(form.canSubmit)
        XCTAssertFalse(form.canSend)
        XCTAssertEqual(form.answers, [])
    }

    func testAQuestionIsHeldInTheInbox() throws {
        let item = try JSONDecoder().decode(InboxItem.self, from: Data(#"{"id":"t1","title":"Redesign","reason":"question_asked","label":"Has a question for you","detail":"Which layout?","since":"2026-11-30T10:00:00Z"}"#.utf8))
        XCTAssertTrue(item.isHeld)
        XCTAssertEqual(InboxStore.tone("question_asked"), .run)
    }

}

/// Answering and dismissing the demo's question, as the panel does.
@MainActor
final class QuestionStoreTests: XCTestCase {
    private func eventually(_ what: String, timeout: TimeInterval = 10, _ check: () -> Bool) async {
        let end = Date().addingTimeInterval(timeout)
        while Date() < end {
            if check() { return }
            try? await Task.sleep(for: .milliseconds(20))
        }
        XCTFail("never happened: \(what)")
    }

    func testAnsweringTheDemoQuestion() async throws {
        let api = API(backend: DemoBackend(speed: 50))
        let inbox = InboxStore(api: api)
        inbox.connect()
        await eventually("the inbox loads") { inbox.loaded }
        XCTAssertEqual(inbox.item(for: "demo-cart")?.reason, "question_asked")
        XCTAssertEqual(inbox.item(for: "demo-cart")?.detail, "Which layout should the empty cart use?")

        let thread = ThreadStore(api: api, liveInterval: .milliseconds(1))
        await thread.load("demo-cart")
        await eventually("the question arrives") { thread.question != nil }
        let item = try XCTUnwrap(thread.question)
        XCTAssertEqual(thread.held, 0, "a question isn't a command waiting for approval")
        XCTAssertEqual(thread.turns[0].activity, "Waiting for your answer")
        var form = QuestionForm(item)
        XCTAssertEqual(form.count, 2)

        do {
            try await thread.answer(item, answers: ["", ""])
            XCTFail("blank answers are refused")
        } catch APIError.status(let code, _) {
            XCTAssertEqual(code, 400)
        }
        do {
            try await thread.answer(item, answers: ["Only one"])
            XCTFail("one answer per question")
        } catch APIError.status(let code, _) {
            XCTAssertEqual(code, 400)
        }

        form.pick(1)
        form.advance(from: 0)
        form.pick(0)
        form.pick(1)
        try await thread.answer(item, answers: form.answers)
        XCTAssertNil(thread.question)
        guard case .approval(let done)? = thread.turns[0].items.first(where: { if case .approval = $0 { true } else { false } }) else { return XCTFail() }
        XCTAssertEqual(done.answers, ["Product suggestions", "Recently viewed, Best sellers"])
        XCTAssertEqual(done.questionOutcome, "Answered: Layout → Product suggestions · Suggestions → Recently viewed, Best sellers")
        await eventually("it carries on and finishes") { thread.turns[0].run.status == .succeeded }
        await eventually("answered: no longer held") { inbox.item(for: "demo-cart")?.reason != "question_asked" }
        do {
            try await thread.answer(item, answers: form.answers)
            XCTFail("only once")
        } catch APIError.status(let code, _) {
            XCTAssertEqual(code, 409)
        }
        thread.dispose()
        inbox.disconnect()
    }

    func testDismissingTheDemoQuestion() async throws {
        let api = API(backend: DemoBackend(speed: 50))
        let thread = ThreadStore(api: api, liveInterval: .milliseconds(1))
        await thread.load("demo-cart")
        await eventually("the question arrives") { thread.question != nil }
        let item = try XCTUnwrap(thread.question)
        try await thread.dismiss(item)
        XCTAssertNil(thread.question)
        guard case .approval(let done)? = thread.turns[0].items.first(where: { if case .approval = $0 { true } else { false } }) else { return XCTFail() }
        XCTAssertEqual(done.questionOutcome, "Dismissed")
        await eventually("it carries on without") { thread.turns[0].run.status == .succeeded }
        thread.dispose()
    }
}
