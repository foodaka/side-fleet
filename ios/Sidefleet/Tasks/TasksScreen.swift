import SidefleetKit
import SwiftUI

/// Home: what needs you first, then what's running, then the rest. Held commands can be answered right here.
struct TasksScreen: View {
    @Environment(Stores.self) private var stores
    @Environment(\.composeNamespace) private var compose
    @AppStorage("sf.tasks.team") private var team = false
    @State private var query = ""
    @State private var showAllNeeds = false
    @State private var showAllHeld = false
    @State private var showSnoozed = false
    @State private var sheets = ThreadSheets()

    private var fleet: FleetStore { stores.fleet }
    private var filtering: Bool { fleet.multi && fleet.userID != nil }
    private var searching: Bool { !query.trimmingCharacters(in: .whitespaces).isEmpty }

    private var sections: SidebarSections {
        SidebarSections(runs: fleet.runs, inbox: stores.inbox.items, opened: stores.inbox.opened, userID: fleet.userID,
                        teamScope: team, filtering: filtering, now: fleet.now)
    }

    var body: some View {
        Group {
            if fleet.loaded {
                list(sections)
            } else if fleet.conn == .unreachable {
                UnreachableView()
            } else {
                TasksSkeleton()
            }
        }
        .background(SF.background.ignoresSafeArea())
        .navigationTitle("Tasks")
        .toolbar { toolbar }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            if fleet.loaded, !searching { composePill }
        }
        .threadSheets($sheets)
    }

    // MARK: The list

    private func list(_ s: SidebarSections) -> some View {
        List {
            if fleet.conn == .unreachable { ConnectionRow().plainRow() }
            if searching {
                results
            } else {
                needs(s)
                if s.isEmpty, stores.held.items.isEmpty { EmptyTasks().plainRow() }
                runs("Pinned", s.pinned)
                runs("Running", without(s.running), detail: true)
                if fleet.projects.view == .project {
                    projects(s)
                } else {
                    runs("Scheduled", s.upcoming, detail: true)
                    ForEach(s.groups) { g in runs(g.label, g.runs) }
                }
                foot(s)
            }
        }
        .listStyle(.plain)
        .environment(\.defaultMinListRowHeight, 10)
        .ground()
        .contentMargins(.bottom, 12, for: .scrollContent)
        .searchable(text: $query, prompt: "Title, repo or machine")
        .textInputAutocapitalization(.never)
        .autocorrectionDisabled()
        .refreshable {
            await fleet.refresh()
            await stores.held.refresh()
        }
        .task(id: searching) { if searching, fleet.archived == nil { await fleet.loadArchived() } }
        .animation(.snappy(duration: 0.3), value: s.order.map(\.id))
        .animation(.snappy(duration: 0.3), value: stores.held.items.map(\.id))
        .accessibilityIdentifier("tasks")
    }

    /// Rows a card above already stands for.
    private func without(_ runs: [RunSummary]) -> [RunSummary] {
        let ids = stores.held.taskIDs
        return ids.isEmpty ? runs : runs.filter { !ids.contains($0.id) }
    }

    @ViewBuilder private func needs(_ s: SidebarSections) -> some View {
        let heldIDs = stores.held.taskIDs
        let all = s.needs.filter { !heldIDs.contains($0.id) }
        let shown = showAllNeeds ? all : Array(all.prefix(SidebarSections.needsShown))
        let count = stores.held.items.count + all.count
        // Two at once: more would push everything else off the screen.
        let cards = showAllHeld ? stores.held.items : Array(stores.held.items.prefix(2))
        if count > 0 {
            Group {
                SectionTitle("Needs you", count: count, tint: SF.queueInk, fill: SF.queueSoft) {
                    if stores.inbox.items.contains(where: { !$0.isHeld }) {
                        Button("Clear") {
                            Haptics.tap()
                            Task { await stores.inbox.clearAll() }
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Clear everything that isn’t waiting for an answer")
                    }
                }
                .headingRow()
                ForEach(cards) { a in
                    HeldCard(approval: a)
                        .plainRow(EdgeInsets(top: 5, leading: SF.margin, bottom: 5, trailing: SF.margin))
                        .transition(.asymmetric(insertion: .opacity, removal: .move(edge: .trailing).combined(with: .opacity)))
                }
                if stores.held.items.count > cards.count {
                    MoreButton("Show \(Format.plural(stores.held.items.count - cards.count, "more held command"))") { showAllHeld = true }.plainRow()
                }
                ForEach(shown) { need in
                    if let run = need.run {
                        row(run, need: need.item)
                    } else {
                        NeedRow(item: need.item).plainRow()
                    }
                }
                if all.count > shown.count {
                    MoreButton("Show \(all.count - shown.count) more") { showAllNeeds = true }.plainRow()
                }
            }
        }
    }

    @ViewBuilder private func runs(_ title: String, _ runs: [RunSummary], detail: Bool = false) -> some View {
        if !runs.isEmpty {
            SectionTitle(title).headingRow()
            ForEach(runs) { row($0, detail: detail) }
        }
    }

    private func row(_ run: RunSummary, need: InboxItem? = nil, detail: Bool = false, asleep: Bool = false, grouped: Bool = false) -> some View {
        RunRow(run: run, need: need, detail: detail, asleep: asleep, grouped: grouped)
            .plainRow()
            .modifier(RunRowActions(run: run, need: need, sheets: $sheets))
    }

    @ViewBuilder private func projects(_ s: SidebarSections) -> some View {
        let p = fleet.projects
        let hidden = p.hidden
        ForEach(s.projects.filter { !hidden.contains($0.repo) }) { g in
            let folded = p.folded.contains(g.repo), all = p.showAll.contains(g.repo)
            Group {
                ProjectHeader(group: g, folded: folded, onNewTask: {
                    stores.newTask.compose(in: g.repo)
                    stores.composing = true
                })
                .headingRow()
                ForEach(g.visible(showAll: all, folded: folded, openID: nil)) { row($0, grouped: true) }
                if !folded, g.runs.count > ProjectGroup.shown {
                    MoreButton(all ? "Show less" : "Show \(g.runs.count - ProjectGroup.shown) more") { withAnimation(.snappy) { p.toggleShowAll(g.repo) } }.plainRow()
                }
            }
        }
        if !hidden.isEmpty {
            MoreButton("Show \(Format.plural(hidden.count, "hidden project"))") { withAnimation(.snappy) { p.unhideAll() } }.plainRow()
        }
    }

    @ViewBuilder private func foot(_ s: SidebarSections) -> some View {
        if !s.snoozed.isEmpty {
            Button {
                withAnimation(.snappy) { showSnoozed.toggle() }
            } label: {
                SectionTitle("Snoozed", count: s.snoozed.count) {
                    Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(SF.faint).rotationEffect(.degrees(showSnoozed ? 90 : 0))
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(showSnoozed ? "Expanded" : "Collapsed")
            .headingRow()
            if showSnoozed { ForEach(s.snoozed) { row($0, asleep: true) } }
        }
        if !s.isEmpty {
            Button { stores.push(.archived) } label: {
                HStack {
                    Label("Archived", systemImage: "archivebox")
                    Spacer()
                    Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(SF.faint)
                }
                .font(.subheadline)
                .foregroundStyle(SF.muted)
                .padding(.horizontal, SF.margin)
                .frame(minHeight: 48)
            }
            .buttonStyle(RowButtonStyle())
            .plainRow()
            .padding(.top, 8)
        }
    }

    @ViewBuilder private var results: some View {
        let found = SidebarSections.matches(query: query, runs: fleet.runs, archived: fleet.archived, workerName: { fleet.workerName($0) })
        if found.isEmpty {
            ContentUnavailableView.search(text: query).plainRow().padding(.top, 40)
        } else {
            ForEach(found) { row($0) }
        }
    }

    // MARK: Around it

    @ToolbarContentBuilder private var toolbar: some ToolbarContent {
        ToolbarItem(placement: .topBarTrailing) {
            Menu {
                Picker("Group by", selection: Binding(get: { fleet.projects.view }, set: { v in withAnimation(.snappy) { fleet.projects.setView(v) } })) {
                    Label("By time", systemImage: "clock").tag(ProjectsStore.ListView.time)
                    Label("By project", systemImage: "folder").tag(ProjectsStore.ListView.project)
                }
                if filtering {
                    Picker("Whose", selection: $team.animation(.snappy)) {
                        Label("Mine", systemImage: "person").tag(false)
                        Label("The team’s", systemImage: "person.2").tag(true)
                    }
                }
            } label: {
                Image(systemName: team && filtering ? "person.2" : "line.3.horizontal.decrease")
            }
            .accessibilityLabel("How tasks are listed")
        }
        if fleet.multi, let org = fleet.org, (fleet.me?.orgs.count ?? 0) > 1 {
            ToolbarItem(placement: .principal) {
                Text(org.name).font(.footnote).foregroundStyle(SF.muted)
            }
        }
    }

    private var composePill: some View {
        Button {
            Haptics.tap()
            stores.composing = true
        } label: {
            HStack(spacing: 10) {
                Image(systemName: "plus").font(.body.weight(.semibold))
                let draft = stores.newTask.task.trimmingCharacters(in: .whitespacesAndNewlines)
                if draft.isEmpty {
                    Text("What should we run?")
                } else {
                    // Half-written: say so, rather than look empty.
                    Text("Draft: ").foregroundStyle(SF.muted) + Text(draft)
                }
                Spacer(minLength: 0)
            }
            .lineLimit(1)
            .font(.body)
            .foregroundStyle(SF.ink)
            .padding(.horizontal, 18)
            .frame(height: 52)
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .floating(in: Capsule(), interactive: true)
        .modifier(ComposeSource(namespace: compose))
        .padding(.horizontal, SF.margin)
        .padding(.bottom, 10)
        .accessibilityLabel("New task")
        .accessibilityIdentifier("new-task")
    }
}

private struct ComposeSource: ViewModifier {
    var namespace: Namespace.ID?

    func body(content: Content) -> some View {
        if let namespace { content.matchedTransitionSource(id: "compose", in: namespace) } else { content }
    }
}

extension View {
    /// A row that draws its own edges: no separator, no system background.
    func plainRow(_ insets: EdgeInsets = EdgeInsets()) -> some View {
        listRowInsets(insets).listRowSeparator(.hidden).listRowBackground(Color.clear)
    }

    /// A heading in a list, as a row: it goes with what it heads rather than sticking over it.
    func headingRow() -> some View { plainRow(EdgeInsets(top: 8, leading: SF.margin, bottom: 0, trailing: SF.margin)) }
}

// MARK: Headings

struct SectionTitle<Trailing: View>: View {
    var title: String
    var count: Int?
    var tint: Color = SF.muted
    var fill: Color = SF.fill
    @ViewBuilder var trailing: () -> Trailing

    init(_ title: String, count: Int? = nil, tint: Color = SF.muted, fill: Color = SF.fill, @ViewBuilder trailing: @escaping () -> Trailing) {
        self.title = title
        self.count = count
        self.tint = tint
        self.fill = fill
        self.trailing = trailing
    }

    var body: some View {
        HStack(spacing: 7) {
            Text(title).font(.subheadline.weight(.semibold)).foregroundStyle(SF.ink)
            if let count {
                Text(count > 99 ? "99+" : "\(count)")
                    .font(.caption.weight(.semibold))
                    .monospacedDigit()
                    .foregroundStyle(tint)
                    .padding(.horizontal, 6)
                    .padding(.vertical, 1)
                    .background(fill, in: Capsule())
                    .contentTransition(.numericText())
            }
            Spacer(minLength: 8)
            trailing().font(.subheadline).foregroundStyle(SF.muted)
        }
        .textCase(nil)
        .padding(.top, 14)
        .padding(.bottom, 4)
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isHeader)
    }
}

extension SectionTitle where Trailing == EmptyView {
    init(_ title: String, count: Int? = nil) { self.init(title, count: count, trailing: { EmptyView() }) }
}

private struct ProjectHeader: View {
    var group: ProjectGroup
    var folded: Bool
    var onNewTask: () -> Void
    @Environment(Stores.self) private var stores

    var body: some View {
        HStack(spacing: 8) {
            Button {
                withAnimation(.snappy) { stores.fleet.projects.toggleFolded(group.repo) }
            } label: {
                HStack(spacing: 8) {
                    ProjectIconView(repo: group.repo, icon: stores.fleet.projects.icon(group.repo), size: 20, relativeTo: .subheadline)
                    Text(ProjectIcon.name(group.repo)).font(.subheadline.weight(.semibold)).foregroundStyle(SF.ink).lineLimit(1)
                    if group.waiting > 0 { badge(group.waiting, .waiting) }
                    if group.running > 0 { badge(group.running, .run(.running)) }
                    Image(systemName: "chevron.right").font(.caption2.weight(.semibold)).foregroundStyle(SF.faint).rotationEffect(.degrees(folded ? 0 : 90))
                    Spacer(minLength: 0)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(folded ? "Collapsed" : "Expanded")
            Button(action: onNewTask) {
                Image(systemName: "plus").font(.subheadline.weight(.medium)).foregroundStyle(SF.muted).frame(width: 36, height: 30).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("New task in \(ProjectIcon.name(group.repo))")
        }
        .textCase(nil)
        .padding(.top, 14)
        .padding(.bottom, 4)
        .contextMenu {
            Button("New task here", systemImage: "square.and.pencil", action: onNewTask)
            Button("Hide this project", systemImage: "eye.slash") { withAnimation(.snappy) { stores.fleet.projects.hide(group.repo) } }
        }
    }

    private func badge(_ n: Int, _ status: DotStatus) -> some View {
        HStack(spacing: 4) {
            StatusDot(status: status, size: 6)
            Text("\(n)").font(.caption).monospacedDigit().foregroundStyle(SF.muted)
        }
        .accessibilityElement(children: .combine)
    }
}

struct MoreButton: View {
    var title: String
    var action: () -> Void

    init(_ title: String, action: @escaping () -> Void) {
        self.title = title
        self.action = action
    }

    var body: some View {
        Button(action: action) {
            Text(title)
                .font(.subheadline)
                .foregroundStyle(SF.muted)
                .frame(maxWidth: .infinity, minHeight: SF.touch, alignment: .leading)
                .padding(.leading, 40)
        }
        .buttonStyle(RowButtonStyle())
    }
}

// MARK: Nothing to show

private struct EmptyTasks: View {
    @Environment(Stores.self) private var stores

    private var connected: Bool { !stores.fleet.mine.isEmpty }

    var body: some View {
        VStack(spacing: 14) {
            LogoMark(size: 56)
            Text(connected ? "Nothing here yet" : "Put your first machine to work").font(.title3.weight(.semibold)).foregroundStyle(SF.ink)
            Text(connected
                ? "Tasks you start run on your machines and show up here, on every device."
                : "Sidefleet runs tasks with the coding agents already set up on your own machines. Connecting one takes a couple of minutes.")
                .font(.subheadline)
                .foregroundStyle(SF.muted)
                .multilineTextAlignment(.center)
            Button(connected ? "Start a task" : "Connect a machine") {
                if connected { stores.composing = true } else { stores.tab = .machines }
            }
            .buttonStyle(PrimaryButtonStyle())
            .padding(.top, 6)
        }
        .padding(.horizontal, 32)
        .padding(.vertical, 60)
        .frame(maxWidth: .infinity)
    }
}

/// The control plane doesn't answer and there's nothing to show from before.
struct UnreachableView: View {
    @Environment(Stores.self) private var stores
    @State private var trying = false

    var body: some View {
        ContentUnavailableView {
            Label("Can’t reach your control plane", systemImage: "wifi.exclamationmark")
        } description: {
            Text("\(stores.controlURL?.host() ?? "It") isn’t answering. If it’s on a private network, check that this phone is connected to it.")
        } actions: {
            Button(trying ? "Trying…" : "Try again") {
                trying = true
                Task {
                    await stores.fleet.refresh()
                    trying = false
                }
            }
            .buttonStyle(PrimaryButtonStyle())
            .disabled(trying)
        }
    }
}

/// Over a list from earlier: it may be old.
struct ConnectionRow: View {
    @Environment(Stores.self) private var stores

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "wifi.exclamationmark").foregroundStyle(SF.queueInk)
            Text("Can’t reach \(stores.controlURL?.host() ?? "your control plane"). Showing what it last said.")
                .foregroundStyle(SF.queueInk)
                .frame(maxWidth: .infinity, alignment: .leading)
            Button("Retry") { Task { await stores.fleet.refresh() } }.buttonStyle(SecondaryButtonStyle(tint: SF.queueInk, compact: true))
        }
        .font(.footnote)
        .padding(12)
        .background(SF.queueSoft, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .padding(.horizontal, SF.margin)
        .padding(.vertical, 6)
        .accessibilityElement(children: .contain)
    }
}

private struct TasksSkeleton: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 26) {
            ForEach(0..<7, id: \.self) { i in
                HStack(alignment: .top, spacing: 12) {
                    Circle().fill(SF.fill).frame(width: 8, height: 8).padding(.top, 5)
                    VStack(alignment: .leading, spacing: 9) {
                        SkeletonBar(width: [250, 200, 270, 180, 230, 260, 190][i])
                        SkeletonBar(width: [120, 150, 110, 140, 100, 130, 120][i], height: 11)
                    }
                }
            }
            Spacer()
        }
        .padding(.horizontal, SF.margin + 4)
        .padding(.top, 24)
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement()
        .accessibilityLabel("Loading your tasks")
    }
}

/// Tasks put away.
struct ArchivedScreen: View {
    @Environment(Stores.self) private var stores
    @State private var sheets = ThreadSheets()

    var body: some View {
        List {
            if let list = stores.fleet.archived {
                ForEach(list) { r in
                    RunRow(run: r).plainRow().modifier(RunRowActions(run: r, sheets: $sheets))
                }
                if list.isEmpty {
                    ContentUnavailableView("Nothing archived", systemImage: "archivebox", description: Text("Swipe a task to the left to put it away. It stays here.")).plainRow().padding(.top, 40)
                }
            } else {
                ForEach(0..<5, id: \.self) { _ in SkeletonBar(height: 40).plainRow(EdgeInsets(top: 8, leading: 16, bottom: 8, trailing: 16)) }
            }
        }
        .listStyle(.plain)
        .ground()
        .navigationTitle("Archived")
        .navigationBarTitleDisplayMode(.inline)
        .task { await stores.fleet.loadArchived() }
        .refreshable { await stores.fleet.loadArchived() }
        .threadSheets($sheets)
    }
}
