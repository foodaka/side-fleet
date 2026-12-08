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

    func testFencedHtmlDetectionAndTitles() {
        XCTAssertTrue(PageHTML.isHtmlLang("html"))
        XCTAssertTrue(PageHTML.isHtmlLang("HTML"))
        XCTAssertTrue(PageHTML.isHtmlLang("htm"))
        XCTAssertTrue(PageHTML.isHtmlLang("  html title=\"proto\" "))
        XCTAssertFalse(PageHTML.isHtmlLang("tsx"))
        XCTAssertFalse(PageHTML.isHtmlLang(nil))

        XCTAssertTrue(PageHTML.isPreviewableHtml(language: "html", code: "<!doctype html><h1>Hi</h1>"))
        XCTAssertTrue(PageHTML.isPreviewableHtml(language: "html", code: "<button>Save</button>"))
        XCTAssertFalse(PageHTML.isPreviewableHtml(language: "html", code: "plain text"))
        XCTAssertFalse(PageHTML.isPreviewableHtml(language: "swift", code: "<div>nope</div>"))

        XCTAssertTrue(PageHTML.isHtmlDocument("<!DOCTYPE html><html><body>Hi</body></html>"))
        XCTAssertTrue(PageHTML.isHtmlDocument("<html lang=\"en\"></html>"))
        XCTAssertTrue(PageHTML.isHtmlDocument("<style>p{}</style><body>Hi</body>"))
        XCTAssertFalse(PageHTML.isHtmlDocument("<button>Save</button>"))
        XCTAssertFalse(PageHTML.isHtmlDocument("<style>.a{color:red}</style>"))

        XCTAssertEqual(PageHTML.title(from: "<html><head><title>Pricing &amp; Plans</title></head></html>", fallback: "proto.html"), "Pricing & Plans")
        XCTAssertEqual(PageHTML.title(from: "<TITLE>\n  Checkout   Prototype \n</TITLE>", fallback: "HTML"), "Checkout Prototype")
        XCTAssertEqual(PageHTML.title(from: "<title>  </title><h1>Hi</h1>", fallback: "proto.html"), "proto.html")
        XCTAssertEqual(PageHTML.title(from: "<h1>No title</h1>", fallback: "HTML"), "HTML")
    }

    func testDiffHtmlPreviewExtractsAddedAndModifiedHtml() throws {
        XCTAssertTrue(MarkdownPreview.isHtml("docs/proto.html"))
        XCTAssertTrue(MarkdownPreview.isHtml("MOCKUP.HTM"))
        XCTAssertFalse(MarkdownPreview.isHtml("README.md"))

        let added = try decode([
            "path": "docs/proto.html", "status": "added", "additions": 2, "deletions": 0,
            "patch": "@@ -0,0 +1,2 @@\n+<!doctype html>\n+<h1>Hi</h1>\n",
        ] as JSONValue, DiffFile.self)
        let hunks = DiffParser.parse(added.patch ?? "")
        XCTAssertEqual(MarkdownPreview.htmlText(added, hunks: hunks), "<!doctype html>\n<h1>Hi</h1>\n")

        let modified = try decode([
            "path": "docs/proto.html", "status": "modified", "additions": 1, "deletions": 1,
            "patch": "@@ -1 +1 @@\n-<h1>Old</h1>\n+<h1>New</h1>\n",
            "text": "<!doctype html>\n<h1>New</h1>\n",
        ] as JSONValue, DiffFile.self)
        XCTAssertEqual(MarkdownPreview.htmlText(modified, hunks: nil), "<!doctype html>\n<h1>New</h1>\n")

        let deleted = try decode([
            "path": "docs/proto.html", "status": "deleted", "additions": 0, "deletions": 1,
            "patch": "@@ -1 +0,0 @@\n-<h1>Old</h1>\n",
        ] as JSONValue, DiffFile.self)
        XCTAssertNil(MarkdownPreview.htmlText(deleted, hunks: DiffParser.parse(deleted.patch ?? "")))
    }
}
