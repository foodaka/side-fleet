import Foundation
import XCTest
@testable import SidefleetKit

/// HTML pages an agent showed (`show_html`): how the thread keeps them, and how they're framed.
final class PageTests: XCTestCase {
    private func decode<T: Decodable>(_ v: JSONValue, _ t: T.Type = T.self) throws -> T {
        try JSONDecoder().decode(T.self, from: JSONEncoder().encode(v))
    }

    private func ev(_ seq: Int, _ kind: String, _ p: JSONValue) -> RunEvent {
        RunEvent(runID: "r1", seq: seq, kind: kind, payload: p, at: Date(timeIntervalSince1970: 1000))
    }

    func testAShownPageRidesOnItsTool() throws {
        var t = Turn(run: try decode(["id": "r1", "task": "t", "status": "running", "created_at": "2026-11-07T07:00:00Z"]))
        t.apply(ev(1, "tool_use", ["id": "a", "name": "mcp__sidefleet__show_html", "summary": "docs/plan.html"]))
        XCTAssertEqual(t.activity, "Showing a page…")
        t.apply(ev(2, "tool_result", ["tool_use_id": "a", "content": "Shown", "is_error": false, "page": ["id": "p1", "title": "Plan", "bytes": 6200]]))
        guard case .tools(_, let tools) = t.groups.first else { return XCTFail("a tool group") }
        XCTAssertEqual(tools[0].page, PageRef(id: "p1", title: "Plan", bytes: 6200))
        XCTAssertEqual(tools[0].verb, "Showed")
        XCTAssertEqual(ToolSummary.line(tools), "Showed a page")
        XCTAssertEqual(ToolSummary.icon(tools[0].name), .page)
        t.apply(ev(3, "tool_use", ["id": "b", "name": "Read", "summary": "a.html"]))
        t.apply(ev(4, "tool_result", ["tool_use_id": "b", "content": "<p>", "is_error": false]))
        guard case .tools(_, let both) = t.groups.first else { return XCTFail("a tool group") }
        XCTAssertNil(both[1].page)
        XCTAssertEqual(ToolSummary.line(both), "Read a file, showed a page")
    }

    func testSizesReadLikeThePage() {
        XCTAssertEqual(PageRef(id: "a", title: "", bytes: 5833).size, "6 KB")
        XCTAssertEqual(PageRef(id: "a", title: "", bytes: 12).size, "1 KB")
        XCTAssertEqual(PageRef(id: "a", title: "", bytes: 1_150_000).size, "1.1 MB")
    }

    func testThePolicyGoesFirstAndKeepsTheDoctype() {
        let meta = "<meta http-equiv=\"Content-Security-Policy\" content=\"\(PageHTML.csp)\">"
        XCTAssertEqual(PageHTML.framed("<!DOCTYPE html><h1>Hi</h1>"), "<!DOCTYPE html>\(meta)<h1>Hi</h1>")
        XCTAssertEqual(PageHTML.framed("\n  <!doctype html>\n<p>x"), "\n  <!doctype html>\(meta)\n<p>x")
        XCTAssertEqual(PageHTML.framed("<p>no doctype</p>"), "\(meta)<p>no doctype</p>")
        XCTAssertTrue(PageHTML.csp.contains("connect-src 'none'"), "a page can't call anything")
        XCTAssertTrue(PageHTML.csp.contains("form-action 'none'"))
    }

    func testTheDemoServesItsPage() async throws {
        let api = API(backend: DemoBackend(speed: 50))
        let html = try await api.page("page-contrast")
        XCTAssertTrue(html.hasPrefix("<!doctype html>"))
        XCTAssertTrue(html.contains("Product cards: contrast"))
        do {
            _ = try await api.page("nope")
            XCTFail("a missing page is a 404")
        } catch {
            XCTAssertEqual((error as? APIError)?.httpStatus, 404)
        }
    }
}
