import SidefleetKit
import SwiftUI

/// Reviewing what a thread changed, a file at a time under your thumb: every file in one scroll, its name
/// stuck to the top while you read it, and a tick when you're done with it.
struct ReviewScreen: View {
    @Bindable var controller: ThreadController
    var request: ReviewRequest
    @Environment(Stores.self) private var stores
    @Environment(\.dismiss) private var dismiss
    @State private var scope = "all"
    @State private var listing = false
    @State private var target: String?
    @AppStorage("sf.diff.wrap") private var wrap = true
    @AppStorage("sf.diff.size") private var size = 12.0
    @GestureState private var pinch = 1.0

    private struct Scope: Identifiable {
        var id: String
        var label: String
        var hint: String?
        var set: DiffSet
    }

    private var scopes: [Scope] {
        guard let all = controller.thread.changes else { return [] }
        let changed = controller.thread.turns.enumerated().filter { $0.element.turnDiff != nil }
        var out = [Scope(id: "all", label: "All changes", set: all)]
        // One message changed everything: "all" says it already.
        if changed.count >= 2 {
            out += changed.map { i, t in Scope(id: t.id, label: i == 0 ? "First message" : "Message \(i + 1)", hint: String(t.run.task.prefix(60)), set: t.turnDiff!) }
        }
        return out
    }

    private var current: Scope? { scopes.first { $0.id == scope } ?? scopes.first }
    private var scopeID: String { current?.id ?? "all" }
    /// In tree order, so the list and the diffs read the same way down.
    private var files: [DiffFile] { FileTree.files(FileTree.rows(current?.set.files ?? [])) }
    private var codeSize: CGFloat { min(22, max(8, size * pinch)) }

    var body: some View {
        let files = files
        NavigationStack {
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0, pinnedViews: .sectionHeaders) {
                        ForEach(files) { f in
                            Section {
                                if controller.reviewState.isOpen(scopeID, f.path) {
                                    FileDiff(file: f, wrap: wrap, size: codeSize)
                                }
                                Color.clear.frame(height: 14)
                            } header: {
                                header(f).id(f.path)
                            }
                        }
                        if let set = current?.set { footer(set) }
                    }
                }
                .simultaneousGesture(
                    MagnifyGesture()
                        .updating($pinch) { v, s, _ in s = v.magnification }
                        .onEnded { size = min(22, max(8, size * $0.magnification)) }
                )
                .onChange(of: target) { _, path in
                    guard let path else { return }
                    target = nil
                    withAnimation(.snappy) { proxy.scrollTo(path, anchor: .top) }
                }
            }
            .background(SF.background.ignoresSafeArea())
            .safeAreaInset(edge: .bottom) { progress(files) }
            .navigationTitle(current?.label ?? "Changes")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { toolbar }
        }
        .tint(SF.ink)
        .sheet(isPresented: $listing) {
            FileListSheet(rows: FileTree.rows(current?.set.files ?? []), isViewed: { controller.reviewState.isViewed(scopeID, $0) }) { path in
                controller.reviewState.reveal(scopeID, path)
                target = path
            }
        }
        .onAppear {
            scope = scopes.contains { $0.id == request.scope } ? request.scope : "all"
            if stores.prefs.diffCollapsed { controller.reviewState.foldOnce(scopeID, files.map(\.path), except: request.focus) }
            if let focus = request.focus {
                controller.reviewState.reveal(scopeID, focus)
                // Once the lazy stack has something to scroll through.
                Task {
                    try? await Task.sleep(for: .milliseconds(120))
                    target = focus
                }
            }
        }
    }

    @ToolbarContentBuilder private var toolbar: some ToolbarContent {
        ToolbarItem(placement: .cancellationAction) { Button("Close", systemImage: "xmark") { dismiss() }.accessibilityIdentifier("close-review") }
        if scopes.count > 1 {
            ToolbarTitleMenu {
                Picker("Which changes", selection: $scope) {
                    ForEach(scopes) { s in
                        Text("\(s.label), \(Format.plural(s.set.fileCount, "file"))").tag(s.id)
                    }
                }
            }
        }
        ToolbarItemGroup(placement: .topBarTrailing) {
            Button("Files", systemImage: "list.bullet") { listing = true }.accessibilityIdentifier("files")
            Menu {
                Toggle("Wrap long lines", systemImage: "text.append", isOn: $wrap)
                Toggle("Hide whitespace changes", systemImage: "space", isOn: Binding(get: { stores.prefs.diffHideWhitespace }, set: { stores.prefs.set(\.diffHideWhitespace, $0) }))
                ControlGroup {
                    Button("Smaller", systemImage: "textformat.size.smaller") { size = max(8, size - 1) }
                    Button("Larger", systemImage: "textformat.size.larger") { size = min(22, size + 1) }
                }
                let paths = files.map(\.path)
                let closed = controller.reviewState.allClosed(scopeID, paths)
                Button(closed ? "Open all files" : "Fold all files", systemImage: closed ? "rectangle.expand.vertical" : "rectangle.compress.vertical") {
                    withAnimation(.snappy) { controller.reviewState.toggleAll(scopeID, paths) }
                }
            } label: {
                Image(systemName: "textformat.size")
            }
            .accessibilityLabel("How changes are shown")
        }
    }

    private func header(_ f: DiffFile) -> some View {
        let open = controller.reviewState.isOpen(scopeID, f.path), viewed = controller.reviewState.isViewed(scopeID, f.path)
        return HStack(spacing: 0) {
            Button { withAnimation(.snappy(duration: 0.22)) { controller.reviewState.setOpen(scopeID, f.path, !open) } } label: {
                HStack(spacing: 9) {
                    Image(systemName: "chevron.right").font(.caption2.weight(.bold)).foregroundStyle(SF.faint).rotationEffect(.degrees(open ? 90 : 0))
                    FileRow(file: f)
                }
                .padding(.leading, SF.margin)
                .frame(maxHeight: .infinity)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(open ? "Open" : "Folded")
            Button { mark(f, !viewed) } label: {
                Image(systemName: viewed ? "checkmark.circle.fill" : "circle")
                    .font(.title3)
                    .foregroundStyle(viewed ? SF.ok : SF.faint)
                    .contentTransition(.symbolEffect(.replace))
                    .frame(width: 52, height: 46)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(viewed ? "Viewed" : "Mark as viewed")
            .accessibilityIdentifier("viewed")
        }
        .frame(height: 46)
        .background(SF.background)
        .overlay(alignment: .top) { Rectangle().fill(SF.border).frame(height: 1) }
        .overlay(alignment: .bottom) { Rectangle().fill(SF.border).frame(height: open ? 1 : 0) }
        .contextMenu {
            Button("Copy path", systemImage: "doc.on.doc") { Clipboard.copy(f.path) }
            if !controller.theirs {
                Button("Ask about this file", systemImage: "bubble.left") {
                    dismiss()
                    controller.ask("About `\(f.path)`: ")
                }
            }
        }
    }

    /// Done with it: it folds, and the next one you haven't read comes up.
    private func mark(_ f: DiffFile, _ on: Bool) {
        Haptics.select()
        withAnimation(.snappy(duration: 0.25)) { controller.reviewState.setViewed(scopeID, f.path, on) }
        guard on else { return }
        let files = files
        let at = files.firstIndex { $0.path == f.path } ?? 0
        if let next = files[(at + 1)...].first(where: { !controller.reviewState.isViewed(scopeID, $0.path) }) { target = next.path } else if files.allSatisfy({ controller.reviewState.isViewed(scopeID, $0.path) }) { Haptics.success() }
    }

    private func progress(_ files: [DiffFile]) -> some View {
        let n = controller.reviewState.viewedCount(scopeID, files.map(\.path))
        return HStack(spacing: 12) {
            if let set = current?.set { DiffStatView(add: set.additions, del: set.deletions) }
            Spacer(minLength: 0)
            Text(n == files.count && n > 0 ? "All viewed" : "\(n) of \(files.count) viewed").font(.footnote.weight(.medium)).monospacedDigit().foregroundStyle(SF.ink).contentTransition(.numericText())
            ZStack {
                Circle().stroke(SF.ink.opacity(0.12), lineWidth: 3)
                Circle().trim(from: 0, to: files.isEmpty ? 0 : CGFloat(n) / CGFloat(files.count)).stroke(SF.ok, style: StrokeStyle(lineWidth: 3, lineCap: .round)).rotationEffect(.degrees(-90))
            }
            .frame(width: 18, height: 18)
            .accessibilityHidden(true)
        }
        .padding(.horizontal, 18)
        .frame(height: 46)
        .floating(in: Capsule())
        .padding(.horizontal, SF.margin)
        .padding(.bottom, 6)
        .animation(.snappy, value: n)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("review-progress")
    }

    @ViewBuilder private func footer(_ set: DiffSet) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            if set.fileCount > set.files.count { Text("\(Format.plural(set.fileCount - set.files.count, "more changed file")) not listed. See the branch for the full change.") }
            if let upstream = set.caughtUpUpstream, let commits = set.caughtUpCommits { Text("Also caught up with \(upstream) (\(Format.plural(commits, "commit"))), not counted above.") }
        }
        .font(.footnote)
        .foregroundStyle(SF.muted)
        .padding(SF.margin)
        .padding(.bottom, 40)
    }
}

/// One file's changes: its lines, or the document or page itself when it is one.
private struct FileDiff: View {
    var file: DiffFile
    var wrap: Bool
    var size: CGFloat
    @Environment(Stores.self) private var stores
    /// You asked to see a large diff anyway.
    @State private var forced = false
    @State private var height: CGFloat = 320
    @State private var full = false

    private var prefs: PrefsStore { stores.prefs }

    var body: some View {
        let parsed = DiffCache.shared.entry(file, hideWhitespace: prefs.diffHideWhitespace)
        VStack(alignment: .leading, spacing: 0) {
            if let sections = parsed.sections {
                modes(prefs.diffMarkdown, "Document") { prefs.set(\.diffMarkdown, $0) }
                if prefs.diffMarkdown == .preview { document(sections) } else { lines(parsed) }
            } else if let html = parsed.html {
                modes(prefs.diffHtml, "Page") { prefs.set(\.diffHtml, $0) }
                if prefs.diffHtml == .preview {
                    PageWebView(html: html) { height = min(560, max(160, $0)) }
                        .frame(height: height).allowsHitTesting(false).contentShape(Rectangle()).onTapGesture { full = true }
                        .fullScreenCover(isPresented: $full) { PageFullScreen(title: PageHTML.title(from: html, fallback: Format.splitPath(file.path).name), html: html) }
                } else {
                    lines(parsed)
                }
            } else {
                lines(parsed)
            }
        }
        .background(SF.card)
    }

    private func modes(_ mode: DiffMarkdownMode, _ name: String, _ set: @escaping (DiffMarkdownMode) -> Void) -> some View {
        Picker("Show as", selection: Binding(get: { mode }, set: set)) {
            Text(name).tag(DiffMarkdownMode.preview)
            Text("Changes").tag(DiffMarkdownMode.code)
        }
        .pickerStyle(.segmented)
        .padding(12)
    }

    @ViewBuilder private func lines(_ parsed: DiffCache.Entry) -> some View {
        if file.patch?.isEmpty ?? true {
            notice(file.noPatchReason)
        } else if file.isLarge, !forced {
            notice("This one changes \((file.additions + file.deletions).formatted()) lines.", action: "Show it") { forced = true }
        } else if !DiffParser.changes(parsed.hunks) {
            notice("Only whitespace changed in this file.", action: "Show whitespace") { prefs.set(\.diffHideWhitespace, false) }
        } else if wrap {
            HunkLines(parsed: parsed, wrap: true, size: size)
        } else {
            ScrollView(.horizontal) { HunkLines(parsed: parsed, wrap: false, size: size) }.scrollIndicators(.hidden)
        }
    }

    private func notice(_ text: String, action: String? = nil, run: @escaping () -> Void = {}) -> some View {
        VStack(spacing: 10) {
            Text(text).font(.subheadline).foregroundStyle(SF.muted).multilineTextAlignment(.center)
            if let action { Button(action, action: run).buttonStyle(SecondaryButtonStyle(compact: true)) }
        }
        .frame(maxWidth: .infinity)
        .padding(24)
    }

    /// The whole document, with what changed marked where it is.
    private func document(_ sections: [PreviewSection]) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            ForEach(sections) { s in
                let removed = s.mark == .del
                MarkdownView(text: s.text, autoPreviewHTML: false)
                    .opacity(removed ? 0.65 : 1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.vertical, s.mark == .same ? 0 : 8)
                    .padding(.horizontal, 12)
                    .background(s.mark == .add ? SF.diffAddLine : removed ? SF.diffDelLine : .clear, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                    .overlay(alignment: .leading) { if s.mark != .same { Capsule().fill(removed ? SF.diffDel : SF.diffAdd).frame(width: 3) } }
                    .accessibilityElement(children: .combine)
                    .accessibilityLabel(s.mark == .add ? "Added: \(s.text)" : removed ? "Removed: \(s.text)" : s.mark == .change ? "Changed: \(s.text)" : s.text)
            }
        }
        .padding(.horizontal, 6)
        .padding(.vertical, 14)
    }
}

private struct HunkLines: View {
    var parsed: DiffCache.Entry
    var wrap: Bool
    var size: CGFloat

    /// Wide enough for the longest number in the file.
    private var gutter: CGFloat {
        let last = parsed.hunks.last?.lines.last.map { max($0.old ?? 0, $0.new ?? 0) } ?? 0
        return CGFloat(max(2, String(last).count)) * size * 0.56 + 10
    }

    var body: some View {
        // Rows are lazy, so a long diff only draws what's on screen.
        LazyVStack(alignment: .leading, spacing: 0) {
            ForEach(Array(parsed.hunks.enumerated()), id: \.element.id) { i, hunk in
                if hunk.hasHeader {
                    Text([hunk.gap > 0 ? Format.plural(hunk.gap, "unchanged line") : nil, hunk.section.isEmpty ? nil : hunk.section].compactMap { $0 }.joined(separator: "  "))
                        .font(.system(size: size * 0.9, design: .monospaced))
                        .foregroundStyle(SF.muted)
                        .lineLimit(1)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 6)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(SF.diffHunk)
                }
                ForEach(Array(hunk.lines.enumerated()), id: \.element.id) { j, line in
                    LineRow(line: line, tokens: parsed.tokens[i][j], wrap: wrap, size: size, gutter: gutter)
                }
            }
        }
    }
}

private struct LineRow: View {
    var line: DiffLine
    var tokens: [Token]
    var wrap: Bool
    var size: CGFloat
    var gutter: CGFloat

    private var tint: Color { line.kind == .add ? SF.diffAddLine : line.kind == .del ? SF.diffDelLine : .clear }
    private var numberTint: Color { line.kind == .add ? SF.diffAddNum : line.kind == .del ? SF.diffDelNum : .clear }
    private var ink: Color { line.kind == .add ? SF.diffAddInk : line.kind == .del ? SF.diffDelInk : SF.faint }

    var body: some View {
        HStack(alignment: .top, spacing: 0) {
            // One column of numbers, not two: the side the line is on.
            Text((line.new ?? line.old).map(String.init) ?? "")
                .font(.system(size: size * 0.84, design: .monospaced))
                .foregroundStyle(ink.opacity(0.8))
                .frame(width: gutter, alignment: .trailing)
                .padding(.trailing, 5)
                .padding(.vertical, 2.5)
                .frame(maxHeight: .infinity, alignment: .top)
                .background(numberTint)
            Text(line.kind == .add ? "+" : line.kind == .del ? "−" : " ").foregroundStyle(ink).frame(width: size * 1.25).padding(.vertical, 1.5)
            Text(styled).fixedSize(horizontal: !wrap, vertical: true).padding(.vertical, 1.5).padding(.trailing, 10)
            if wrap { Spacer(minLength: 0) }
        }
        .font(.system(size: size, design: .monospaced))
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(tint)
        .contextMenu { Button("Copy line", systemImage: "doc.on.doc") { Clipboard.copy(line.text) } }
        .accessibilityElement()
        .accessibilityLabel("\(line.kind == .add ? "Added" : line.kind == .del ? "Removed" : "") line \(line.new ?? line.old ?? 0): \(line.text)")
    }

    /// The line with its syntax colours, and the words that changed marked.
    private var styled: AttributedString {
        var out = AttributedString()
        var at = 0
        let word = line.kind == .add ? SF.diffAddWord : SF.diffDelWord
        let edges = line.marks.flatMap { [$0.lowerBound, $0.upperBound] }
        for token in tokens {
            // Split the token wherever a mark starts or ends.
            var rest = Substring(token.text)
            while !rest.isEmpty {
                let marked = line.marks.contains { $0.contains(at) }
                let take = min(rest.count, (edges.filter { $0 > at }.min() ?? .max) - at)
                var piece = AttributedString(String(rest.prefix(take)))
                piece.foregroundColor = token.kind.color
                if marked { piece.backgroundColor = word }
                out += piece
                rest = rest.dropFirst(take)
                at += take
            }
        }
        return out
    }
}

/// Parsed and coloured diffs, so scrolling back over a file doesn't work it out again.
@MainActor
private final class DiffCache {
    static let shared = DiffCache()

    final class Entry {
        let hunks: [DiffHunk]
        /// Each line's syntax tokens, by hunk and then by line.
        let tokens: [[[Token]]]
        /// A markdown file as the document, or an HTML one as the page.
        let sections: [PreviewSection]?
        let html: String?

        init(_ file: DiffFile, hideWhitespace: Bool) {
            hunks = DiffParser.parse(file.patch ?? "", hideWhitespace: hideWhitespace)
            let coloured = Highlighter.highlight(hunks: hunks, language: Highlighter.language(for: file.path))
            // One list of tokens per line, whatever the highlighter made of it.
            tokens = hunks.enumerated().map { i, h in
                h.lines.enumerated().map { j, l in i < coloured.count && j < coloured[i].count ? coloured[i][j] : [Token(text: l.text, kind: .plain)] }
            }
            let gone = file.status == "deleted"
            sections = !gone && MarkdownPreview.isMarkdown(file.path) ? MarkdownPreview.newText(file, hunks: hunks).map { [hunks] in MarkdownPreview.sections($0, hunks: hunks) } : nil
            html = !gone && MarkdownPreview.isHtml(file.path) ? MarkdownPreview.htmlText(file, hunks: hunks) : nil
        }
    }

    private struct Key: Hashable { var file: DiffFile; var hide: Bool }
    private var entries: [Key: Entry] = [:]

    func entry(_ file: DiffFile, hideWhitespace: Bool) -> Entry {
        let key = Key(file: file, hide: hideWhitespace)
        if let hit = entries[key] { return hit }
        if entries.count > 120 { entries = [:] }
        let made = Entry(file, hideWhitespace: hideWhitespace)
        entries[key] = made
        return made
    }
}

/// The files as a tree, with a search: the quick way to the one you want.
private struct FileListSheet: View {
    var rows: [FileTreeRow]
    var isViewed: (String) -> Bool
    var onPick: (String) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var query = ""

    var body: some View {
        NavigationStack {
            List(FileTree.filter(rows, query: query)) { row in
                switch row {
                case .dir(let name, let depth, _):
                    Label(name, systemImage: "folder").font(.mono(.footnote)).foregroundStyle(SF.muted).padding(.leading, CGFloat(depth) * 14).listRowSeparator(.hidden)
                case .file(let f, let depth):
                    Button {
                        onPick(f.path)
                        dismiss()
                    } label: {
                        HStack(spacing: 9) {
                            FileStatusIcon(status: f.status)
                            Text(Format.splitPath(f.path).name).font(.mono(.subheadline)).foregroundStyle(isViewed(f.path) ? SF.muted : SF.ink).lineLimit(1).truncationMode(.middle)
                            Spacer(minLength: 6)
                            if isViewed(f.path) { Image(systemName: "checkmark").font(.footnote).foregroundStyle(SF.ok).accessibilityLabel("Viewed") }
                            DiffStatView(add: f.additions, del: f.deletions, style: .caption)
                        }
                        .contentShape(Rectangle())
                    }
                    .padding(.leading, CGFloat(depth) * 14)
                    .listRowSeparator(.hidden)
                }
            }
            .listStyle(.plain)
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Filter files")
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .navigationTitle("Files")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
    }
}
