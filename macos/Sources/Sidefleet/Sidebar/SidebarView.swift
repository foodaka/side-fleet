import AppKit
import SidefleetKit
import SwiftUI

struct SidebarView: View {
    @Environment(Stores.self) private var stores
    @State private var query = ""
    @State private var showSnoozed = false
    @State private var showArchived = false
    @State private var showAllNeeds = false
    @State private var picking: RunSummary?
    @AppStorage("sidefleet_runs_scope") private var scope = "mine"
    @FocusState private var searchFocused: Bool

    private var fleet: FleetStore { stores.fleet }
    private var filtering: Bool { fleet.multi && fleet.userID != nil }
    private var byProject: Bool { fleet.projects.view == .project }
    /// The icon picker's sheet, open while `projects.picking` names a repo.
    private var pickingProject: Binding<PickingProject?> {
        Binding(get: { fleet.projects.picking.map(PickingProject.init) }, set: { fleet.projects.picking = $0?.id })
    }

    var body: some View {
        // As on the web: tasks get the room, with what needs you first. The pages sit at the foot, above
        // the account menu that holds the org and everything you set up rather than visit.
        VStack(spacing: 0) {
            header
            VStack(spacing: 8) {
                newTaskButton
                searchField
            }
            .padding(.horizontal, 12)
            list
            Divider()
            VStack(spacing: 4) {
                nav
                AccountMenu()
            }
            .padding(8)
        }
        .frame(minWidth: 220)
        // The page's ground, not the system's sidebar material: that material picks up the wallpaper,
        // which left a blue or grey column beside the warm page.
        .background(SF.background)
        .sheet(item: $picking) { SnoozePickSheet(run: $0) }
        .focusedSceneValue(\.focusSearch) { searchFocused = true }
        .modifier(SlashFocusesSearch { searchFocused = true })
    }

    private var header: some View {
        HStack(spacing: 4) {
            LogoMark(size: 20)
            Text("Sidefleet").font(SF.font(15, .semibold)).tracking(-0.2)
            Spacer()
        }
        .padding(.leading, 16)
        .padding(.trailing, 10)
        .padding(.top, 4)
        .padding(.bottom, 12)
    }

    private var newTaskButton: some View {
        Button {
            stores.route = .newTask
        } label: {
            HStack(spacing: 8) {
                Image(systemName: "plus").font(.system(size: 11, weight: .medium))
                Text("New task").font(SF.font(13, .medium))
                Spacer()
            }
            .padding(.horizontal, 12)
            .frame(height: 36)
            .background(SF.card, in: RoundedRectangle(cornerRadius: 9, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous).strokeBorder(stores.route == .newTask ? SF.ink.opacity(0.15) : SF.border))
            .shadow(color: .black.opacity(0.03), radius: 1, y: 1)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private var searchField: some View {
        HStack(spacing: 8) {
            Image(systemName: "magnifyingglass").font(.system(size: 11)).foregroundStyle(SF.muted)
            TextField("Search tasks", text: $query)
                .textFieldStyle(.plain)
                .font(SF.font(13))
                .focused($searchFocused)
                .onExitCommand {
                    query = ""
                    searchFocused = false
                }
            if !query.isEmpty {
                Button {
                    query = ""
                    searchFocused = true
                } label: {
                    Image(systemName: "xmark.circle.fill").font(.system(size: 11)).foregroundStyle(SF.faint)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Clear search")
            } else if !searchFocused {
                Kbd(text: "/")
            }
        }
        .padding(.horizontal, 10)
        .frame(height: 32)
        .background(searchFocused ? SF.selected : .clear, in: RoundedRectangle(cornerRadius: 7, style: .continuous))
    }

    // MARK: The list

    private static let listTop = "sidebar-list-top"

    private var list: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    Color.clear.frame(height: 0).id(Self.listTop)
                    if !fleet.loaded {
                        skeleton
                    } else if !query.trimmingCharacters(in: .whitespaces).isEmpty {
                        searchResults
                    } else {
                        sections
                    }
                }
                .padding(.horizontal, 8)
                .padding(.bottom, 12)
                // A fresh list per view: the lazy stack otherwise reuses rows laid out for the other one
                // (rows by time kept their place instead of moving in under their project).
                .id(fleet.projects.view)
            }
            .scrollIndicators(.automatic)
            .sheet(item: pickingProject) { ProjectIconSheet(repo: $0.id, current: fleet.projects.icons[$0.id]) }
            .onChange(of: fleet.projects.view) { _, _ in
                // Switching between By time and By project starts again from the top.
                proxy.scrollTo(Self.listTop, anchor: .top)
            }
            .onChange(of: stores.openThreadID) { _, id in
                // Keep the open task in view, after opening it from somewhere else.
                if let id { withAnimation(.easeOut(duration: 0.15)) { proxy.scrollTo(id) } }
            }
        }
    }

    private var skeleton: some View {
        VStack(alignment: .leading, spacing: 12) {
            ForEach([0.72, 0.88, 0.6, 0.8, 0.66, 0.84], id: \.self) { w in
                HStack(spacing: 10) {
                    Circle().fill(SF.fill).frame(width: 6, height: 6)
                    SkeletonBar(width: 200 * w)
                }
            }
        }
        .padding(.top, 20)
        .padding(.horizontal, 10)
    }

    private var searchResults: some View {
        let matches = SidebarSections.matches(query: query, runs: fleet.runs, archived: fleet.archived, workerName: fleet.workerName)
        return Group {
            SectionHeading(matches.isEmpty ? "No matches" : "\(matches.count) match\(matches.count == 1 ? "" : "es")")
            ForEach(matches) { RunRow(run: $0, byProject: byProject, onPick: { picking = $0 }) }
            if matches.isEmpty {
                Text("Nothing in the latest \(Format.plural(fleet.runs.count, "task")) mentions “\(query.trimmingCharacters(in: .whitespaces))”.")
                    .font(SF.font(12))
                    .foregroundStyle(SF.muted)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 8)
            }
        }
    }

    @ViewBuilder private var sections: some View {
        let s = SidebarSections(
            runs: fleet.runs, inbox: stores.inbox.items, opened: stores.inbox.opened,
            userID: fleet.userID, teamScope: scope == "team", filtering: filtering, now: fleet.now
        )
        if stores.inbox.loaded, !fleet.runs.isEmpty || !s.needs.isEmpty || fleet.updateNotice { needsYou(s) }
        listTabs(theirs: s.theirs)
        if s.isEmpty {
            Text(filtering && scope == "mine" && !fleet.runs.isEmpty
                ? "You haven't started a task here yet. Choose Team in the view menu above to see what everyone else is running."
                : "No tasks yet. Each one you start shows up here, so you can jump between them.")
                .font(SF.font(12))
                .lineSpacing(3)
                .foregroundStyle(SF.muted)
                .padding(.horizontal, 12)
                .padding(.vertical, 14)
                .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(SF.border, style: StrokeStyle(lineWidth: 1, dash: [3, 3])))
                .padding(.horizontal, 4)
                .padding(.top, 16)
        } else {
            if !s.pinned.isEmpty {
                SectionHeading("Pinned")
                ForEach(s.pinned) { RunRow(run: $0, detail: $0.isLive, homeRepo: s.homeRepo, byProject: byProject, onPick: { picking = $0 }) }
            }
            if !s.running.isEmpty {
                SectionHeading("Running", count: s.running.count)
                ForEach(s.running) { RunRow(run: $0, detail: true, homeRepo: s.homeRepo, byProject: byProject, onPick: { picking = $0 }) }
            }
            if byProject {
                projectGroups(s)
            } else {
                if !s.upcoming.isEmpty {
                    SectionHeading("Scheduled")
                    ForEach(s.upcoming) { RunRow(run: $0, detail: true, homeRepo: s.homeRepo, onPick: { picking = $0 }) }
                }
                ForEach(s.groups) { group in
                    SectionHeading(group.label)
                    ForEach(group.runs) { RunRow(run: $0, homeRepo: s.homeRepo, onPick: { picking = $0 }) }
                }
            }
            if fleet.runs.count >= 100 {
                Text("Showing the latest \(Format.plural(fleet.runs.count, "task"))\(filtering ? " in the team" : "").")
                    .font(SF.font(11))
                    .foregroundStyle(SF.faint)
                    .padding(.horizontal, 10)
                    .padding(.top, 16)
            }
        }
        if !s.snoozed.isEmpty {
            Disclosure(title: "Snoozed", count: s.snoozed.count, open: $showSnoozed)
            if showSnoozed {
                ForEach(s.snoozed) { RunRow(run: $0, asleep: true, homeRepo: s.homeRepo, byProject: byProject, onPick: { picking = $0 }) }
                Text("Each comes back at its time, or sooner if it finishes, fails or asks you something.")
                    .font(SF.font(11))
                    .lineSpacing(2)
                    .foregroundStyle(SF.faint)
                    .padding(.horizontal, 10)
                    .padding(.top, 4)
            }
        }
        Disclosure(title: "Archived", count: fleet.archived?.count, open: $showArchived)
            .onChange(of: showArchived) { _, open in
                if open { Task { await fleet.loadArchived() } }
            }
        if showArchived {
            if let archived = fleet.archived {
                if archived.isEmpty {
                    Text("Nothing archived. Archive a task from its menu to tidy this list.")
                        .font(SF.font(12))
                        .foregroundStyle(SF.muted)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 4)
                } else {
                    ForEach(archived) { RunRow(run: $0, byProject: byProject, onPick: { picking = $0 }) }
                }
            } else {
                Text("Loading…").font(SF.font(12)).foregroundStyle(SF.muted).padding(.horizontal, 10).padding(.vertical, 4)
            }
        }
    }

    /// What waits on you, above everything else.
    @ViewBuilder private func needsYou(_ s: SidebarSections) -> some View {
        let shown = s.visibleNeeds(showAll: showAllNeeds, openID: stores.openThreadID)
        NeedsYouHeading(count: s.needs.count + (fleet.updateNotice ? 1 : 0))
        ForEach(shown) { need in
            if let run = need.run {
                RunRow(run: run, need: need.item, homeRepo: s.homeRepo, byProject: byProject, onPick: { picking = $0 })
            } else {
                // About a machine, or a task too old for the list.
                PlainNeedRow(
                    title: need.item.title,
                    label: InboxStore.shortLabel(need.item),
                    tone: need.item.reason.toneColor,
                    ink: need.item.reason.toneInk,
                    hint: need.item.needDetail
                ) {
                    if need.item.isMachine {
                        Task { await stores.inbox.dismiss(need.item.id) }
                        stores.route = .machines
                    } else if need.item.isBudget {
                        Task { await stores.inbox.dismiss(need.item.id) }
                        stores.route = .benchmark(need.item.id)
                    } else {
                        stores.open(need.item.id)
                    }
                }
            }
            // Waiting on a signed-out agent: sign it in from here.
            if let target = need.item.signIn,
               SignInRules.canStart(fleet.workers.first { $0.id == target.workerID }, agent: target.agent, isOrgOwner: fleet.isOwner) {
                Button("Sign in to \(Format.agentName(target.agent))") { stores.signInTarget = target }
                    .buttonStyle(SecondaryButtonStyle(height: 26))
                    .help(SignInRules.button(target))
                    .padding(.leading, 28)
                    .padding(.bottom, 6)
            }
        }
        if s.needs.count > SidebarSections.needsShown {
            Button {
                showAllNeeds.toggle()
            } label: {
                Text(showAllNeeds ? "Show fewer" : "Show \(s.needs.count - shown.count) more")
                    .font(SF.font(11.5))
                    .foregroundStyle(SF.faint)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 4)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        }
        if fleet.updateNotice {
            PlainNeedRow(title: fleet.updateLabel, label: "Open Machines to update", tone: SF.queue, ink: SF.muted, hint: fleet.updateLabel) {
                fleet.cleared()
                stores.route = .machines
            }
        }
    }

    /// "Tasks", and a menu for the view: Mine or Team when the org has several members, and By time
    /// or By project. Both choices stick. One line, so the list keeps its room.
    private func listTabs(theirs: Int) -> some View {
        HStack(spacing: 4) {
            Text("Tasks").font(SF.font(11, .medium)).foregroundStyle(SF.faint)
            Spacer(minLength: 4)
            Menu {
                if filtering {
                    Section("Show") {
                        Picker("Show", selection: Binding(get: { scope }, set: { scope = $0 })) {
                            Text("Mine").tag("mine")
                            Text(theirs > 0 ? "Team (\(theirs) more)" : "Team").tag("team")
                        }
                        .pickerStyle(.inline)
                        .labelsHidden()
                    }
                }
                Section("Group by") {
                    Picker("Group by", selection: Binding(get: { fleet.projects.view }, set: { fleet.projects.setView($0) })) {
                        Text("Time").tag(ProjectsStore.ListView.time)
                        Text("Project").tag(ProjectsStore.ListView.project)
                    }
                    .pickerStyle(.inline)
                    .labelsHidden()
                }
            } label: {
                HStack(spacing: 5) {
                    Image(systemName: "line.3.horizontal.decrease").font(.system(size: 10, weight: .medium))
                    Text(viewLabel).font(SF.font(11.5, .medium)).lineLimit(1)
                }
                .foregroundStyle(SF.muted)
            }
            .menuStyle(.borderlessButton)
            .menuIndicator(.hidden)
            .fixedSize()
            .help("Change the list view")
            .accessibilityLabel("Change the list view: \(viewLabel)")
        }
        .padding(.leading, 10)
        .padding(.trailing, 4)
        .padding(.top, 10)
    }

    /// What the view menu says it shows, e.g. "Mine · By project".
    private var viewLabel: String {
        [filtering ? (scope == "team" ? "Team" : "Mine") : nil, byProject ? "By project" : "By time"]
            .compactMap { $0 }
            .joined(separator: " · ")
    }

    /// By project: one group per repo, the latest first; hidden ones come back from the foot.
    @ViewBuilder private func projectGroups(_ s: SidebarSections) -> some View {
        let projects = fleet.projects
        let shown = s.projects.filter { !projects.hidden.contains($0.repo) }
        let hiddenCount = s.projects.count - shown.count
        if !s.pinned.isEmpty || !s.running.isEmpty, !shown.isEmpty {
            SectionHeading("Projects")
        } else {
            Color.clear.frame(height: 6)
        }
        ForEach(shown) { group in
            ProjectGroupHeader(group: group)
            // Folded, a group still shows the task you have open.
            let folded = projects.folded.contains(group.repo)
            let all = projects.showAll.contains(group.repo)
            let rows = group.visible(showAll: all, folded: folded, openID: stores.openThreadID)
            ForEach(rows) { RunRow(run: $0, detail: $0.isLive, grouped: true, byProject: true, onPick: { picking = $0 }).inProjectGroup() }
            if !folded {
                if group.runs.isEmpty {
                    Text(group.all.count == 1 ? "Its task is listed above" : "Its tasks are listed above")
                        .font(SF.font(11.5))
                        .foregroundStyle(SF.faint)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 4)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .inProjectGroup()
                }
                if group.runs.count > ProjectGroup.shown {
                    Button {
                        projects.toggleShowAll(group.repo)
                    } label: {
                        Text(all ? "Show fewer" : "Show \(group.runs.count - rows.count) more")
                            .font(SF.font(11.5))
                            .foregroundStyle(SF.faint)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 4)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .inProjectGroup()
                }
            }
        }
        if hiddenCount > 0 {
            Button {
                projects.unhideAll()
            } label: {
                Text("Show \(hiddenCount) hidden project\(hiddenCount == 1 ? "" : "s")")
                    .font(SF.font(11.5))
                    .foregroundStyle(SF.faint)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 4)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .padding(.top, 8)
        }
    }

    // MARK: Nav

    /// The pages, in the web's order. Team, Chat apps and Settings are in the account menu.
    private var nav: some View {
        VStack(spacing: 0) {
            NavRow(title: "Overview", symbol: "square.grid.2x2", active: stores.route == .overview) { stores.route = .overview }
            NavRow(title: "Usage", symbol: "chart.xyaxis.line", active: stores.route == .usage) { stores.route = .usage }
            NavRow(title: "Benchmarks", symbol: "scale.3d", active: inBenchmarks) { stores.route = .benchmarks }
            NavRow(title: "Pull requests", symbol: "arrow.triangle.pull", active: stores.route == .pullRequests) { stores.route = .pullRequests }
            NavRow(title: "Rooms", symbol: "shippingbox", active: inRooms) { stores.route = .rooms }
            NavRow(title: "Machines", symbol: "server.rack", active: stores.route == .machines) { stores.route = .machines } trailing: { machineStatus }
            // Not shown by a control plane from before it.
            if fleet.control != nil {
                NavRow(title: "Control plane", symbol: "checkmark.shield", active: inControl) { stores.route = .control(.dashboard) } trailing: { controlStatus }
                    .help(fleet.enforcement == .off ? "What the control plane does, and turning it on" : "Agents, approvals, policies and the audit log")
            }
        }
        .padding(.horizontal, 4)
    }

    private var inBenchmarks: Bool {
        if case .benchmarks = stores.route { return true }
        if case .benchmark = stores.route { return true }
        return false
    }

    private var inControl: Bool {
        if case .control = stores.route { return true }
        return false
    }

    /// Beside Control plane: the commands waiting for an OK, else the org's safety level.
    @ViewBuilder private var controlStatus: some View {
        if fleet.enforcement != .off, let n = fleet.control?.pendingApprovals, n > 0 {
            Text("\(n)")
                .font(SF.font(11, .semibold))
                .foregroundStyle(SF.queueInk)
                .padding(.horizontal, 6)
                .frame(minWidth: 20, minHeight: 18)
                .background(SF.queueSoft, in: Capsule())
                .accessibilityLabel("\(n) waiting for approval")
        } else {
            modeChip
        }
    }

    private var inRooms: Bool {
        switch stores.route {
        case .rooms, .room: true
        default: false
        }
    }

    @ViewBuilder private var machineStatus: some View {
        if fleet.conn == .unreachable {
            HStack(spacing: 6) {
                StatusDot(status: .run(.failed))
                Text("Unreachable").foregroundStyle(SF.errInk)
            }
            .font(SF.font(11.5))
            .help(connLabel)
        } else if fleet.loaded {
            HStack(spacing: 6) {
                if !fleet.updatable.isEmpty {
                    Image(systemName: "arrow.up.circle").font(.system(size: 12)).foregroundStyle(SF.queueInk)
                        .help("\(fleet.updatable.count) can update")
                }
                StatusDot(status: fleet.online.isEmpty ? .offline : .online)
                Text("\(fleet.online.count)/\(fleet.workers.count)").monospacedDigit()
            }
            .font(SF.font(11.5))
            .foregroundStyle(SF.muted)
            .help(connLabel)
        }
    }

    /// The org's safety level beside Control plane.
    @ViewBuilder private var modeChip: some View {
        if fleet.enforcement != .off {
            Text(fleet.enforcement.chip)
                .font(SF.font(11, .medium))
                .foregroundStyle(SF.muted)
                .padding(.horizontal, 7)
                .frame(height: 18)
                .background(SF.fill, in: Capsule())
                .accessibilityLabel("Safety: \(fleet.enforcement.title)")
        }
    }

    /// The numbers beside Machines, in words.
    private var connLabel: String {
        if fleet.conn == .unreachable { return "Control plane unreachable" }
        if !fleet.loaded { return "Connecting…" }
        return "\(fleet.online.count) of \(fleet.workers.count) machine\(fleet.workers.count == 1 ? "" : "s") online"
            + (fleet.updatable.isEmpty ? "" : ", \(fleet.updatable.count) can update")
    }
}

private struct NavRow<Trailing: View>: View {
    var title: String
    var symbol: String
    var active = false
    var external = false
    var action: () -> Void
    @ViewBuilder var trailing: () -> Trailing

    var body: some View {
        Button(action: action) {
            HStack(spacing: 10) {
                Image(systemName: symbol).font(.system(size: 12)).frame(width: 16)
                Text(title).font(SF.font(13, active ? .medium : .regular))
                Spacer()
                if external {
                    Image(systemName: "arrow.up.forward").font(.system(size: 9)).foregroundStyle(SF.faint)
                        .help("Opens in your browser")
                }
                trailing()
            }
            .foregroundStyle(active ? SF.ink : SF.muted)
            .padding(.horizontal, 10)
            .frame(height: 30)
            .hoverBackground(active: active)
        }
        .buttonStyle(.plain)
    }
}

extension NavRow where Trailing == EmptyView {
    init(title: String, symbol: String, active: Bool = false, external: Bool = false, action: @escaping () -> Void) {
        self.init(title: title, symbol: symbol, active: active, external: external, action: action) { EmptyView() }
    }
}

private struct SectionHeading: View {
    var label: String
    var count: Int?

    init(_ label: String, count: Int? = nil) {
        self.label = label
        self.count = count
    }

    var body: some View {
        HStack(spacing: 6) {
            Text(label).font(SF.font(11, .medium)).foregroundStyle(SF.faint)
            if let count {
                Text("\(count)")
                    .font(SF.font(10.5))
                    .monospacedDigit()
                    .foregroundStyle(SF.runInk)
                    .padding(.horizontal, 6)
                    .frame(height: 15)
                    .background(SF.runSoft, in: Capsule())
            }
        }
        .padding(.horizontal, 10)
        .padding(.top, 16)
        .padding(.bottom, 4)
    }
}

private struct Disclosure: View {
    var title: String
    var count: Int?
    @Binding var open: Bool

    var body: some View {
        Button {
            withAnimation(.easeOut(duration: 0.15)) { open.toggle() }
        } label: {
            HStack(spacing: 4) {
                Image(systemName: "chevron.right")
                    .font(.system(size: 8.5, weight: .semibold))
                    .rotationEffect(.degrees(open ? 90 : 0))
                Text(title).font(SF.font(11, .medium))
                if let count, count > 0 { Text("\(count)").font(SF.font(11)).monospacedDigit() }
                Spacer()
            }
            .foregroundStyle(SF.faint)
            .padding(.horizontal, 10)
            .padding(.vertical, 4)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .padding(.top, 12)
        .accessibilityAddTraits(open ? .isSelected : [])
    }
}

// MARK: Needs you

/// "Needs you" and how many, in amber (red means a task failed), with a menu to clear them and turn
/// notifications on.
private struct NeedsYouHeading: View {
    var count: Int
    @Environment(Stores.self) private var stores

    private var nothingToClear: Bool { !stores.fleet.updateNotice && stores.inbox.items.allSatisfy(\.isHeld) }

    var body: some View {
        HStack(spacing: 6) {
            Text("Needs you").font(SF.font(11, .medium)).foregroundStyle(count > 0 ? SF.ink : SF.faint)
            if count > 0 {
                Text(count > 99 ? "99+" : "\(count)")
                    .font(SF.font(10.5, .semibold))
                    .monospacedDigit()
                    .foregroundStyle(SF.queueInk)
                    .padding(.horizontal, 5)
                    .frame(minWidth: 16, minHeight: 16)
                    .background(SF.queueSoft, in: Capsule())
            } else {
                Text("Nothing right now").font(SF.font(11)).foregroundStyle(SF.faint)
            }
            Spacer(minLength: 4)
            Menu {
                Button("Clear All") {
                    stores.fleet.cleared()
                    Task { await stores.inbox.clearAll() }
                }
                .disabled(nothingToClear)
                Divider()
                Toggle(isOn: Binding(get: { stores.prefs.notifications }, set: { on in
                    stores.prefs.set(\.notifications, on)
                    if on { stores.notifier.requestPermission() }
                })) {
                    // A second line of text is a menu item's subtitle.
                    Text("Notify Me")
                    Text("On this Mac when a task starts waiting, while the app is running")
                }
            } label: {
                Image(systemName: "ellipsis").font(.system(size: 11, weight: .medium)).frame(width: 22, height: 22)
            }
            .menuStyle(.borderlessButton)
            .menuIndicator(.hidden)
            .fixedSize()
            .foregroundStyle(SF.muted)
            .accessibilityLabel("Needs you: notifications and clearing")
        }
        .padding(.leading, 10)
        .padding(.trailing, 6)
        .padding(.top, 8)
        .animation(.easeOut(duration: 0.15), value: count)
    }
}

/// A row in Needs you with no task in the list to show.
private struct PlainNeedRow: View {
    var title: String
    var label: String
    var tone: Color
    var ink: Color
    var hint: String
    var action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(alignment: .top, spacing: 10) {
                Circle().fill(tone).frame(width: 6, height: 6).frame(width: 8, height: 18)
                VStack(alignment: .leading, spacing: 1) {
                    Text(title).font(SF.font(13, .medium)).foregroundStyle(SF.ink)
                    Text(label).font(SF.font(11.5)).foregroundStyle(ink)
                }
                .lineLimit(1)
                .truncationMode(.tail)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 7)
            .hoverBackground()
        }
        .buttonStyle(.plain)
        .help(hint)
    }
}

// MARK: A row

struct RunRow: View {
    var run: RunSummary
    /// In Needs you: why, in place of what it runs on.
    var need: InboxItem?
    /// In Running: says where it runs and for how long.
    var detail = false
    var asleep = false
    var homeRepo = ""
    /// In a project's group, which already says the repo.
    var grouped = false
    /// The list is By project: rows outside a group name their project, not the full repo.
    var byProject = false
    /// "Pick a date and time…" for this one.
    var onPick: (RunSummary) -> Void
    @Environment(Stores.self) private var stores
    @Environment(\.openWindow) private var openWindow
    @Environment(\.openSettings) private var openSettings
    /// The pointer is over the row: its ⋯ button takes the place of the time and marks on the right.
    @State private var hovering = false

    private var fleet: FleetStore { stores.fleet }
    private var isOpen: Bool { stores.openThreadID == run.id }
    private var waiting: InboxItem? { isOpen || need != nil ? nil : stores.inbox.item(for: run.id) }
    private var unread: Bool { !isOpen && (waiting != nil || need != nil || stores.seen.isUnread(run)) }
    private var asking: Bool { run.pendingApprovals > 0 && run.isLive }
    private var otherRepo: Bool { !grouped && (byProject || run.run.repo != homeRepo) }
    private var filtering: Bool { fleet.multi && fleet.userID != nil }

    var body: some View {
        Button {
            stores.open(run.id)
        } label: {
            HStack(alignment: .top, spacing: 10) {
                Group {
                    if let need, !need.isHeld {
                        Circle().fill(need.reason.toneColor).frame(width: 6, height: 6)
                    } else if asking || need != nil {
                        StatusDot(status: .waiting)
                    } else {
                        StatusDot(status: .run(run.threadStatus), dimmed: run.threadStatus == .succeeded && !unread)
                    }
                }
                .frame(width: 8, height: 18)
                VStack(alignment: .leading, spacing: 1) {
                    titleLine
                    detailLine
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 7)
            .hoverBackground(active: isOpen)
        }
        .buttonStyle(.plain)
        // No `.id` of its own: `scrollTo` finds it by its `ForEach`, and with one the lazy stack kept a
        // row as it was drawn in its old section when the task moved to another (Running to Needs you).
        .help(need.map { "\(run.run.task)\n\($0.needDetail)" } ?? run.run.task)
        .contextMenu { menu }
        // The same menu, for those who don't think to right-click.
        .overlay(alignment: .topTrailing) {
            if hovering {
                Menu { menu } label: {
                    Image(systemName: "ellipsis").font(.system(size: 11, weight: .medium)).frame(width: 22, height: 22)
                }
                .menuStyle(.borderlessButton)
                .menuIndicator(.hidden)
                .fixedSize()
                .foregroundStyle(SF.muted)
                .padding(.top, 5)
                .padding(.trailing, 6)
                .accessibilityLabel("Actions for \(String(run.run.topic.prefix(60)))")
            }
        }
        .onHover { hovering = $0 }
    }

    private var titleLine: some View {
        HStack(spacing: 6) {
            if filtering, fleet.othersRun(run.run.createdBy) {
                InitialAvatar(login: fleet.login(run.run.createdBy), size: 14)
            }
            Text(run.run.topic)
                .font(SF.font(13, unread ? .medium : .regular))
                .foregroundStyle(unread || isOpen ? SF.ink : SF.ink.opacity(0.8))
                .lineLimit(1)
                .truncationMode(.tail)
                .retitling(fleet.retitling.contains(run.id))
                .frame(maxWidth: .infinity, alignment: .leading)
            trailingMarks
                // They keep their room while hidden, so the title doesn't shift under the pointer.
                .opacity(hovering ? 0 : 1)
        }
    }

    @ViewBuilder private var trailingMarks: some View {
        if let pr = run.run.pr {
            HStack(spacing: 2) {
                PRIcon(state: pr.state)
                Text("\(pr.number)").monospacedDigit()
            }
            .font(SF.font(11))
            .foregroundStyle(SF.muted)
            .help("Pull request #\(pr.number): \(pr.state)")
        }
        if let waiting {
            Circle()
                .fill(waiting.reason.toneColor)
                .frame(width: 8, height: 8)
                .help(waiting.label)
                .accessibilityLabel("Waiting on you: \(waiting.label)")
        } else if let need {
            Text(Format.ago(need.since, now: fleet.now))
                .font(SF.font(11))
                .monospacedDigit()
                .foregroundStyle(SF.faint)
                .help("Waiting since \(need.since.formatted(date: .abbreviated, time: .shortened))")
        } else if unread {
            Circle().fill(SF.ink).frame(width: 6, height: 6).accessibilityLabel("New")
        } else if !detail, !asleep {
            Text(Format.ago(run.lastActivityAt, now: fleet.now))
                .font(SF.font(11))
                .monospacedDigit()
                .foregroundStyle(SF.faint)
        }
    }

    private var detailLine: some View {
        HStack(spacing: 6) {
            if run.run.forkedFrom != nil {
                Image(systemName: "arrow.triangle.branch").font(.system(size: 10)).foregroundStyle(SF.faint)
                    .help("Forked from another thread")
                    .accessibilityLabel("Forked")
            }
            if run.run.isolation == "checkout" {
                Image(systemName: "folder").font(.system(size: 10)).foregroundStyle(SF.faint)
                    .help("In the repo's own checkout, not a worktree")
            }
            detailText
                .lineLimit(1)
                .truncationMode(.tail)
                .frame(maxWidth: .infinity, alignment: .leading)
            // The project's short name in either view, so the reason keeps its room.
            if need != nil { repoTag(short: true).lineLimit(1) } else { model }
        }
        .font(SF.font(11.5))
        .foregroundStyle(SF.muted)
    }

    private var model: some View {
        HStack(spacing: 6) {
            // The effort shows whatever the model, the machine's default included.
            let effort = run.latestEffort.flatMap { $0.isEmpty ? nil : " · \($0)" } ?? ""
            if !asking {
                Text((run.latestModel.isEmpty ? "default" : Format.modelName(run.latestModel, agent: run.latestAgent)) + effort)
                    .font(SF.font(11))
                    .foregroundStyle(SF.faint)
                    .lineLimit(1)
                    .help(Format.agentModel(run.latestAgent, run.latestModel) + effort)
            }
            AgentIcon(agent: run.latestAgent, size: 11)
                .foregroundStyle(SF.faint)
                .help(Format.agentModel(run.latestAgent, run.latestModel) + effort)
        }
    }

    private func repoTag(short: Bool) -> some View {
        HStack(spacing: 4) {
            ProjectIconView(repo: run.run.repo, icon: fleet.projects.icon(run.run.repo), size: 11)
            Text(short ? ProjectIcon.name(run.run.repo) : Format.repoLabel(run.run.repo))
        }
    }

    @ViewBuilder private var detailText: some View {
        if let need {
            Text(InboxStore.shortLabel(need))
                .font(SF.font(11.5, .medium))
                .foregroundStyle(need.reason.toneInk)
        } else if asking {
            Text("Waiting on you" + (run.pendingApprovals > 1 ? " · \(run.pendingApprovals) tool calls" : ""))
                .font(SF.font(11.5, .medium))
                .foregroundStyle(SF.queueInk)
        } else if detail {
            if run.threadStatus == .running {
                LiveText { now in
                    // Running, but the machine's first word hasn't arrived: there's no start to count from yet.
                    let took = Format.duration(start: run.run.startedAt, now: now)
                    let time = took.isEmpty ? "starting" : took
                    if otherRepo {
                        HStack(spacing: 4) {
                            repoTag(short: true)
                            Text("· \(time)").monospacedDigit().fixedSize()
                        }
                        .help(run.latestWorkerID.map { "On \(fleet.workerName($0))" } ?? "")
                    } else {
                        Text("\(run.latestWorkerID.map(fleet.workerName) ?? "Starting") · \(time)").monospacedDigit()
                    }
                }
            } else if let start = run.run.startAt, run.run.isScheduled(now: fleet.now) {
                withRepo("Scheduled · \(Format.startTime(start, now: fleet.now))")
            } else if let busy = run.busy {
                withRepo(nil, then: busy.short).help(busy.note)
            } else if let block = run.blocked {
                withRepo(block.short)
                    .foregroundStyle(SF.errInk)
                    .help(block.detail ?? block.note)
            } else {
                withRepo(nil, then: "Waiting for a machine")
            }
        } else if asleep, let until = run.run.snoozedUntil {
            withRepo("Back \(Format.wakeLabel(until, now: fleet.now))")
        } else {
            withRepo(nil, then: fleet.workers.count > 1 ? run.latestWorkerID.map(fleet.workerName) : nil)
        }
    }

    /// `text · [icon] repo · then`, the repo only when it says something.
    private func withRepo(_ text: String?, then: String? = nil) -> some View {
        HStack(spacing: 4) {
            if let text { Text(text) }
            if otherRepo {
                if text != nil { Text("·") }
                repoTag(short: byProject)
            }
            if let then { Text((otherRepo ? "· " : "") + then) }
        }
    }

    @ViewBuilder private var menu: some View {
        if let need, !need.isHeld, stores.inbox.item(for: run.id) != nil {
            Button("Clear from Needs You") { Task { await stores.inbox.dismiss(run.id) } }
            Divider()
        }
        Button("Open in New Window") { openWindow(value: ThreadWindowID(id: run.id)) }
        Divider()
        let theirs = fleet.othersRun(run.run.createdBy)
        Button {
            stores.forkThread = run.id
            stores.open(run.id)
        } label: {
            // A second line of text is a menu item's subtitle.
            Text(theirs ? "Continue on My Machine…" : "Fork…")
            Text("New thread from its latest message, any agent, model or machine\(theirs ? " of yours" : "")")
        }
        ThreadTitleMenuItems(root: run.run, latestAgent: run.latestAgent, shown: run.run.topic, fleet: fleet) { stores.renamingThread = $0 }
        if run.run.pinnedAt != nil {
            Button("Unpin") { Task { await fleet.setPinned(run, pinned: false) } }
        } else {
            Button("Pin to Top") { Task { await fleet.setPinned(run, pinned: true) } }
        }
        if run.run.archivedAt != nil {
            Button("Unarchive") { Task { await fleet.setArchived(run, archived: false) } }
        } else {
            if run.isSnoozed(now: Date()) {
                Button("Unsnooze") { Task { await fleet.setSnoozed(run, until: nil) } }
            }
            Menu(run.isSnoozed(now: Date()) ? "Snooze Until" : "Snooze") {
                let now = Date()
                ForEach(stores.prefs.snoozePresets) { preset in
                    let at = preset.time(now: now)
                    Button("\(preset.label)  ·  \(Format.wakeLabel(at, now: now))") {
                        Task { await fleet.setSnoozed(run, until: preset.time(now: Date())) }
                    }
                }
                Divider()
                Button("Pick a Date and Time…") { onPick(run) }
                Button("Edit These Choices…") { openSettings() }
            }
            Button("Archive") { Task { await fleet.setArchived(run, archived: true) } }
        }
        Divider()
        Button("Copy Title") {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(run.run.topic, forType: .string)
        }
    }
}

extension String {
    /// Colour of an inbox reason's marker.
    var toneColor: Color {
        switch InboxStore.tone(self) {
        case .ok: SF.ok
        case .queue: SF.queue
        case .run: SF.run
        case .err: SF.err
        }
    }

    /// Words in the colour of an inbox reason.
    var toneInk: Color {
        switch InboxStore.inkTone(self) {
        case .ok: SF.okInk
        case .queue: SF.queueInk
        case .run: SF.runInk
        case .err: SF.errInk
        }
    }
}

extension InboxItem {
    /// Why it needs you, in full, for a tooltip.
    var needDetail: String {
        [label, InboxStore.detail(detail)].filter { !$0.isEmpty }.joined(separator: ": ")
    }
}

private struct SnoozePickSheet: View {
    var run: RunSummary
    @Environment(Stores.self) private var stores
    @Environment(\.dismiss) private var dismiss
    @State private var at = SnoozePreset(label: "", when: .at(time: "09:00", day: "tomorrow")).time(now: Date())

    private var ok: Bool { at > Date() }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Snooze until…").font(SF.font(15, .semibold))
            Text(run.run.topic).font(SF.font(13)).foregroundStyle(SF.muted).lineLimit(1)
            DatePicker("Snooze until", selection: $at, in: Date()..., displayedComponents: [.date, .hourAndMinute])
                .datePickerStyle(.stepperField)
                .labelsHidden()
            Text(ok ? "It comes back \(Format.wakeLabel(at, now: Date())), or sooner if it finishes, fails or asks you something." : "Pick a time ahead.")
                .font(SF.font(12))
                .foregroundStyle(SF.muted)
                .fixedSize(horizontal: false, vertical: true)
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }
                    .buttonStyle(SecondaryButtonStyle())
                    .keyboardShortcut(.cancelAction)
                Button("Snooze") {
                    let until = at
                    Task { await stores.fleet.setSnoozed(run, until: until) }
                    dismiss()
                }
                .buttonStyle(PrimaryButtonStyle())
                .keyboardShortcut(.defaultAction)
                .disabled(!ok)
            }
        }
        .padding(20)
        .frame(width: 360)
    }
}

// The account menu at the foot is in SidebarMenus.swift.
