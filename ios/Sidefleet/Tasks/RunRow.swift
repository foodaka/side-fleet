import SidefleetKit
import SwiftUI

/// A task in the list.
struct RunRow: View {
    var run: RunSummary
    /// In Needs you: why, in place of where it runs.
    var need: InboxItem?
    /// In Running: says where it runs and for how long.
    var detail = false
    var asleep = false
    /// In a project's group, which already says the repo.
    var grouped = false
    @Environment(Stores.self) private var stores
    @Environment(\.dynamicTypeSize) private var typeSize

    private var fleet: FleetStore { stores.fleet }
    private var asking: Bool { run.pendingApprovals > 0 && run.isLive }
    private var unread: Bool { need != nil || stores.inbox.item(for: run.id) != nil || stores.seen.isUnread(run) }

    var body: some View {
        Button { stores.open(run.id) } label: {
            HStack(alignment: .firstTextBaseline, spacing: 12) {
                dot.alignmentGuide(.firstTextBaseline) { $0[.bottom] + 1 }
                VStack(alignment: .leading, spacing: 4) {
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text(fleet.topic(run.run).asTitle)
                            .font(.body.weight(unread ? .semibold : .regular))
                            .foregroundStyle(unread || run.isLive ? SF.ink : SF.ink.opacity(0.86))
                            .lineLimit(typeSize.isAccessibilitySize ? 4 : 2)
                            .multilineTextAlignment(.leading)
                            .opacity(fleet.retitling.contains(run.id) ? 0.4 : 1)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        trailing
                    }
                    detailLine
                }
            }
            .padding(.horizontal, SF.margin + 2)
            .padding(.vertical, 11)
        }
        .buttonStyle(RowButtonStyle())
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("run-\(run.id)")
    }

    @ViewBuilder private var dot: some View {
        if let need, !need.isHeld {
            Circle().fill(need.toneColor).frame(width: 8, height: 8).accessibilityLabel(need.label)
        } else if asking || need != nil {
            StatusDot(status: .waiting)
        } else {
            StatusDot(status: .run(run.threadStatus), dimmed: run.threadStatus == .succeeded && !unread)
        }
    }

    @ViewBuilder private var trailing: some View {
        if !detail, !asleep {
            Text(Format.ago(need?.since ?? run.lastActivityAt, now: fleet.now))
                .font(.footnote)
                .monospacedDigit()
                .foregroundStyle(SF.faint)
                .accessibilityLabel(Format.rel(need?.since ?? run.lastActivityAt, now: fleet.now))
        } else if detail, run.run.pinnedAt != nil {
            Image(systemName: "pin.fill").font(.caption2).foregroundStyle(SF.faint).accessibilityLabel("Pinned")
        }
    }

    private var detailLine: some View {
        HStack(spacing: 6) {
            if fleet.multi, fleet.othersRun(run.run.createdBy) { Avatar(login: fleet.login(run.run.createdBy), size: 16) }
            why
            Spacer(minLength: 6)
            if let pr = run.run.pr {
                HStack(spacing: 3) {
                    Image(systemName: pr.symbol).font(.caption2.weight(.semibold)).foregroundStyle(pr.ink)
                    Text("\(pr.number)").monospacedDigit()
                }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("Pull request \(pr.number), \(pr.stateLabel)")
            }
            AgentIcon(agent: run.latestAgent, size: 13).foregroundStyle(SF.muted)
        }
        .font(.footnote)
        .foregroundStyle(SF.muted)
        .lineLimit(1)
    }

    /// Why it's here or where it is, with the repo when the heading doesn't say it.
    @ViewBuilder private var why: some View {
        if let need {
            Text(InboxStore.shortLabel(need)).fontWeight(.medium).foregroundStyle(need.toneInk)
            repo
        } else if asking {
            Text("Waiting on you").fontWeight(.medium).foregroundStyle(SF.queueInk)
            repo
        } else if asleep, let until = run.run.snoozedUntil {
            Text("Back \(Format.wakeLabel(until, now: fleet.now))")
            repo
        } else if run.threadStatus == .running {
            LiveText { now in
                let took = Format.duration(start: run.run.startedAt, now: now)
                Text(took.isEmpty ? "Starting" : took).monospacedDigit().foregroundStyle(SF.runInk)
            }
            repo
            machine
        } else if let start = run.run.startAt, run.run.isScheduled(now: fleet.now) {
            Image(systemName: "alarm").font(.caption2)
            Text(Format.startTime(start, now: fleet.now)).monospacedDigit()
            repo
        } else if let busy = run.busy {
            Text(busy.short)
        } else if let block = run.blocked {
            Text(block.short).foregroundStyle(SF.errInk)
        } else if run.threadStatus == .queued {
            Text("Waiting for a machine")
            repo
        } else {
            repo
            machine
        }
    }

    @ViewBuilder private var repo: some View {
        if !grouped { RepoTag(repo: run.run.repo).layoutPriority(1) }
    }

    @ViewBuilder private var machine: some View {
        if let id = run.latestWorkerID, grouped || fleet.workers.count > 1 {
            Text((grouped ? "" : "· ") + fleet.workerName(id)).truncationMode(.tail)
        }
    }
}

/// Something that needs you with no task in the list to show: a machine's, or one too old for it.
struct NeedRow: View {
    var item: InboxItem
    @Environment(Stores.self) private var stores

    var body: some View {
        Button {
            if let target = item.signIn, item.isMachine {
                stores.signInTarget = target
            } else if item.isMachine {
                stores.tab = .machines
            } else {
                stores.open(item.id)
            }
        } label: {
            HStack(alignment: .firstTextBaseline, spacing: 12) {
                Circle().fill(item.toneColor).frame(width: 8, height: 8)
                VStack(alignment: .leading, spacing: 4) {
                    Text(item.title.asTitle).font(.body.weight(.semibold)).foregroundStyle(SF.ink).lineLimit(2).multilineTextAlignment(.leading)
                    Text(item.label).font(.footnote.weight(.medium)).foregroundStyle(item.toneInk)
                }
                Spacer(minLength: 0)
                Text(Format.ago(item.since, now: stores.fleet.now)).font(.footnote).monospacedDigit().foregroundStyle(SF.faint)
            }
            .padding(.horizontal, SF.margin + 2)
            .padding(.vertical, 11)
        }
        .buttonStyle(RowButtonStyle())
    }
}

// MARK: What you can do to one

/// The sheets a task's menu opens.
struct ThreadSheets {
    var snoozing: RunSummary?
    var renaming: ThreadRename?
}

extension View {
    func threadSheets(_ sheets: Binding<ThreadSheets>) -> some View {
        sheet(item: sheets.snoozing) { SnoozeSheet(run: $0) }
            .sheet(item: sheets.renaming) { RenameSheet(target: $0) }
    }
}

/// Swipes and the long-press menu.
struct RunRowActions: ViewModifier {
    var run: RunSummary
    var need: InboxItem?
    @Binding var sheets: ThreadSheets
    @Environment(Stores.self) private var stores

    private var fleet: FleetStore { stores.fleet }

    func body(content: Content) -> some View {
        content
            .swipeActions(edge: .trailing, allowsFullSwipe: true) {
                if run.run.archivedAt != nil {
                    Button("Unarchive", systemImage: "tray.and.arrow.up") { act { await fleet.setArchived(run, archived: false) } }.tint(SF.ok)
                } else {
                    Button("Archive", systemImage: "archivebox") { act { await fleet.setArchived(run, archived: true) } }.tint(Color(rgb: 0x5b5a55))
                    if run.isSnoozed(now: Date()) {
                        Button("Wake", systemImage: "alarm") { act { await fleet.setSnoozed(run, until: nil) } }.tint(SF.queue)
                    } else {
                        Button("Snooze", systemImage: "moon.zzz") { sheets.snoozing = run }.tint(SF.queue)
                    }
                }
            }
            .swipeActions(edge: .leading, allowsFullSwipe: true) {
                if let need, !need.isHeld {
                    Button("Seen", systemImage: "checkmark") { act { await stores.inbox.dismiss(run.id) } }.tint(SF.ok)
                } else if run.run.archivedAt == nil {
                    let pinned = run.run.pinnedAt != nil
                    Button(pinned ? "Unpin" : "Pin", systemImage: pinned ? "pin.slash" : "pin") { act { await fleet.setPinned(run, pinned: !pinned) } }.tint(SF.run)
                }
            }
            .contextMenu {
                if let need, !need.isHeld {
                    Button("Clear from Needs you", systemImage: "checkmark") { act { await stores.inbox.dismiss(run.id) } }
                    Divider()
                }
                ThreadMenuItems(run: run, sheets: $sheets)
            }
    }

    private func act(_ body: @escaping () async -> Void) {
        Haptics.tap()
        Task { await body() }
    }
}

/// The same choices in a row's menu and in the thread's.
struct ThreadMenuItems: View {
    var run: RunSummary
    @Binding var sheets: ThreadSheets
    @Environment(Stores.self) private var stores

    private var fleet: FleetStore { stores.fleet }
    private var mayName: Bool { !fleet.othersRun(run.run.createdBy) || fleet.isOwner }

    var body: some View {
        let pinned = run.run.pinnedAt != nil
        Button(pinned ? "Unpin" : "Pin to top", systemImage: pinned ? "pin.slash" : "pin") { act { await fleet.setPinned(run, pinned: !pinned) } }
        if run.run.archivedAt == nil {
            if run.isSnoozed(now: Date()) {
                Button("Wake now", systemImage: "alarm") { act { await fleet.setSnoozed(run, until: nil) } }
            }
            Button("Snooze…", systemImage: "moon.zzz") { sheets.snoozing = run }
        }
        if mayName {
            Button("Rename…", systemImage: "pencil") { sheets.renaming = ThreadRename(id: run.id, title: fleet.topic(run.run)) }
            if ThreadTitle.writes(agent: run.run.agent, latest: run.latestAgent) {
                Button("Write a new title", systemImage: "sparkles") { act { await fleet.regenerateTitle(run.id) } }
                    .disabled(fleet.retitling.contains(run.id))
            }
        }
        Button("Copy title", systemImage: "doc.on.doc") { Clipboard.copy(fleet.topic(run.run)) }
        Divider()
        if run.run.archivedAt != nil {
            Button("Unarchive", systemImage: "tray.and.arrow.up") { act { await fleet.setArchived(run, archived: false) } }
        } else {
            Button("Archive", systemImage: "archivebox") { act { await fleet.setArchived(run, archived: true) } }
        }
    }

    private func act(_ body: @escaping () async -> Void) {
        Haptics.tap()
        Task { await body() }
    }
}

struct SnoozeSheet: View {
    var run: RunSummary
    @Environment(Stores.self) private var stores
    @Environment(\.dismiss) private var dismiss
    @State private var at = SnoozePreset(label: "", when: .at(time: "09:00", day: "tomorrow")).time(now: Date())
    @State private var picking = false

    private func snooze(_ until: Date) {
        Haptics.success()
        dismiss()
        Task { await stores.fleet.setSnoozed(run, until: until) }
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    let now = Date()
                    ForEach(stores.prefs.snoozePresets) { p in
                        Button { snooze(p.time(now: Date())) } label: {
                            HStack {
                                Text(p.label).foregroundStyle(SF.ink)
                                Spacer()
                                Text(Format.wakeLabel(p.time(now: now), now: now)).foregroundStyle(SF.muted).monospacedDigit()
                            }
                            .contentShape(Rectangle())
                        }
                    }
                } header: {
                    Text(run.run.topic).lineLimit(2).textCase(nil)
                } footer: {
                    Text("It comes back sooner if it finishes, fails or asks you something.")
                }
                Section {
                    DisclosureGroup("Pick a date and time", isExpanded: $picking.animation()) {
                        DatePicker("Until", selection: $at, in: Date()..., displayedComponents: [.date, .hourAndMinute])
                        Button("Snooze until \(Format.wakeLabel(at, now: Date()))") { snooze(at) }.fontWeight(.semibold).disabled(at <= Date())
                    }
                    .tint(SF.muted)
                }
            }
            .ground()
            .navigationTitle("Snooze")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
    }
}

struct RenameSheet: View {
    var target: ThreadRename
    @Environment(Stores.self) private var stores
    @Environment(\.dismiss) private var dismiss
    @State private var title = ""
    @State private var saving = false
    @State private var error: String?
    @FocusState private var focused: Bool

    private var ok: Bool { ThreadTitle.typed(title) != nil && !saving }

    private func save() {
        guard ok else { return }
        saving = true
        Task {
            do {
                try await stores.fleet.renameThread(target.id, title: title)
                Haptics.success()
                dismiss()
            } catch {
                self.error = error.localizedDescription
            }
            saving = false
        }
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("Title", text: $title, axis: .vertical)
                        .lineLimit(1...3)
                        .focused($focused)
                        .submitLabel(.done)
                        .onChange(of: title) { _, t in
                            // A title is one line: Return saves it.
                            if t.contains("\n") {
                                title = t.replacingOccurrences(of: "\n", with: "")
                                save()
                            }
                        }
                } footer: {
                    HStack {
                        if let error { Text(error).foregroundStyle(SF.errInk) }
                        Spacer()
                        Text("\(title.count)/\(ThreadTitle.maxChars)").monospacedDigit().foregroundStyle(title.count > ThreadTitle.maxChars ? SF.errInk : SF.faint)
                    }
                }
            }
            .ground()
            .navigationTitle("Rename")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) { Button("Save", action: save).disabled(!ok) }
            }
        }
        .presentationDetents([.height(230)])
        .onAppear {
            title = target.title
            focused = true
        }
    }
}
