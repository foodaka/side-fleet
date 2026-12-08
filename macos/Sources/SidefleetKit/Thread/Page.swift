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
    public var size: String { PageHTML.size(bytes: bytes) }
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

    /// "6 KB", "1.1 MB".
    public static func size(bytes: Int) -> String {
        bytes < 1024 * 1024 ? "\(max(1, Int((Double(bytes) / 1024).rounded()))) KB" : String(format: "%.1f MB", Double(bytes) / 1024 / 1024)
    }

    /// The page as the web view gets it: the policy goes first, so it applies before anything of the
    /// page's own. After a doctype, so the page keeps it; the parser moves the tag into the head.
    public static func framed(_ html: String) -> String {
        let meta = "<meta http-equiv=\"Content-Security-Policy\" content=\"\(csp)\">"
        if let r = html.range(of: #"^\x{FEFF}?\s*<!doctype[^>]*>"#, options: [.regularExpression, .caseInsensitive]) {
            return String(html[r]) + meta + String(html[r.upperBound...])
        }
        return meta + html
    }

    /// Whether a fenced code block's language tag is HTML (`html` or `htm`).
    public static func isHtmlLang(_ lang: String?) -> Bool {
        let first = (lang ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .split(whereSeparator: \.isWhitespace)
            .first?
            .lowercased() ?? ""
        return first == "html" || first == "htm"
    }

    /// Whether a fenced code block can be rendered as an HTML preview.
    public static func isPreviewableHtml(language: String?, code: String) -> Bool {
        isHtmlLang(language) && code.range(of: #"<[a-zA-Z!/]"#, options: .regularExpression) != nil
    }

    /// Whether an HTML block looks like a full page (a prototype, mockup, report) rather than a small snippet.
    public static func isHtmlDocument(_ code: String) -> Bool {
        code.range(of: #"^\x{FEFF}?\s*(?:<!doctype\s+html\b|<html[\s>])"#, options: [.regularExpression, .caseInsensitive]) != nil
            || code.range(of: #"<body[\s>]"#, options: [.regularExpression, .caseInsensitive]) != nil
    }

    private static let maxTitle = 120

    /// The page's `<title>` text when it has one, otherwise `fallback`.
    public static func title(from html: String, fallback: String = "HTML preview") -> String {
        guard let re = try? NSRegularExpression(pattern: #"<title\b[^>]*>([\s\S]*?)</title>"#, options: .caseInsensitive),
              let match = re.firstMatch(in: html, range: NSRange(html.startIndex..., in: html)),
              let range = Range(match.range(at: 1), in: html)
        else { return fallback }
        var clean = String(html[range])
        clean = clean.replacingOccurrences(of: #"<[^>]*>"#, with: "", options: .regularExpression)
        for (pattern, repl) in [
            ("&amp;", "&"), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#0*39;|&apos;", "'"),
        ] {
            clean = clean.replacingOccurrences(of: pattern, with: repl, options: [.regularExpression, .caseInsensitive])
        }
        clean = clean.replacingOccurrences(of: #"\s+"#, with: " ", options: .regularExpression)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty else { return fallback }
        return String(clean.prefix(maxTitle))
    }
}
