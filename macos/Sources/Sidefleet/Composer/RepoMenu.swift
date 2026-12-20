import SidefleetKit
import SwiftUI

/// The repo menu: a search box over every repo on your machines, with the ones you used last and the
/// ones you pinned on top. A port of web/src/lib/sf/ui/RepoMenu.svelte, used by the composer and the
/// new-benchmark sheet.
struct RepoMenuPill: View {
    @Environment(Stores.self) private var stores
    var value: String
    /// Every repo the menu offers.
    var repos: [String]
    /// Why a repo can't be chosen now ("offline"), nil when it can.
    var unavailable: (String) -> String? = { _ in nil }
    var maxLabelWidth: CGFloat = 220
    var onPick: (String) -> Void
    /// Offer "New project" at the bottom.
    var onNewProject: (() -> Void)?
    /// Offer "Pin repos…" (the bulk picker) at the bottom.
    var onManage: (() -> Void)?
    @State private var open = false

    var body: some View {
        Button {
            open.toggle()
        } label: {
            HStack(spacing: 5) {
                HStack(spacing: 6) {
                    if !value.isEmpty { ProjectIconView(repo: value, icon: stores.fleet.projects.icon(value), size: 14) }
                    Text(value.isEmpty ? "Choose a repo" : Format.repoLabel(value)).font(SF.mono(12.5)).lineLimit(1).truncationMode(.middle)
                }
                .frame(maxWidth: maxLabelWidth, alignment: .leading)
                .fixedSize(horizontal: true, vertical: false)
                Image(systemName: "chevron.down")
                    .font(.system(size: 8.5, weight: .semibold))
                    .opacity(0.5)
            }
            .padding(.horizontal, 10)
            .frame(height: 32)
            .hoverBackground(active: open, cornerRadius: 16)
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Repo: \(value.isEmpty ? "none chosen" : Format.repoLabel(value))")
        .onChange(of: stores.repoMenuPreview) { _, on in
            if onManage != nil { open = on }
        }
        .popover(isPresented: $open, arrowEdge: .bottom) {
            RepoMenuList(
                value: value, repos: repos, unavailable: unavailable,
                onPick: { r in
                    open = false
                    onPick(r)
                },
                onNewProject: onNewProject.map { f in { open = false; f() } },
                onManage: onManage.map { f in { open = false; f() } }
            )
        }
    }
}

private struct RepoMenuList: View {
    @Environment(Stores.self) private var stores
    var value: String
    var repos: [String]
    var unavailable: (String) -> String?
    var onPick: (String) -> Void
    var onNewProject: (() -> Void)?
    var onManage: (() -> Void)?

    @State private var query = ""
    @State private var act = 0
    /// Sections use the pins as they were when the menu opened, so pinning a repo marks it in place
    /// instead of moving it out from under the pointer.
    @State private var pinnedAtOpen: Set<String> = []
    @State private var recentAtOpen: [String] = []
    @FocusState private var searching: Bool

    /// A machine's folder name for a repo, which you may know it by.
    private var folders: [String: [String]] {
        var out: [String: [String]] = [:]
        for w in stores.fleet.workers {
            for r in w.capabilities.repos { out[r.key, default: []].append(r.name) }
        }
        return out
    }

    private var rows: [RepoSearch.Row] {
        RepoSearch.rows(repos: repos, pinned: pinnedAtOpen, recent: recentAtOpen, query: query, current: value, folders: folders)
    }

    private func move(_ by: Int, in rows: [RepoSearch.Row]) {
        guard !rows.isEmpty else { return }
        act = (min(act, rows.count - 1) + by + rows.count) % rows.count
    }

    private func pick(_ r: String) {
        if unavailable(r) == nil { onPick(r) }
    }

    /// The name with the owner dimmed and what you searched for marked.
    private func label(_ name: String, _ terms: [String]) -> AttributedString {
        var out = AttributedString()
        let owner = name.lastIndex(of: "/").map { name.distance(from: name.startIndex, to: $0) + 1 } ?? 0
        var at = 0
        for part in RepoSearch.parts(name, terms: terms) {
            // Split the run where the owner ends, so the owner part can be dimmed.
            let cut = max(0, min(part.text.count, owner - at))
            for (text, dim) in [(String(part.text.prefix(cut)), true), (String(part.text.dropFirst(cut)), false)] where !text.isEmpty {
                var piece = AttributedString(text)
                if dim { piece.foregroundColor = SF.muted }
                if part.marked { piece.backgroundColor = SF.queueSoft }
                out += piece
            }
            at += part.text.count
        }
        return out
    }

    var body: some View {
        let rows = rows, terms = RepoSearch.terms(query)
        let hidden = RepoSearch.hiddenCount(repos: repos, shown: rows, query: query)
        VStack(spacing: 0) {
            HStack(spacing: 7) {
                Image(systemName: "magnifyingglass").font(.system(size: 12)).foregroundStyle(SF.muted)
                TextField(repos.count > 1 ? "Search \(repos.count) repos" : "Search repos", text: $query)
                    .textFieldStyle(.plain)
                    .font(SF.font(13))
                    .focused($searching)
                    .accessibilityLabel("Search repos")
                    .onChange(of: query) { _, q in
                        act = q.isEmpty ? max(0, self.rows.firstIndex { $0.repo == value } ?? 0) : 0
                    }
                    .onKeyPress(.downArrow) {
                        move(1, in: rows)
                        return .handled
                    }
                    .onKeyPress(.upArrow) {
                        move(-1, in: rows)
                        return .handled
                    }
                    .onSubmit {
                        if act < rows.count { pick(rows[act].repo) }
                    }
            }
            .padding(.horizontal, 12)
            .frame(height: 38)
            Divider()
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 1) {
                        ForEach(Array(rows.enumerated()), id: \.element.repo) { i, row in
                            if let heading = row.section.heading, i == 0 || rows[i - 1].section != row.section {
                                if i > 0 { Divider().padding(.vertical, 3) }
                                Text(heading).font(SF.font(11, .medium)).foregroundStyle(SF.muted)
                                    .padding(.horizontal, 8).padding(.top, 4).padding(.bottom, 2)
                            }
                            rowView(row, index: i, terms: terms).id(row.repo)
                        }
                        if rows.isEmpty {
                            Text(repos.isEmpty ? "No repos on your online machines yet." : "No repo matches “\(query.trimmingCharacters(in: .whitespaces))”.")
                                .font(SF.font(13)).foregroundStyle(SF.muted)
                                .frame(maxWidth: .infinity).padding(.vertical, 20)
                        }
                        if hidden > 0 {
                            Divider().padding(.vertical, 3)
                            Text("Type to search \(hidden) more \(hidden == 1 ? "repo" : "repos")")
                                .font(SF.font(12)).foregroundStyle(SF.muted)
                                .padding(.horizontal, 8).padding(.vertical, 3)
                        }
                    }
                    .padding(5)
                }
                .frame(maxHeight: 320)
                .fixedSize(horizontal: false, vertical: true)
                .onChange(of: act) { _, i in
                    if i < rows.count { proxy.scrollTo(rows[i].repo) }
                }
            }
            if onNewProject != nil || onManage != nil {
                Divider()
                HStack(spacing: 2) {
                    if let onNewProject {
                        Button(action: onNewProject) { Label("New project", systemImage: "folder.badge.plus") }
                            .buttonStyle(QuietButtonStyle())
                    }
                    if let onManage {
                        Button(action: onManage) { Label("Pin repos…", systemImage: "pin") }
                            .buttonStyle(QuietButtonStyle())
                    }
                    Spacer()
                }
                .font(SF.font(12))
                .foregroundStyle(SF.muted)
                .padding(.horizontal, 4)
                .padding(.vertical, 3)
                .background(SF.hover.opacity(0.4))
            }
        }
        .frame(width: 340)
        .onAppear {
            pinnedAtOpen = stores.fleet.added ?? []
            recentAtOpen = stores.fleet.taskRepos
            act = max(0, self.rows.firstIndex { $0.repo == value } ?? 0)
            searching = true
        }
    }

    private func rowView(_ row: RepoSearch.Row, index i: Int, terms: [String]) -> some View {
        let why = unavailable(row.repo)
        let pinned = stores.fleet.added?.contains(row.repo) ?? false
        return HStack(spacing: 8) {
            ProjectIconView(repo: row.repo, icon: stores.fleet.projects.icon(row.repo), size: 14)
            Text(label(Format.repoLabel(row.repo), terms)).font(SF.mono(12.5)).lineLimit(1).truncationMode(.middle)
            Spacer(minLength: 4)
            if let why { Text(why).font(SF.font(12)).foregroundStyle(SF.muted) }
            Button {
                Task { await stores.fleet.togglePinned(row.repo) }
            } label: {
                Image(systemName: pinned ? "pin.fill" : "pin")
                    .font(.system(size: 11))
                    .foregroundStyle(SF.muted)
                    .frame(width: 22, height: 22)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .opacity(pinned || i == act ? 1 : 0)
            .help(pinned ? "Unpin" : "Pin to the top of this menu")
            .accessibilityLabel(pinned ? "Unpin \(Format.repoLabel(row.repo))" : "Pin \(Format.repoLabel(row.repo))")
            Image(systemName: "checkmark").font(.system(size: 11, weight: .semibold)).opacity(row.repo == value ? 1 : 0)
        }
        .padding(.leading, 8)
        .padding(.trailing, 6)
        .frame(height: 30)
        .contentShape(Rectangle())
        .hoverBackground(active: i == act)
        .opacity(why == nil ? 1 : 0.55)
        .onHover { if $0 { act = i } }
        .onTapGesture { pick(row.repo) }
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(row.repo == value ? [.isButton, .isSelected] : .isButton)
    }
}
