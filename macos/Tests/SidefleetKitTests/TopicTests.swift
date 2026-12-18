import Foundation
import XCTest
@testable import SidefleetKit

/// A thread is called by its topic, written by its agent, and the first line of its message until then.
final class TopicTests: XCTestCase {
    private func decode<T: Decodable>(_ v: JSONValue, _ t: T.Type = T.self) throws -> T {
        try JSONDecoder().decode(T.self, from: JSONEncoder().encode(v))
    }

    func testATopicNamesTheThreadOnceWritten() throws {
        let task = "\n  The checkout test is flaky. \nIt fails one run in five."
        var t = Turn(run: try decode(["id": "r1", "task": JSONValue.string(task), "status": "running", "created_at": "2026-11-07T07:00:00Z"]))
        XCTAssertEqual(t.run.topic, "The checkout test is flaky.")
        _ = t.apply(RunEvent(runID: "r1", seq: 1, kind: "title", payload: ["title": "Fix the flaky checkout test"], at: Date()))
        XCTAssertEqual(t.run.topic, "Fix the flaky checkout test")
        XCTAssertEqual(t.run.task, task, "the message stays as it was")
    }

    func testOnlyLongFirstMessagesFold() throws {
        func run(_ task: String) throws -> Run { try decode(["id": "r", "task": JSONValue.string(task), "status": "queued", "created_at": "2026-11-07T07:00:00Z"]) }
        XCTAssertFalse(try run("Fix the login loop\n").foldable)
        XCTAssertFalse(try run(Array(repeating: "a", count: 10).joined(separator: "\n")).foldable)
        XCTAssertTrue(try run(Array(repeating: "a", count: 11).joined(separator: "\n")).foldable)
        XCTAssertTrue(try run(String(repeating: "a", count: 701)).foldable)
    }
}
