import Foundation

// HTML pages an agent showed with its show_html tool (a mockup, a chart, a report): a port of
// web/src/lib/sf/page.ts. The control plane serves a page's text, never HTML from its origin, and
// the app shows it in a web view with no website data, JavaScript on and nothing to navigate to,
// under the policy below: no fetch, XHR, WebSocket, forms or frames.

/// A page from a tool result, stored on the control plane (`GET /v1/pages/:id`).
public struct PageRef: Sendable, Hashable, Decodable, Identifiable {
    public var id: String
    public var title: String
    public var bytes: Int

    public init(id: String, title: String, bytes: Int) {
        self.id = id
        self.title = title
        self.bytes = bytes
    }

    public init(from decoder: Decoder) throws {
        let f = try Fields(decoder)
        id = try f.req("id")
        title = f.str("title")
        bytes = f.int("bytes")
    }

    /// "6 KB", "1.1 MB".
    public var size: String {
        bytes < 1024 * 1024 ? "\(max(1, Int((Double(bytes) / 1024).rounded()))) KB" : String(format: "%.1f MB", Double(bytes) / 1024 / 1024)
    }
}

public enum PageHTML {
    /// The tool an agent shows a page with.
    public static let tool = "mcp__sidefleet__show_html"

    /// What a page may load: scripts, styles, images, fonts and media inline or over https.
    public static let csp = [
        "default-src 'none'",
        "script-src 'unsafe-inline' 'unsafe-eval' https: data: blob:",
        "style-src 'unsafe-inline' https: data:",
        "img-src https: data: blob:",
        "font-src https: data:",
        "media-src https: data: blob:",
        "worker-src blob:",
        "connect-src 'none'",
        "form-action 'none'",
        "frame-src 'none'",
        "base-uri 'none'",
    ].joined(separator: "; ")

    /// The page as the web view gets it: the policy goes first, so it applies before anything of the
    /// page's own. After a doctype, so the page keeps it; the parser moves the tag into the head.
    public static func framed(_ html: String) -> String {
        let meta = "<meta http-equiv=\"Content-Security-Policy\" content=\"\(csp)\">"
        if let r = html.range(of: #"^\x{FEFF}?\s*<!doctype[^>]*>"#, options: [.regularExpression, .caseInsensitive]) {
            return String(html[r]) + meta + String(html[r.upperBound...])
        }
        return meta + html
    }
}
