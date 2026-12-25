import SidefleetKit
import SwiftUI

/// One turn, as rows of the lazy stack rather than one big cell, so a long turn stays light.
struct TurnRows: View {
    var turn: Turn
    var first: Bool
    /// The turn before it that ran the agent, to say only what changed.
    var previous: Turn?
    var live: Bool
    var waiting: Bool
    var theirs: Bool
    /// Nothing in the thread is running, so its files can be put back.
    var settled: Bool
    var canRetry: Bool
    var controller: ThreadController
    @Environment(Stores.self) private var stores
    @State private var unfolded = false
    @State private var confirmingRestore = false

    private var run: Run { turn.run }
    private var finished: Bool { [.succeeded, .failed, .stopped].contains(run.status) }
    private var switched: Bool { previous.map { run.agent != $0.run.agent || run.model != $0.run.model } ?? false }
    private var relocated: Bool {
        guard let previous, run.parentID != nil else { return true }
        return turn.machine != previous.machine || (turn.branch != nil && previous.branch != nil && turn.branch != previous.branch)
    }

    var body: some View {
        Group {
            if !first { Color.clear.frame(height: 26) }
            opening
            setup
            ForEach(turn.groups) { row($0) }
            if live, !turn.liveText.isEmpty {
                // Takes the place of the final message, which lands here when it is complete.
                MarkdownView(text: turn.liveText, autoPreviewHTML: false).padding(.vertical, 6)
            }
            if live, let activity = turn.activity, activity != "queued", turn.liveText.isEmpty { activityLine(activity) }
            if let text = turn.result?.text, !text.isEmpty { MarkdownView(text: text).padding(.vertical, 6) }
            if let diff = turn.turnDiff {
                ChangesCard(set: diff) { path in controller.review = ReviewRequest(scope: run.id, focus: path) }.padding(.top, 10)
            }
            if finished, !live { footer }
        }
    }

    private func activityLine(_ activity: String) -> some View {
        HStack(spacing: 10) {
            StatusDot(status: turn.activity == "Waiting for you to approve" ? .waiting : .run(.running))
            Shimmer(text: activity).font(.subheadline)
            if turn.reconnecting { Text("reconnecting…").font(.footnote).foregroundStyle(SF.queueInk) }
        }
        .frame(minHeight: 34)
        .accessibilityElement(children: .combine)
    }

    // MARK: The message

    @ViewBuilder private var opening: some View {
        if run.movedFrom != nil {
            (Text("Moved\(turn.movedFromMachine.map { " from \($0)" } ?? "") to \(turn.machine.map { stores.fleet.workerName($0) } ?? "another machine")")
                + Text(run.resumeFromBranch.map { ", continuing from \($0)" } ?? ", starting over (no work had been pushed)"))
                .aside("arrow.left.arrow.right")
        } else if run.kind == .integrate {
            Text(integrated).aside("arrow.triangle.merge", tint: run.status == .failed ? SF.errInk : SF.muted)
        } else if run.kind != .agent {
            Text(run.task).aside(run.kind == .merge ? "arrow.triangle.merge" : run.kind == .pr ? "arrow.triangle.pull" : "arrow.counterclockwise")
        } else {
            bubble
        }
    }

    private var integrated: String {
        if let to = run.result?["integrated"]?["branch"]?.string { return "Added to the room on \(to)" }
        if run.status == .failed {
            let files = (run.result?["conflicts"]?.array ?? []).compactMap(\.string)
            return "Couldn’t add this to the room" + (files.isEmpty ? "" : ": it conflicts in \(files.joined(separator: ", "))")
        }
        return run.task.isEmpty ? "Adding to the room" : run.task
    }

    private var bubble: some View {
        // The thread's first message too: the header has its topic. A long one starts folded.
        let folds = first && run.foldable
        return VStack(alignment: .trailing, spacing: 7) {
            Text(run.task)
                .font(.body)
                .lineSpacing(3)
                .lineLimit(folds && !unfolded ? 7 : nil)
                .foregroundStyle(SF.inkInverse)
                .padding(.horizontal, 16)
                .padding(.vertical, 11)
                .background(SF.ink, in: UnevenRoundedRectangle(topLeadingRadius: 21, bottomLeadingRadius: 21, bottomTrailingRadius: 7, topTrailingRadius: 21, style: .continuous))
                .contentShape(.contextMenuPreview, RoundedRectangle(cornerRadius: 21, style: .continuous))
                .contextMenu {
                    Button("Copy", systemImage: "doc.on.doc") { Clipboard.copy(run.task) }
                    if !theirs { Button("Use in reply", systemImage: "arrowshape.turn.up.left") { controller.ask(run.task) } }
                }
                .padding(.leading, 44)
            if folds {
                Button(unfolded ? "Show less" : "Show the whole message") { withAnimation(.snappy) { unfolded.toggle() } }
                    .font(.footnote.weight(.medium)).foregroundStyle(SF.muted).buttonStyle(.plain).frame(minHeight: 30)
            }
            if !run.images.isEmpty { ImageStrip(images: run.images) }
            if waiting {
                HStack(spacing: 8) {
                    Text("Sends when this one finishes").font(.footnote).foregroundStyle(SF.muted).lineLimit(1)
                    if !theirs {
                        Button("Send now") { controller.sendNow() }.buttonStyle(PrimaryButtonStyle(compact: true))
                        Button("Cancel") { controller.cancel(run.id) }.buttonStyle(SecondaryButtonStyle(compact: true))
                    }
                }
            } else if !meta.isEmpty {
                Text(meta).font(.caption).foregroundStyle(SF.faint)
            }
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
        .padding(.bottom, 12)
    }

    private var meta: String {
        [run.parentID == nil ? run.createdAt.formatted(date: Calendar.current.isDateInToday(run.createdAt) ? .omitted : .abbreviated, time: .shortened) : nil,
         run.permissionMode.map { Format.permName($0) },
         run.effort.flatMap { $0.isEmpty ? nil : "\(Format.effortName(agent: run.agent, effort: $0)) effort" },
         run.parentID == nil && run.isolation == "checkout" ? "In place" : nil].compactMap { $0 }.joined(separator: " · ")
    }

    // MARK: Before it gets going

    @ViewBuilder private var setup: some View {
        let listed = turn.activity == "queued" && turn.machine == nil && !waiting ? controller.summary : nil
        if let start = run.startAt, run.isScheduled(now: stores.fleet.now) {
            VStack(alignment: .leading, spacing: 10) {
                Label("Starts \(Format.startTime(start, now: stores.fleet.now)), \(Format.until(start, now: stores.fleet.now)), on \(run.pinnedWorkerID.map { stores.fleet.workerName($0) } ?? "a machine with \(Format.repoLabel(run.repo))").", systemImage: "alarm")
                    .font(.subheadline).foregroundStyle(SF.muted)
                if !theirs {
                    HStack(spacing: 8) {
                        Button("Start now") { controller.startNow(run.id) }.buttonStyle(PrimaryButtonStyle(compact: true))
                        Button("Cancel it") { controller.cancel(run.id) }.buttonStyle(SecondaryButtonStyle(compact: true))
                    }
                }
            }
            .padding(.bottom, 8)
        } else if let busy = listed?.busy {
            BusyRow(block: busy)
        } else if let block = listed?.blocked {
            SuspendedRow(block: block)
        } else if !waiting, run.kind == .agent, (turn.activity == "queued" && turn.machine == nil) || (turn.machine != nil && (relocated || switched)) {
            SetupLine(turn: turn, relocated: relocated).padding(.bottom, 4)
        }
    }

    @ViewBuilder private func row(_ group: ItemGroup) -> some View {
        switch group {
        case .text(_, let text): MarkdownView(text: text).padding(.vertical, 6)
        case .tools(_, let tools): ToolGroupView(tools: tools, live: live)
        case .approval(let item):
            ApprovalCard(item: item, agent: run.agent, live: live, onChoose: theirs ? nil : { try await controller.choose($0, $1) })
        case .policy(let notice): PolicyNoticeRow(notice: notice)
        case .signedOut(let notice): SignedOutRow(notice: notice)
        case .note(let note): NoteRow(note: note)
        case .log(_, let lines): LogRow(lines: lines)
        }
    }

    // MARK: After it

    private var stats: String {
        guard let r = turn.result else { return "" }
        var parts: [String] = []
        if let ms = r.durationMs {
            let end = Date(timeIntervalSince1970: ms / 1000)
            parts.append(Format.duration(start: Date(timeIntervalSince1970: 0), end: end, now: end))
        }
        if let n = r.turns { parts.append(Format.plural(n, "turn")) }
        if let c = r.cost { parts.append(UsageFormat.usd(c)) } else if let t = r.tokens { parts.append("\(Format.shortCount(t)) tokens") }
        return parts.joined(separator: " · ")
    }

    @ViewBuilder private var footer: some View {
        let agentRun = run.kind == .agent || run.kind == .restore
        let canRestore = settled && !theirs && run.isolation == "worktree" && turn.hasSnapshot
        VStack(alignment: .leading, spacing: 8) {
            if let r = turn.result, !r.ok {
                Text("\(Format.agentName(run.agent)) reported an error\(!r.subtype.isEmpty && r.subtype != "error" ? " (\(r.subtype))" : "")").font(.footnote).foregroundStyle(SF.errInk)
            }
            HStack(spacing: 2) {
                if canRetry, !theirs {
                    Button("Try again", systemImage: "arrow.clockwise") { controller.retry(run) }.buttonStyle(PrimaryButtonStyle(compact: true)).padding(.trailing, 8)
                }
                Text(stats).font(.footnote).monospacedDigit().foregroundStyle(SF.faint).lineLimit(1)
                Spacer(minLength: 8)
                if agentRun {
                    if !turn.lastText.isEmpty { CopyButton(text: { turn.lastText }) }
                    Menu {
                        Button(theirs ? "Continue on my machine…" : "Fork from here…", systemImage: "arrow.triangle.branch") { controller.fork(turn) }
                        if canRestore { Button("Put files back to before this…", systemImage: "arrow.counterclockwise") { confirmingRestore = true } }
                        if turn.turnDiff != nil { Button("Review these changes", systemImage: "plus.forwardslash.minus") { controller.review = ReviewRequest(scope: run.id) } }
                    } label: {
                        Image(systemName: "ellipsis").font(.footnote.weight(.semibold)).foregroundStyle(SF.muted).frame(width: 40, height: 36).contentShape(Rectangle())
                    }
                    .accessibilityLabel("More for this message")
                    .accessibilityIdentifier("turn-menu")
                }
            }
        }
        .padding(.top, 4)
        .confirmationDialog("Put the files back to how they were before this message?", isPresented: $confirmingRestore, titleVisibility: .visible) {
            Button("Put them back", role: .destructive) { controller.restore(run.id) }
        } message: {
            Text("The conversation carries on from here.")
        }
    }
}

extension Text {
    /// A quiet line about the thread itself, with a symbol.
    fileprivate func aside(_ symbol: String, tint: Color = SF.muted) -> some View {
        Label { self } icon: { Image(systemName: symbol) }
            .font(.footnote)
            .foregroundStyle(tint)
            .frame(maxWidth: .infinity)
            .multilineTextAlignment(.center)
            .padding(.vertical, 6)
    }
}

/// "Started on Mac mini with Opus". Opens to the branch it's on and the exact command.
private struct SetupLine: View {
    var turn: Turn
    var relocated: Bool
    @Environment(Stores.self) private var stores
    @State private var open = false

    private var run: Run { turn.run }

    private var line: String {
        if turn.activity == "queued", turn.machine == nil {
            return "Waiting for \(run.pinnedWorkerID.map { stores.fleet.workerName($0) } ?? "\(run.movedFrom != nil ? "another" : "a") machine with \(Format.agentName(run.agent)) and \(Format.repoLabel(run.repo))")…"
        }
        // An agent that names no model in its first event says "", not nothing.
        let model = turn.sessionModel.flatMap { $0.isEmpty ? nil : $0 } ?? run.model
        if !relocated { return "Switched to \(Format.agentModel(run.agent, run.model))" }
        return "\(run.parentID != nil ? "Continued" : "Started") on \(stores.fleet.workerName(turn.machine)) with \(Format.agentModel(run.agent, model))"
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Button { withAnimation(.snappy(duration: 0.2)) { open.toggle() } } label: {
                HStack(spacing: 6) {
                    Text(line).multilineTextAlignment(.leading)
                    if turn.command != nil || turn.branch != nil {
                        Image(systemName: "chevron.right").font(.caption2.weight(.bold)).opacity(0.5).rotationEffect(.degrees(open ? 90 : 0))
                    }
                }
                .font(.footnote)
                .foregroundStyle(SF.muted)
                .frame(minHeight: 32)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .allowsHitTesting(turn.command != nil || turn.branch != nil)
            if open {
                VStack(alignment: .leading, spacing: 8) {
                    if let branch = turn.branch {
                        detail("Branch", branch)
                        if let ref = turn.startedFromRef, let commit = turn.startedFromCommit { detail("From", "\(ref) @ \(commit.prefix(7))") }
                    } else if let note = turn.workspaceNote { detail("Workspace", note) }
                    if let sha = turn.checkpoint { detail("Last pushed", String(sha.prefix(7))) }
                    if let command = turn.command { detail("Command", command) }
                }
                .padding(12)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SF.code, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                .transition(.opacity)
            }
        }
    }

    private func detail(_ name: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(name).font(.caption).foregroundStyle(SF.faint)
            Text(value).font(.mono(.caption)).foregroundStyle(SF.ink.opacity(0.85)).textSelection(.enabled)
        }
    }
}

private struct NoteRow: View {
    var note: Note

    private var color: Color { note.tone == .err ? SF.errInk : note.tone == .ok ? SF.okInk : SF.muted }

    var body: some View {
        Group {
            if let url = Format.safeLink(note.href) {
                Link(destination: url) { Text(note.text).underline().multilineTextAlignment(.leading) }
            } else {
                Text(note.text)
            }
        }
        .font(.subheadline)
        .foregroundStyle(color)
        .padding(.vertical, 5)
    }
}

private struct LogRow: View {
    var lines: [String]
    @State private var open = false

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Button { withAnimation(.snappy(duration: 0.2)) { open.toggle() } } label: {
                HStack(spacing: 6) {
                    Text("\(Format.plural(lines.count, "line")) of agent log")
                    Image(systemName: "chevron.right").font(.caption2.weight(.bold)).opacity(0.5).rotationEffect(.degrees(open ? 90 : 0))
                }
                .font(.footnote)
                .foregroundStyle(SF.muted)
                .frame(minHeight: 34)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            if open { OutputBlock(text: lines.joined(separator: "\n")) }
        }
    }
}

/// It waits because its agent is suspended on the machine that would run it: who did it, why, and Reactivate for org owners.
private struct SuspendedRow: View {
    var block: SuspendedBlock
    @Environment(Stores.self) private var stores
    @State private var busy = false

    var body: some View {
        let label = block.agentName ?? "\(Format.agentName(block.agent)) on \(block.machine)"
        VStack(alignment: .leading, spacing: 10) {
            Label(block.note, systemImage: "nosign").font(.subheadline).foregroundStyle(SF.ink)
            if let detail = block.detail { Text(detail).font(.footnote).foregroundStyle(SF.muted) }
            if let id = block.agentID {
                if stores.fleet.isOwner {
                    Button(busy ? "Reactivating…" : "Reactivate") {
                        busy = true
                        Task {
                            await stores.fleet.reactivate(agentID: id, name: label)
                            busy = false
                        }
                    }
                    .buttonStyle(PrimaryButtonStyle(compact: true))
                    .disabled(busy)
                } else {
                    Text("An org owner can reactivate it.").font(.footnote).foregroundStyle(SF.muted)
                }
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SF.errSoft.opacity(0.7), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .padding(.vertical, 5)
    }
}

/// It waits because every slot on the machine that would run it is taken: by which tasks, with a way to the one waiting on you.
private struct BusyRow: View {
    var block: BusyBlock
    @Environment(Stores.self) private var stores

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Label(block.note + " It starts when a slot frees up.", systemImage: "hourglass").font(.subheadline).foregroundStyle(SF.muted)
            ForEach(block.holders.filter(\.waitingOnYou)) { h in
                Button("Answer “\(h.title)”") { stores.open(h.taskID) }.buttonStyle(SecondaryButtonStyle(compact: true)).lineLimit(1)
            }
        }
        .padding(.vertical, 5)
    }
}

/// It went back in the queue because its agent is signed out.
private struct SignedOutRow: View {
    var notice: SignedOutNotice

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Label(notice.note, systemImage: "key.fill").font(.subheadline).foregroundStyle(SF.ink)
            SignInActions(target: notice.target)
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SF.queueSoft, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .padding(.vertical, 5)
    }
}

/// What a turn changed: the files with their stats, each one a way into the review.
struct ChangesCard: View {
    var set: DiffSet
    var onOpen: (String?) -> Void
    @State private var all = false

    private let shown = 5

    var body: some View {
        let files = all ? set.files : Array(set.files.prefix(shown))
        let hidden = set.files.count - files.count
        VStack(spacing: 0) {
            Button { onOpen(nil) } label: {
                HStack(spacing: 10) {
                    Text("\(Format.plural(set.fileCount, "file")) changed").font(.subheadline.weight(.semibold)).foregroundStyle(SF.ink)
                    DiffStatView(add: set.additions, del: set.deletions)
                    Spacer(minLength: 4)
                    Text("Review").font(.subheadline.weight(.medium)).foregroundStyle(SF.ink)
                    Image(systemName: "chevron.right").font(.caption.weight(.bold)).foregroundStyle(SF.faint)
                }
                .padding(.horizontal, 14)
                .frame(minHeight: 48)
            }
            .buttonStyle(RowButtonStyle())
            .accessibilityIdentifier("review")
            Rectangle().fill(SF.border).frame(height: 1)
            ForEach(files) { f in
                Button { onOpen(f.path) } label: { FileRow(file: f).padding(.horizontal, 14).frame(minHeight: 40) }.buttonStyle(RowButtonStyle())
            }
            if hidden > 0 {
                Button { withAnimation(.snappy) { all = true } } label: {
                    Text("Show \(Format.plural(hidden, "more file", "more files"))").font(.footnote).foregroundStyle(SF.muted).frame(maxWidth: .infinity, minHeight: 40, alignment: .leading).padding(.horizontal, 14)
                }
                .buttonStyle(RowButtonStyle())
            }
            if let upstream = set.caughtUpUpstream, let commits = set.caughtUpCommits {
                Text("Also caught up with \(upstream) (\(Format.plural(commits, "commit"))), not counted above.")
                    .font(.caption).foregroundStyle(SF.muted).frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 14).padding(.vertical, 10)
            }
        }
        .padding(.bottom, 3)
        .background(SF.card)
        .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).strokeBorder(SF.border))
    }
}

/// `src/checkout/` in grey, `PayButton.tsx` in ink: the name is what you look for, so it's never cut.
struct FileRow: View {
    var file: DiffFile

    var body: some View {
        let parts = Format.splitPath(file.path)
        HStack(spacing: 9) {
            FileStatusIcon(status: file.status)
            (Text(parts.dir).foregroundStyle(SF.muted) + Text(parts.name).foregroundStyle(SF.ink))
                .font(.mono(.footnote))
                .lineLimit(1)
                .truncationMode(.head)
            Spacer(minLength: 6)
            DiffStatView(add: file.additions, del: file.deletions, style: .caption)
        }
        .accessibilityElement(children: .combine)
    }
}
