import Foundation

// A markdown file's changes shown as the document: its new text cut into blocks (a heading, a
// paragraph, a list item, a code fence, a table), the blocks a change touched marked, and what was
// removed shown where it was. A port of web/src/lib/sf/diff/preview.ts, cut by lines the same way.

/// `same`: untouched. `add`: every line is new. `change`: edited. `del`: removed text, from the old file.
public enum PreviewMark: String, Sendable, Hashable { case same, add, change, del }

/// How a changed markdown file shows: formatted, or line by line like any other file.
public enum DiffMarkdownMode: String, Sendable, CaseIterable { case preview, code }

public struct PreviewSection: Sendable, Hashable, Identifiable {
    public var mark: PreviewMark
    /// Markdown to render.
    public var text: String
    /// Where it starts in the new file (1-based); for removed text, the line it sat above.
    public var line: Int
    public var id: String { "\(mark.rawValue):\(line)" }

    public init(mark: PreviewMark, text: String, line: Int) {
        self.mark = mark
        self.text = text
        self.line = line
    }
}

public enum MarkdownPreview {
    private static let extensions = [".md", ".markdown", ".mdown", ".mkd"]
    private static let htmlExtensions = [".html", ".htm"]

    public static func isMarkdown(_ path: String) -> Bool {
        let lower = path.lowercased()
        return extensions.contains { lower.hasSuffix($0) }
    }

    public static func isHtml(_ path: String) -> Bool {
        let lower = path.lowercased()
        return htmlExtensions.contains { lower.hasSuffix($0) }
    }

    /// The file's whole new text, when the change carries it: the worker sends it for edited
    /// markdown, and an added file's patch is all of it.
    public static func newText(_ file: DiffFile, hunks: [DiffHunk]?) -> String? {
        guard isMarkdown(file.path), file.status != "deleted" else { return nil }
        if let text = file.text { return text }
        if file.status == "added", let hunks {
            return hunks.flatMap(\.lines).filter { $0.kind != .del }.map(\.text).joined(separator: "\n") + "\n"
        }
        return nil
    }

    /// An HTML file's whole new text, when the change carries it: the worker sends it for edited
    /// HTML, and an added file's patch is all of it.
    public static func htmlText(_ file: DiffFile, hunks: [DiffHunk]?) -> String? {
        guard isHtml(file.path), file.status != "deleted" else { return nil }
        if let text = file.text { return text }
        if file.status == "added", let hunks {
            return hunks.flatMap(\.lines).filter { $0.kind != .del }.map(\.text).joined(separator: "\n") + "\n"
        }
        return nil
    }

    enum Kind { case item, heading, fence, other }

    struct Block: Equatable {
        var from: Int
        /// Last line with something on it.
        var to: Int
        var kind: Kind
    }

    private static func isBlank(_ l: String) -> Bool { l.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    private static func indent(_ l: String) -> Int {
        var n = 0
        for c in l {
            if c == " " { n += 1 } else if c == "\t" { n += 4 } else { break }
        }
        return n
    }

    /// `-`, `*` or `+`, or a number with `.` or `)`, then a space or the end of the line, at the very start.
    private static func isItem(_ l: String) -> Bool {
        let cs = Array(l)
        guard let first = cs.first else { return false }
        var i: Int
        if "-*+".contains(first) {
            i = 1
        } else {
            i = 0
            while i < cs.count, i < 9, cs[i].isASCII, cs[i].isNumber { i += 1 }
            guard i > 0, i < cs.count, cs[i] == "." || cs[i] == ")" else { return false }
            i += 1
        }
        return i == cs.count || cs[i].isWhitespace
    }

    private static func isHeading(_ l: String) -> Bool {
        let cs = Array(l)
        var i = 0
        while i < cs.count, i < 3, cs[i] == " " { i += 1 }
        var hashes = 0
        while i < cs.count, cs[i] == "#" { hashes += 1; i += 1 }
        return (1...6).contains(hashes) && (i == cs.count || cs[i].isWhitespace)
    }

    /// A fence's character and length, when the line opens one (and, with `alone`, has nothing after it).
    private static func fence(_ l: String, alone: Bool = false) -> (ch: Character, len: Int)? {
        let rest = l.drop { $0.isWhitespace }
        guard let ch = rest.first, ch == "`" || ch == "~" else { return nil }
        let len = rest.prefix { $0 == ch }.count
        guard len >= 3 else { return nil }
        if alone, !rest.dropFirst(len).allSatisfy(\.isWhitespace) { return nil }
        return (ch, len)
    }

    /// YAML front matter: its closing line, or 0 when there is none.
    private static func frontMatter(_ lines: [String]) -> Int {
        guard let first = lines.first, String(first.reversed().drop { $0.isWhitespace }.reversed()) == "---" else { return 0 }
        for i in 1..<max(lines.count, 1) {
            let l = lines[i]
            if (l.hasPrefix("---") || l.hasPrefix("...")), l.dropFirst(3).allSatisfy(\.isWhitespace) { return i + 1 }
        }
        return 0
    }

    /// The blocks of a document, by line. Lines between blocks are blank.
    static func blocks(_ lines: [String]) -> [Block] {
        var out: [Block] = []
        let fm = frontMatter(lines)
        if fm > 0 { out.append(Block(from: 1, to: fm, kind: .other)) }
        var cur: Int? = nil
        var gap = false
        var open: (ch: Character, len: Int)? = nil
        for i in fm..<lines.count {
            let l = lines[i], n = i + 1
            if let f = open, let c = cur {
                out[c].to = n
                if let close = fence(l, alone: true), close.ch == f.ch, close.len >= f.len { open = nil }
                continue
            }
            if isBlank(l) { gap = true; continue }
            let item = isItem(l), heading = isHeading(l), opens = fence(l)
            let kind = cur.map { out[$0].kind }
            // Inside a list item: a nested list, or a later paragraph or code indented under it.
            let inItem = kind == .item && indent(l) >= 2
            let goesOn = cur != nil && kind != .heading && kind != .fence && !gap && !item && !heading && opens == nil
            if let c = cur, goesOn || inItem {
                out[c].to = n
            } else {
                out.append(Block(from: n, to: n, kind: opens != nil ? .fence : item ? .item : heading ? .heading : .other))
                cur = out.count - 1
            }
            if let o = opens { open = o }
            gap = false
        }
        return out
    }

    private static func trimNewlines(_ s: String, leading: Bool) -> String {
        var s = Substring(s)
        if leading { while s.first == "\n" { s = s.dropFirst() } }
        while s.last == "\n" { s = s.dropLast() }
        return String(s)
    }

    /// The document in sections, given the new text and the change's hunks. Pass no hunks for a
    /// file that is new as a whole: nothing in it needs marking.
    public static func sections(_ text: String, hunks: [DiffHunk]) -> [PreviewSection] {
        let src = text.replacingOccurrences(of: "\r\n", with: "\n").replacingOccurrences(of: "\r", with: "\n")
        let body = src.hasSuffix("\n") ? String(src.dropLast()) : src
        let lines = body.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
        let bs = blocks(lines)
        let fm = frontMatter(lines)

        // Added lines, and where each run of removed lines sat in the new file.
        var added = Set<Int>()
        var removed: [Int: [String]] = [:]
        var removedOrder: [Int] = []
        for h in hunks {
            var next = max(h.newStart, 1)
            var i = 0
            while i < h.lines.count {
                let l = h.lines[i]
                if l.kind != .del {
                    if l.kind == .add, let n = l.new { added.insert(n) }
                    if let n = l.new { next = n + 1 }
                    i += 1
                    continue
                }
                var run: [String] = []
                while i < h.lines.count, h.lines[i].kind == .del { run.append(h.lines[i].text); i += 1 }
                let at = h.lines[i...].first { $0.new != nil }?.new ?? next
                if removed[at] == nil { removedOrder.append(at) }
                removed[at, default: []] += run
            }
        }

        let marks: [PreviewMark] = bs.map { b in
            var some = false, all = true
            for n in b.from...b.to where !isBlank(n - 1 < lines.count ? lines[n - 1] : "") {
                if added.contains(n) { some = true } else { all = false }
            }
            let cut = removed.keys.contains { $0 > b.from && $0 <= b.to }
            return some && all && !cut ? .add : some || cut ? .change : .same
        }

        // Removed text goes above the block it sat in or before.
        var before: [Int: [String]] = [:]
        for at in removedOrder {
            let k = bs.firstIndex { at <= $0.to } ?? bs.count
            before[k, default: []] += removed[at] ?? []
        }

        func slice(_ from: Int, _ to: Int) -> String {
            var part = Array(lines[(from - 1)..<max(from - 1, min(to, lines.count))])
            // Front matter reads as what it is rather than as a rule and a heading.
            if from == 1, fm > 0 {
                part.replaceSubrange(0..<min(fm, part.count), with: ["```yaml"] + lines[1..<(fm - 1)] + ["```"])
            }
            return trimNewlines(part.joined(separator: "\n"), leading: false)
        }
        var out: [PreviewSection] = []
        func del(_ k: Int) {
            guard let run = before[k] else { return }
            out.append(PreviewSection(mark: .del, text: trimNewlines(run.joined(separator: "\n"), leading: true), line: k < bs.count ? bs[k].from : lines.count + 1))
        }
        var k = 0
        while k < bs.count {
            del(k)
            var end = k
            while end + 1 < bs.count, marks[end + 1] == marks[k], before[end + 1] == nil { end += 1 }
            let from = k == 0 ? 1 : bs[k].from
            let to = end + 1 < bs.count ? bs[end + 1].from - 1 : lines.count
            out.append(PreviewSection(mark: marks[k], text: slice(from, to), line: bs[k].from))
            k = end + 1
        }
        del(bs.count)
        return out.filter { !isBlank($0.text) }
    }
}
