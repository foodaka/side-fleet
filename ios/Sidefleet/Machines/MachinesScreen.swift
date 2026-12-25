import SidefleetKit
import SwiftUI

/// Your machines: whether they're up, how busy they are and what they're running.
struct MachinesScreen: View {
    @Environment(Stores.self) private var stores
    @State private var adding = false

    private var fleet: FleetStore { stores.fleet }

    /// Yours first, then teammates' (which only run their owner's tasks).
    private var sorted: [Worker] {
        fleet.workers.sorted { a, b in
            if a.mine != b.mine { return a.mine }
            if a.online != b.online { return a.online }
            return a.displayName.localizedCaseInsensitiveCompare(b.displayName) == .orderedAscending
        }
    }

    private var summary: String {
        let slots = fleet.online.reduce(0) { $0 + ($1.capabilities.slots?.parallel ?? 0) }
        return "\(fleet.online.count) of \(fleet.workers.count) online, \(fleet.running) of \(Format.plural(slots, "slot")) busy"
    }

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 14) {
                if fleet.conn == .unreachable, fleet.loaded { ConnectionRow().padding(.horizontal, -SF.margin) }
                if !fleet.loaded {
                    if fleet.conn == .unreachable { UnreachableView().padding(.top, 60) } else { ForEach(0..<3, id: \.self) { _ in SkeletonBar(height: 170) } }
                } else {
                    if !sorted.isEmpty { Text(summary).font(.subheadline).foregroundStyle(SF.muted).monospacedDigit() }
                    PendingMachines()
                    ForEach(SignInRules.targets(in: fleet.workers)) { SignedOutBanner(target: $0) }
                    if sorted.isEmpty {
                        VStack(alignment: .leading, spacing: 18) {
                            Text("Connect your first machine").font(.title2.weight(.semibold))
                            Text("Any Mac or Linux box with Claude Code, Codex, opencode or Antigravity set up. It connects out to your control plane; nothing connects in.").foregroundStyle(SF.muted)
                            AddMachineSteps()
                        }
                        .padding(.top, 8)
                    }
                    ForEach(sorted) { MachineCard(worker: $0) }
                }
            }
            .padding(.horizontal, SF.margin)
            .padding(.bottom, 24)
            .animation(.snappy, value: sorted.map(\.id))
        }
        .background(SF.background.ignoresSafeArea())
        .navigationTitle("Machines")
        .toolbar { ToolbarItem(placement: .topBarTrailing) { Button("Add a machine", systemImage: "plus") { adding = true }.accessibilityIdentifier("add-machine") } }
        .refreshable { await fleet.refresh() }
        .sheet(isPresented: $adding) { AddMachineSheet() }
    }
}

private struct MachineCard: View {
    var worker: Worker
    @Environment(Stores.self) private var stores
    @State private var open = false
    @State private var removing = false

    private var fleet: FleetStore { stores.fleet }
    private var c: Capabilities { worker.capabilities }
    private var tasks: [RunSummary] { fleet.runs.filter { $0.threadStatus == .running && $0.latestWorkerID == worker.id } }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            head
            if worker.online, let s = c.system { gauges(s) }
            if worker.online, let slots = c.slots { slotRow(slots) }
            if open { details.transition(.opacity) }
            Button { withAnimation(.snappy(duration: 0.25)) { open.toggle() } } label: {
                HStack(spacing: 5) {
                    Text(open ? "Less" : "Agents, repos and build")
                    Image(systemName: "chevron.down").font(.caption2.weight(.bold)).opacity(0.6).rotationEffect(.degrees(open ? 180 : 0))
                }
                .font(.footnote.weight(.medium)).foregroundStyle(SF.muted).frame(maxWidth: .infinity, minHeight: 34, alignment: .leading).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        }
        .padding(.horizontal, 16)
        .padding(.top, 16)
        .padding(.bottom, 8)
        .card(cornerRadius: 20)
        .contextMenu {
            Button("Copy name", systemImage: "doc.on.doc") { Clipboard.copy(worker.displayName) }
            if fleet.canUpdate(worker), worker.online, !worker.updateRequested { Button("Update Sidefleet", systemImage: "arrow.down.circle") { Task { await fleet.requestUpdate(worker) } } }
            if !worker.online, fleet.canRemove(worker) { Button("Remove…", systemImage: "trash", role: .destructive) { removing = true } }
        }
        .confirmationDialog("Remove \(worker.displayName)?", isPresented: $removing, titleVisibility: .visible) {
            Button("Remove", role: .destructive) { Task { await fleet.remove(worker) } }
        } message: {
            Text("It reappears if it connects again; revoke its token to keep it out.")
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("machine-\(worker.id)")
    }

    private var head: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            StatusDot(status: worker.online ? .online : .offline, size: 9).alignmentGuide(.firstTextBaseline) { $0[.bottom] + 1 }
            VStack(alignment: .leading, spacing: 2) {
                Text(worker.displayName).font(.headline).foregroundStyle(SF.ink)
                Text(worker.online
                    ? [c.os == "macos" ? "macOS" : c.os == "linux" ? "Linux" : c.os, c.system.map { "up \(Format.uptime($0.uptimeSecs))" }].compactMap { $0 }.joined(separator: ", ")
                    : "Last seen \(Format.rel(worker.lastHeartbeatAt, now: fleet.now))")
                    .font(.footnote).foregroundStyle(SF.muted)
            }
            Spacer(minLength: 4)
            if fleet.multi, let owner = worker.owner {
                HStack(spacing: 5) {
                    Avatar(login: owner.login, size: 16)
                    Text(worker.mine ? "Yours" : "@\(owner.login)")
                }
                .font(.footnote).foregroundStyle(SF.muted)
            }
        }
    }

    private func gauges(_ s: SystemStats) -> some View {
        HStack(alignment: .top, spacing: 18) {
            Gauge(label: "CPU", value: "\(Int(s.cpuPercent.rounded()))%", percent: Int(s.cpuPercent.rounded()))
            Gauge(label: "Memory", value: String(format: "%.0f/%.0f GB", s.memUsedMB / 1024, s.memTotalMB / 1024), percent: Format.pct(s.memUsedMB, s.memTotalMB))
            Gauge(label: "Disk", value: "\(Int(s.diskFreeGB.rounded())) GB free", percent: Format.pct(s.diskTotalGB - s.diskFreeGB, s.diskTotalGB))
        }
    }

    private func slotRow(_ slots: Slots) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 5) {
                ForEach(0..<max(slots.parallel, 1), id: \.self) { i in
                    Group { if i < tasks.count { BusyStripes() } else { SF.fill } }.frame(height: 7).clipShape(Capsule())
                }
            }
            .accessibilityElement()
            .accessibilityLabel("\(tasks.count) of \(Format.plural(slots.parallel, "task slot")) busy")
            ForEach(tasks) { t in
                Button { stores.open(t.id) } label: {
                    HStack(spacing: 9) {
                        StatusDot(status: t.pendingApprovals > 0 ? .waiting : .run(.running), size: 7)
                        Text(fleet.topic(t.run).asTitle).font(.subheadline).foregroundStyle(SF.ink).lineLimit(1)
                        Spacer(minLength: 6)
                        LiveText { now in Text(Format.duration(start: t.run.startedAt, now: now)).font(.footnote).monospacedDigit().foregroundStyle(SF.muted) }
                        Image(systemName: "chevron.right").font(.caption2.weight(.bold)).foregroundStyle(SF.faint)
                    }
                    .frame(minHeight: 32)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
    }

    private var details: some View {
        VStack(alignment: .leading, spacing: 11) {
            Rectangle().fill(SF.border).frame(height: 1)
            if let agents = c.agents {
                ForEach(AgentID.allCases) { id in if let a = agents[id] { agent(id, a) } }
            }
            ForEach(worker.limitedUntil.filter { $0.value > fleet.now }.sorted { $0.key < $1.key }, id: \.key) { key, until in
                Label("\(Format.limitedAgentName(key)): usage limit until \(Format.limitClock(until, now: fleet.now))", systemImage: "hourglass").font(.footnote).foregroundStyle(SF.queueInk)
            }
            Text(c.repos.isEmpty ? "No git checkouts found" : c.repos.prefix(6).map { ProjectIcon.name($0.key) }.joined(separator: ", ") + (c.repos.count > 6 ? " and \(c.repos.count - 6) more" : ""))
                .font(.footnote).foregroundStyle(SF.muted)
            HStack {
                let build = Format.parseBuild(c.version)
                Text(build.sha.isEmpty ? "Version unknown" : "Sidefleet \(build.version), \(build.sha.prefix(7))").font(.footnote).foregroundStyle(SF.faint)
                Spacer()
                if worker.updateRequested {
                    Text("Updating when idle").font(.footnote).foregroundStyle(SF.runInk)
                } else if worker.online, worker.outdated, fleet.canUpdate(worker) {
                    Button("Update") { Task { await fleet.requestUpdate(worker) } }.buttonStyle(SecondaryButtonStyle(compact: true))
                } else if !worker.online, fleet.canRemove(worker) {
                    Button("Remove…") { removing = true }.buttonStyle(SecondaryButtonStyle(tint: SF.errInk, compact: true))
                }
            }
        }
    }

    private func agent(_ id: AgentID, _ a: AgentCapability) -> some View {
        let out = worker.isSignedOut(id) || a.signedIn == false || (id == .opencode && (a.modelsTotal ?? 0) == 0)
        return HStack(spacing: 9) {
            AgentIcon(agent: id, size: 16).foregroundStyle(SF.ink)
            Text(Format.agentName(id)).font(.subheadline).foregroundStyle(SF.ink)
            Text(a.version).font(.footnote).monospacedDigit().foregroundStyle(SF.faint)
            Spacer(minLength: 4)
            if out {
                Text(id == .opencode ? "No provider" : "Signed out").font(.footnote.weight(.medium)).foregroundStyle(SF.queueInk)
            } else {
                Image(systemName: "checkmark").font(.footnote.weight(.semibold)).foregroundStyle(SF.ok).accessibilityLabel("Ready")
            }
        }
    }
}

private struct Gauge: View {
    var label: String
    var value: String
    var percent: Int

    private var tone: Color { percent >= 90 ? SF.err : percent >= 75 ? SF.queue : SF.ink.opacity(0.75) }

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            Text(label).font(.caption).foregroundStyle(SF.muted)
            Text(value).font(.footnote.weight(.semibold)).monospacedDigit().foregroundStyle(SF.ink).lineLimit(1).minimumScaleFactor(0.75).contentTransition(.numericText())
            GeometryReader { g in
                ZStack(alignment: .leading) {
                    Capsule().fill(SF.fill)
                    Capsule().fill(tone).frame(width: g.size.width * CGFloat(min(100, max(percent, 3))) / 100)
                }
            }
            .frame(height: 5)
        }
        .animation(.easeOut(duration: 0.6), value: percent)
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(label): \(value)")
    }
}

// MARK: Letting machines in

/// Machines that ran `sidefleet connect` without a token and wait to be let in. Hosted, a request belongs
/// to no org until someone enters the code its terminal shows, so it is found by that, never approved unseen.
private struct PendingMachines: View {
    @Environment(Stores.self) private var stores
    @State private var found: [Enrollment] = []
    @State private var code = ""
    @State private var busy: String?

    private var fleet: FleetStore { stores.fleet }
    private var items: [Enrollment] { found + fleet.pending.filter { p in !found.contains { $0.id == p.id } } }

    var body: some View {
        ForEach(items) { row($0) }
        if fleet.setup?.hosted == true {
            HStack(spacing: 10) {
                TextField("Code from a machine", text: $code)
                    .font(.mono(.body)).textInputAutocapitalization(.characters).autocorrectionDisabled().submitLabel(.go).onSubmit(find)
                Button("Find", action: find).buttonStyle(SecondaryButtonStyle(compact: true)).disabled(code.trimmingCharacters(in: .whitespaces).isEmpty || busy != nil)
            }
            .padding(.leading, 16).padding(.trailing, 8).frame(minHeight: 50).card(cornerRadius: 16)
        }
    }

    private func row(_ e: Enrollment) -> some View {
        VStack(alignment: .leading, spacing: 13) {
            VStack(alignment: .leading, spacing: 3) {
                Text("\(e.machineName) wants to join").font(.headline)
                Text([e.os, e.hostname, Format.plural(e.repoCount, "repo"), "expires in \(Format.minutesLeft(e.expiresAt, now: fleet.now)) min"].filter { !$0.isEmpty }.joined(separator: ", ")).font(.footnote).foregroundStyle(SF.muted)
            }
            HStack {
                Text("Its terminal shows").font(.subheadline).foregroundStyle(SF.muted)
                Spacer()
                Text(e.code).font(.mono(.title3, .bold)).kerning(1.5).textSelection(.enabled)
            }
            HStack(spacing: 8) {
                Button("Let it in") { decide(e, true) }.buttonStyle(PrimaryButtonStyle(wide: true)).accessibilityIdentifier("let-in")
                Button("Turn away") { decide(e, false) }.buttonStyle(SecondaryButtonStyle(wide: true))
            }
            .disabled(busy == e.id)
        }
        .padding(16)
        .background(SF.card, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 20, style: .continuous).strokeBorder(SF.queue.opacity(0.45)))
    }

    private func find() {
        let c = code.trimmingCharacters(in: .whitespaces)
        guard !c.isEmpty else { return }
        busy = "find"
        Task {
            do {
                let e = try await fleet.api.lookupEnrollment(code: c)
                found = [e] + found.filter { $0.id != e.id }
                code = ""
            } catch { stores.toasts.error("No machine with that code", error) }
            busy = nil
        }
    }

    private func decide(_ e: Enrollment, _ approve: Bool) {
        busy = e.id
        Task {
            do {
                try await fleet.api.decideEnrollment(e.id, code: e.code, approve: approve)
                found.removeAll { $0.id == e.id }
                approve ? Haptics.success() : Haptics.warning()
                stores.toasts.show(approve ? "\(e.machineName) is in" : "\(e.machineName) turned away", detail: approve ? "It shows up here with its first heartbeat." : nil)
                await fleet.refresh()
            } catch { stores.toasts.error(approve ? "Could not let it in" : "Could not turn it away", error) }
            busy = nil
        }
    }
}

struct AddMachineSheet: View {
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 18) {
                    Text("Any Mac or Linux box with a coding agent set up. It connects out to your control plane; nothing connects in.").foregroundStyle(SF.muted)
                    AddMachineSteps()
                }
                .padding(20)
            }
            .background(SF.background.ignoresSafeArea())
            .navigationTitle("Add a machine")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
    }
}

/// You're holding a phone and the commands go on a computer, so they can be shared as well as copied.
struct AddMachineSteps: View {
    @Environment(Stores.self) private var stores
    @State private var agent = false

    private static let install = "curl -fsSL https://raw.githubusercontent.com/foodaka/side-fleet/main/install.sh | sh"
    private var origin: String { stores.controlURL?.absoluteString.trimmingCharacters(in: CharacterSet(charactersIn: "/")) ?? "" }
    private var token: String? { stores.fleet.setup.flatMap { $0.workerToken.isEmpty ? nil : $0.workerToken } }

    private func connect(_ t: String?) -> String { "sidefleet connect --control \(origin)" + (t.map { " --token \($0)" } ?? "") }

    private func prompt(_ t: String?) -> String {
        let start = "Read \(origin)/connect.md and follow it to connect this machine to Sidefleet. Control plane: \(origin). "
        return start + (t.map { "Worker token: \($0) (keep it out of logs and your summary)." } ?? "There is no token: run connect without --token and tell me the code it prints so I can approve it on the Machines page.")
    }

    var body: some View {
        let masked = token.map { String($0.prefix(4)) + "••••••••" }
        VStack(alignment: .leading, spacing: 18) {
            Picker("How to set it up", selection: $agent) {
                Text("In a terminal").tag(false)
                Text("Ask an agent").tag(true)
            }
            .pickerStyle(.segmented)
            if agent {
                Text("Give this to Claude Code or Codex on that machine. It does the install and connects for you.")
                CommandBlock(shown: prompt(masked), copy: prompt(token), label: "Copy prompt")
            } else {
                step(1, "Install Sidefleet on that machine. No sudo; one binary in ~/.local/bin.")
                CommandBlock(shown: Self.install)
                step(2, "Connect it. It finds your agents and git checkouts, and stays connected after a reboot." + (token == nil ? " It prints a code to let it in with." : ""))
                CommandBlock(shown: connect(masked), copy: connect(token))
            }
            ShareLink(item: agent ? prompt(token) : Self.install + "\n" + connect(token)) { Label("Send to your computer", systemImage: "square.and.arrow.up") }
                .buttonStyle(SecondaryButtonStyle(wide: true))
            if token != nil { Text("It holds a token that lets a machine join, so send it only to yourself.").font(.footnote).foregroundStyle(SF.muted) }
        }
        .font(.subheadline)
        .foregroundStyle(SF.ink)
    }

    private func step(_ n: Int, _ text: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Text("\(n)").font(.footnote.weight(.bold)).foregroundStyle(SF.inkInverse).frame(width: 22, height: 22).background(SF.ink, in: Circle())
            Text(text)
        }
    }
}
