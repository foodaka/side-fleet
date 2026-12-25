import SidefleetKit
import SwiftUI

/// An agent's answer: real blocks, drawn natively, parsed again only when its text changes.
struct MarkdownView: View {
    var text: String
    var style: Font.TextStyle = .body
    /// Open full HTML documents rendered rather than as code.
    var autoPreviewHTML = true

    var body: some View {
        BlocksView(blocks: MarkdownCache.blocks(text), style: style, autoPreviewHTML: autoPreviewHTML)
            .textSelection(.enabled)
            .tint(SF.ink)
    }
}

/// Parsed answers, so scrolling back over one doesn't parse it again.
@MainActor
private enum MarkdownCache {
    private final class Box { let blocks: [MarkdownBlock]; init(_ b: [MarkdownBlock]) { blocks = b } }
    private static let cache: NSCache<NSString, Box> = {
        let c = NSCache<NSString, Box>()
        c.countLimit = 400
        return c
    }()

    static func blocks(_ text: String) -> [MarkdownBlock] {
        let key = text as NSString
        if let hit = cache.object(forKey: key) { return hit.blocks }
        let parsed = MarkdownParser.parse(text)
        cache.setObject(Box(parsed), forKey: key)
        return parsed
    }
}

private struct BlocksView: View {
    var blocks: [MarkdownBlock]
    var style: Font.TextStyle
    var autoPreviewHTML: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            ForEach(Array(blocks.enumerated()), id: \.offset) { _, block in
                BlockView(block: block, style: style, autoPreviewHTML: autoPreviewHTML)
            }
        }
    }
}

private struct BlockView: View {
    var block: MarkdownBlock
    var style: Font.TextStyle
    var autoPreviewHTML: Bool

    var body: some View {
        switch block {
        case .paragraph(let spans):
            InlineText(spans: spans, style: style)
        case .heading(let level, let spans):
            InlineText(spans: spans, style: level == 1 ? .title2 : level == 2 ? .title3 : .headline, weight: .semibold)
                .padding(.top, 8)
                .accessibilityAddTraits(.isHeader)
        case .code(let language, let code):
            CodeBlock(language: language, code: code, autoPreviewHTML: autoPreviewHTML)
        case .quote(let inner):
            HStack(alignment: .top, spacing: 12) {
                RoundedRectangle(cornerRadius: 1.5).fill(SF.input).frame(width: 3)
                BlocksView(blocks: inner, style: style, autoPreviewHTML: autoPreviewHTML).foregroundStyle(SF.muted)
            }
            .fixedSize(horizontal: false, vertical: true)
        case .list(let ordered, let start, let items):
            VStack(alignment: .leading, spacing: 7) {
                ForEach(Array(items.enumerated()), id: \.offset) { i, item in
                    HStack(alignment: .firstTextBaseline, spacing: 9) {
                        marker(ordered: ordered, number: start + i, item: item)
                        BlocksView(blocks: item.blocks, style: style, autoPreviewHTML: autoPreviewHTML)
                    }
                    .accessibilityElement(children: .combine)
                }
            }
        case .table(let header, let rows):
            TableBlock(header: header, rows: rows)
        case .rule:
            Rectangle().fill(SF.border).frame(height: 1).padding(.vertical, 6)
        }
    }

    @ViewBuilder private func marker(ordered: Bool, number: Int, item: MarkdownListItem) -> some View {
        if let checked = item.checked {
            Image(systemName: checked ? "checkmark.square.fill" : "square").font(.system(style)).foregroundStyle(SF.muted)
                .accessibilityLabel(checked ? "Done" : "Not done")
        } else if ordered {
            Text("\(number).").font(.system(style)).monospacedDigit().foregroundStyle(SF.muted)
        } else {
            Text("•").font(.system(style)).foregroundStyle(SF.muted).accessibilityHidden(true)
        }
    }
}

/// A run of text with its inline styles.
private struct InlineText: View {
    var spans: [InlineSpan]
    var style: Font.TextStyle
    var weight: Font.Weight = .regular

    private var attributed: AttributedString {
        var out = AttributedString()
        for span in spans {
            var piece = AttributedString(span.text)
            let bold = span.style.contains(.bold)
            var font: Font = span.style.contains(.code)
                ? .mono(style == .body ? .subheadline : style, bold ? .semibold : .regular)
                : .system(style, weight: bold ? .semibold : weight)
            if span.style.contains(.italic) { font = font.italic() }
            piece.font = font
            if span.style.contains(.strike) { piece.strikethroughStyle = Text.LineStyle.single }
            if span.style.contains(.code) { piece.backgroundColor = SF.fill }
            if let link = span.link {
                piece.link = link
                piece.underlineStyle = Text.LineStyle.single
            }
            out += piece
        }
        return out
    }

    var body: some View {
        Text(attributed).lineSpacing(style == .body ? 4 : 2).fixedSize(horizontal: false, vertical: true)
    }
}

/// Code with its colours and a way to copy it. Fenced HTML can also be seen rendered.
struct CodeBlock: View {
    var language: String?
    var code: String
    var autoPreviewHTML = true
    @State private var choice: DiffMarkdownMode?
    @State private var height: CGFloat = 320
    @State private var open = false

    private var previewable: Bool { PageHTML.isPreviewableHtml(language: language, code: code) }
    private var mode: DiffMarkdownMode { previewable ? choice ?? (autoPreviewHTML && PageHTML.isHtmlDocument(code) ? .preview : .code) : .code }
    private var title: String { previewable ? PageHTML.title(from: code, fallback: "HTML") : language ?? "" }

    private var highlighted: AttributedString {
        var out = AttributedString()
        let tokens = Highlighter.highlight(lines: code.components(separatedBy: "\n"), language: Highlighter.language(for: language))
        for (i, line) in tokens.enumerated() {
            for token in line {
                var piece = AttributedString(token.text)
                piece.foregroundColor = token.kind.color
                out += piece
            }
            if i < tokens.count - 1 { out += AttributedString("\n") }
        }
        return out
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 4) {
                Text(title).font(.caption.weight(.medium)).foregroundStyle(SF.muted).lineLimit(1)
                Spacer(minLength: 8)
                if previewable {
                    Button(mode == .preview ? "Code" : "Preview") { withAnimation(.easeOut(duration: 0.15)) { choice = mode == .preview ? .code : .preview } }
                        .font(.footnote.weight(.medium))
                        .foregroundStyle(SF.muted)
                        .frame(minHeight: 36)
                        .padding(.horizontal, 6)
                    Button { open = true } label: {
                        Image(systemName: "arrow.up.left.and.arrow.down.right").font(.footnote.weight(.medium)).foregroundStyle(SF.muted).frame(width: 36, height: 36)
                    }
                    .accessibilityLabel("Open full screen")
                }
                CopyButton(text: { code })
            }
            .buttonStyle(.plain)
            .padding(.leading, 14)
            .padding(.trailing, 4)
            Rectangle().fill(SF.border).frame(height: 1)
            if mode == .preview {
                PageWebView(html: code) { height = min(480, max(140, $0)) }.frame(height: height)
            } else {
                ScrollView(.horizontal) {
                    Text(highlighted)
                        .font(.mono(.footnote))
                        .lineSpacing(3)
                        .fixedSize()
                        .padding(.horizontal, 14)
                        .padding(.vertical, 12)
                }
                .scrollIndicators(.hidden)
                .background(SF.code)
            }
        }
        .background(SF.code)
        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(SF.border))
        .fullScreenCover(isPresented: $open) { PageFullScreen(title: title, html: code) }
    }
}

private struct TableBlock: View {
    var header: [[InlineSpan]]
    var rows: [[[InlineSpan]]]

    var body: some View {
        ScrollView(.horizontal) {
            Grid(alignment: .leading, horizontalSpacing: 18, verticalSpacing: 9) {
                GridRow { ForEach(Array(header.enumerated()), id: \.offset) { _, cell in cellText(cell, .semibold) } }
                Rectangle().fill(SF.border).frame(height: 1).gridCellUnsizedAxes(.horizontal)
                ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                    GridRow { ForEach(Array(row.enumerated()), id: \.offset) { _, cell in cellText(cell, .regular) } }
                }
            }
            .padding(14)
        }
        .scrollIndicators(.hidden)
        .card(cornerRadius: 14)
    }

    /// Long cells wrap rather than run off for pages.
    private func cellText(_ spans: [InlineSpan], _ weight: Font.Weight) -> some View {
        InlineText(spans: spans, style: .subheadline, weight: weight).frame(maxWidth: 260, alignment: .leading)
    }
}
