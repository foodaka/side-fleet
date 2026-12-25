import SidefleetKit
import SwiftUI

/// The thread's pull request, at its end: where the branch goes, what GitHub says about it (checks, review,
/// conflicts) and the one thing to do next, with the rest in a menu.
struct PRCard: View {
    var controller: ThreadController
    @Environment(\.openURL) private var openURL
    @AppStorage("sidefleet_merge_method") private var methodRaw = MergeMethod.squash.rawValue
    @State private var confirming: MergeMethod?

    private enum Action { case view, push, open, merge }

    private var thread: ThreadStore { controller.thread }
    private var pr: PullRequest? { controller.pr }
    private var branch: String { thread.branch ?? "" }
    private var machine: String { controller.machineName }
    private var pushing: Bool { controller.openingPR || (thread.live && thread.current?.kind == .pr) }
    private var merging: Bool { thread.live && thread.current?.kind == .merge }
    private var busy: Bool { thread.live && !pushing && !merging }
    private var method: MergeMethod { MergeMethod(rawValue: methodRaw) ?? .squash }
    private var base: String { pr?.base ?? "the default branch" }

    /// Ready to merge as far as GitHub has told us: branch protection still has the last word.
    private var ready: Bool {
        guard let pr, pr.isOpen, !pr.draft, !pr.conflicts, pr.review != "changes_requested" else { return false }
        return (pr.checks?.failed ?? 0) == 0 && (pr.checks?.pending ?? 0) == 0
    }

    private var action: Action {
        if controller.theirs || pr?.state == "merged" { return .view }
        // Nothing new to push and not ready to merge: what's left is on GitHub.
        if pr?.isOpen == true { return thread.unpushed ? .push : ready && controller.canManagePRs ? .merge : .view }
        return .open
    }

    /// Why the action can't run now, said rather than left to a greyed-out button.
    private var blocked: String? {
        if (action == .view && pr?.isOpen != true) || pushing || merging { return nil }
        if !controller.machineOnline { return "\(machine) is offline, so it can’t push or merge. It will once it’s back." }
        return busy ? "Waiting for the agent to finish." : nil
    }

    private var note: String? {
        if let blocked, action != .view { return blocked }
        if pr?.state == "merged" { return "The branch is still on \(machine)." }
        if pr?.isOpen == true, thread.unpushed, ready, controller.canManagePRs { return "The agent changed files since the last push: push them, then merge." }
        return nil
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(alignment: .top, spacing: 12) {
                Image(systemName: pr?.symbol ?? "arrow.triangle.branch")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(pr?.ink ?? SF.muted)
                    .frame(width: 34, height: 34)
                    .background(pr?.soft ?? SF.fill, in: Circle())
                titles
                Spacer(minLength: 0)
                menu
            }
            if !facts.isEmpty { VStack(alignment: .leading, spacing: 10) { ForEach(facts) { fact($0) } } }
            primary
            if let note { Text(note).font(.footnote).foregroundStyle(SF.muted) }
        }
        .padding(16)
        .card(cornerRadius: 20)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Pull request")
        .confirmationDialog(confirming.map { "\($0.title) #\(pr?.number ?? 0) into \(base)?" } ?? "", isPresented: Binding(get: { confirming != nil }, set: { if !$0 { confirming = nil } }), titleVisibility: .visible, presenting: confirming) { m in
            Button(m.title) {
                methodRaw = m.rawValue
                controller.merge(m)
            }
        } message: { _ in
            Text("On GitHub, from \(machine), if its last commit is still the one pushed from here.")
        }
    }

    @ViewBuilder private var titles: some View {
        VStack(alignment: .leading, spacing: 4) {
            if let pr {
                Text(pr.title ?? "Pull request #\(pr.number)").font(.subheadline.weight(.semibold)).foregroundStyle(SF.ink).lineLimit(2)
                HStack(spacing: 6) {
                    Text("#\(pr.number)").monospacedDigit()
                    Text(pr.stateLabel).fontWeight(.medium).foregroundStyle(pr.ink).padding(.horizontal, 7).padding(.vertical, 1).background(pr.soft, in: Capsule())
                    Text("into \(pr.base ?? "base")").lineLimit(1)
                }
                .font(.footnote)
                .foregroundStyle(SF.muted)
            } else {
                Text("Ready for a pull request").font(.subheadline.weight(.semibold)).foregroundStyle(SF.ink)
                Text("The changes are on a branch in \(Format.repoLabel(controller.root?.repo)) on \(machine).").font(.footnote).foregroundStyle(SF.muted)
            }
        }
    }

    private struct Fact: Identifiable {
        var icon: String
        var tint: Color
        var text: String
        var link: (title: String, run: () -> Void)?
        var id: String { text }
    }

    private var facts: [Fact] {
        guard let pr, pr.isOpen else { return [] }
        var out: [Fact] = []
        let theirs = controller.theirs
        if let c = pr.checks {
            let names = c.failing.map(\.name).joined(separator: ", ")
            let ask = "The checks failed on pull request #\(pr.number)\(names.isEmpty ? "" : " (\(names))"). Find out why and fix it."
            out.append(Fact(icon: c.failed > 0 ? "xmark.circle.fill" : c.pending > 0 ? "clock.fill" : "checkmark.circle.fill", tint: c.failed > 0 ? SF.err : c.pending > 0 ? SF.queue : SF.ok,
                            text: c.summary, link: c.failed > 0 && !theirs ? ("Ask to fix", { controller.ask(ask) }) : nil))
        }
        switch pr.review {
        case "approved": out.append(Fact(icon: "person.crop.circle.badge.checkmark", tint: SF.ok, text: "Approved"))
        case "changes_requested":
            out.append(Fact(icon: "person.crop.circle.badge.exclamationmark", tint: SF.queue, text: "Changes requested", link: ("Read", { if let u = URL(string: pr.url) { openURL(u) } })))
        case "review_required": out.append(Fact(icon: "eye", tint: SF.muted, text: "Waiting for a review"))
        default: break
        }
        if pr.conflicts {
            let ask = "Pull request #\(pr.number) conflicts with \(base). Merge \(base) into this branch and resolve the conflicts."
            out.append(Fact(icon: "exclamationmark.triangle.fill", tint: SF.err, text: "Conflicts with \(base)", link: theirs ? nil : ("Ask to fix", { controller.ask(ask) })))
        }
        return out
    }

    private func fact(_ f: Fact) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 9) {
            Image(systemName: f.icon).foregroundStyle(f.tint).accessibilityHidden(true)
            Text(f.text).foregroundStyle(SF.ink.opacity(0.88)).frame(maxWidth: .infinity, alignment: .leading)
            if let link = f.link { Button(link.title, action: link.run).fontWeight(.semibold).foregroundStyle(SF.ink).buttonStyle(.plain) }
        }
        .font(.footnote)
    }

    @ViewBuilder private var primary: some View {
        let running = pushing || merging
        switch action {
        case .view:
            if let pr, let url = URL(string: pr.url) { Button("View on GitHub") { openURL(url) }.buttonStyle(SecondaryButtonStyle(wide: true)) }
        case .merge:
            Button(merging ? "Merging…" : method.title) { confirming = method }
                .buttonStyle(PrimaryButtonStyle(tint: Color(rgb: 0x13834b), foreground: .white, wide: true))
                .disabled(running || blocked != nil)
        case .push, .open:
            let title = pushing ? (pr?.isOpen == true ? "Pushing…" : "Opening…") : action == .push ? "Push changes…" : pr?.state == "closed" ? "Open a new one…" : "Open pull request…"
            Button(title) { controller.prSheet = true }
                .buttonStyle(PrimaryButtonStyle(wide: true))
                .disabled(running || blocked != nil)
                .accessibilityIdentifier("open-pr")
        }
    }

    private var menu: some View {
        Menu {
            if let pr {
                if pr.isOpen, !controller.theirs {
                    if action != .push { Button("Push changes…", systemImage: "arrow.up") { controller.prSheet = true }.disabled(blocked != nil) }
                    let off = !controller.canManagePRs ? "Update Sidefleet on \(machine) to merge from here" : blocked ?? (thread.unpushed ? "Push the new changes first" : nil)
                    Section(off ?? "") {
                        ForEach(MergeMethod.allCases, id: \.self) { m in Button(m.title, systemImage: "arrow.triangle.merge") { confirming = m }.disabled(off != nil) }
                    }
                    Button("Check status now", systemImage: "arrow.clockwise") { controller.checkPR() }
                }
                if let url = URL(string: pr.url) {
                    Button("View on GitHub", systemImage: "arrow.up.right.square") { openURL(url) }
                    ShareLink(item: url)
                }
            } else {
                Button("Copy branch", systemImage: "doc.on.doc") { Clipboard.copy(branch) }
            }
            Button("Hide this card", systemImage: "eye.slash") { controller.dismissPR() }
        } label: {
            Image(systemName: "ellipsis").font(.body.weight(.medium)).foregroundStyle(SF.muted).frame(width: 36, height: 34).contentShape(Rectangle())
        }
        .accessibilityLabel("More pull request actions")
    }
}

/// Before opening a pull request or pushing to one: which changed files go in, and for a new one its title
/// and description (or the agent writes them) and whether it's a draft.
struct PRSheet: View {
    var controller: ThreadController
    @Environment(\.dismiss) private var dismiss
    @State private var picked: Set<String> = []
    @State private var title = ""
    @State private var text = ""
    @State private var draft = false
    @State private var busy = false

    private var number: Int? { controller.pr?.isOpen == true ? controller.pr?.number : nil }
    private var opening: Bool { number == nil }
    private var files: [DiffFile] { controller.thread.changes?.files ?? [] }
    private var unlisted: Int { max(0, (controller.thread.changes?.fileCount ?? 0) - files.count) }
    private var agent: String { Format.agentName(controller.thread.latest?.agent) }
    private var canManage: Bool { controller.canManagePRs }

    private func submit() {
        busy = true
        Task {
            var o = PROptions(exclude: files.map(\.path).filter { !picked.contains($0) })
            if opening {
                o.title = title
                o.body = text
                o.draft = draft
            }
            if await controller.openPR(o) { dismiss() }
            busy = false
        }
    }

    var body: some View {
        NavigationStack {
            Form {
                if opening {
                    Section {
                        TextField(canManage ? "Title: leave empty and \(agent) writes it" : "Title: leave empty to use the task", text: $title, axis: .vertical).lineLimit(1...3)
                        TextField(canManage ? "Description: leave empty and \(agent) writes it" : "Description (optional)", text: $text, axis: .vertical).lineLimit(3...10)
                        Toggle("Open as a draft", isOn: $draft).tint(SF.ok).disabled(!canManage)
                    }
                }
                if !files.isEmpty {
                    Section {
                        ForEach(files) { f in
                            Button {
                                Haptics.select()
                                if picked.remove(f.path) == nil { picked.insert(f.path) }
                            } label: {
                                HStack(spacing: 10) {
                                    Image(systemName: picked.contains(f.path) ? "checkmark.circle.fill" : "circle").font(.title3).foregroundStyle(picked.contains(f.path) ? SF.ink : SF.faint)
                                    FileRow(file: f).opacity(picked.contains(f.path) ? 1 : 0.5)
                                }
                            }
                            .disabled(!canManage)
                            .accessibilityAddTraits(picked.contains(f.path) ? .isSelected : [])
                        }
                    } header: {
                        HStack {
                            Text("\(picked.count) of \(Format.plural(files.count, "file"))").monospacedDigit()
                            Spacer()
                            if canManage { Button(picked.count == files.count ? "None" : "All") { picked = picked.count == files.count ? [] : Set(files.map(\.path)) }.font(.footnote) }
                        }
                        .textCase(nil)
                    } footer: {
                        Text(!canManage ? "Update Sidefleet on \(controller.machineName) to leave files out; everything changed goes in."
                            : (unlisted > 0 ? "\(Format.plural(unlisted, "more changed file")) not listed here go in too. " : "") + "Files you leave out stay in the worktree, uncommitted. Files already pushed to the branch stay in it.")
                    }
                }
            }
            .ground()
            .navigationTitle(opening ? "Open a pull request" : "Push to #\(number ?? 0)")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(busy ? "Starting…" : opening ? "Open" : "Push", action: submit)
                        .disabled(busy || (opening && !files.isEmpty && picked.isEmpty && unlisted == 0))
                }
            }
        }
        .onAppear { picked = Set(files.map(\.path)) }
    }
}
