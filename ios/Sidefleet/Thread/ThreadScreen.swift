import SidefleetKit
import SwiftUI

/// A thread: its topic and where it runs, the conversation, and the box to reply in.
struct ThreadScreen: View {
    var runID: String
    @Environment(Stores.self) private var stores
    @State private var controller: ThreadController?
    /// Another tab or a thread pushed over this one leaves it alive but let go of; `open` picks it up again.
    private var onScreen: Bool { stores.openThreadID == runID }

    var body: some View {
        Group {
            if let controller {
                ThreadContent(controller: controller)
            } else {
                Color.clear
            }
        }
        .background(SF.background.ignoresSafeArea())
        .toolbar(.hidden, for: .tabBar)
        .navigationBarTitleDisplayMode(.inline)
        .task {
            if controller == nil { controller = ThreadController(id: runID, stores: stores) }
            await controller?.open()
        }
        .onDisappear { controller?.leave() }
        // Back from the background: pick the streams up, and what was said meanwhile.
        .onChange(of: stores.returns) { _, _ in
            guard onScreen else { return }
            controller?.thread.reconnect()
            Task { await controller?.catchUp() }
        }
        .onChange(of: controller?.summary?.followUps) { _, _ in if onScreen { Task { await controller?.catchUp() } } }
        .onChange(of: stores.appActive) { _, active in if !active { controller?.saveDraft() } }
    }
}

private struct ThreadContent: View {
    @Bindable var controller: ThreadController
    @Environment(Stores.self) private var stores
    @Environment(\.dismiss) private var dismiss
    /// The topic has scrolled under the bar, so the bar says it.
    @State private var titleHidden = false

    private var thread: ThreadStore { controller.thread }

    var body: some View {
        Group {
            if thread.missing {
                ContentUnavailableView("This task isn’t here", systemImage: "questionmark.folder", description: Text("It may have been deleted, or belong to another org."))
            } else if let error = thread.error, thread.turns.isEmpty {
                ContentUnavailableView {
                    Label("Couldn’t load it", systemImage: "wifi.exclamationmark")
                } description: {
                    Text(error)
                } actions: {
                    Button("Try again") { Task { await controller.open() } }.buttonStyle(PrimaryButtonStyle())
                }
            } else {
                Conversation(controller: controller, titleHidden: $titleHidden)
                    .safeAreaInset(edge: .bottom, spacing: 0) { bottomBar.modifier(StopQuestion(controller: controller)) }
            }
        }
        .toolbar { toolbar }
        .fullScreenCover(item: $controller.review) { r in ReviewScreen(controller: controller, request: r).environment(stores) }
        .sheet(item: $controller.forking) { ForkSheet(request: $0) }
        .sheet(isPresented: $controller.prSheet) { PRSheet(controller: controller) }
        .threadSheets($controller.sheets)
        .onChange(of: thread.latest?.agent) { _, _ in controller.reply.syncFromThread() }
    }

    @ViewBuilder private var bottomBar: some View {
        if let root = controller.root {
            if controller.theirs { TeammateBar(controller: controller, root: root) } else { ReplyComposer(controller: controller) }
        }
    }

    @ToolbarContentBuilder private var toolbar: some ToolbarContent {
        // Only once there is a title to show: the bar keeps the size it first measured, and a title that
        // arrived later stayed blank.
        if titleHidden, !controller.title.isEmpty { ToolbarItem(placement: .principal) {
            VStack(spacing: 0) {
                Text(controller.title.asTitle).font(.subheadline.weight(.semibold)).foregroundStyle(SF.ink).lineLimit(1)
                if let run = thread.current { NavStatus(run: run, held: thread.held) }
            }
            .id(controller.title)
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("nav-title")
        } }
        ToolbarItemGroup(placement: .topBarTrailing) {
            if let changes = thread.changes, changes.fileCount > 0 {
                Button { controller.review = ReviewRequest(scope: "all") } label: { Image(systemName: "plus.forwardslash.minus") }
                    .accessibilityLabel("Review \(Format.plural(changes.fileCount, "changed file"))")
                    .accessibilityIdentifier("review-all")
            }
            Menu { menu } label: { Image(systemName: "ellipsis") }
                .accessibilityLabel("More")
                .accessibilityIdentifier("thread-menu")
        }
    }

    @ViewBuilder private var menu: some View {
        if let branch = thread.branch { Button("Copy branch name", systemImage: "arrow.triangle.branch") { Clipboard.copy(branch) } }
        if controller.showsPR, controller.prDismissed {
            Button("Show the pull request card", systemImage: "arrow.triangle.pull") { stores.dismissedPRs.restore(controller.rootID) }
        }
        Button(controller.theirs ? "Continue on my machine…" : "Fork…", systemImage: "arrow.triangle.branch") { controller.forkLatest() }
        if thread.live, !controller.theirs || stores.fleet.isOwner {
            Button("Stop", systemImage: "stop.circle", role: .destructive) { controller.askStop() }
        }
        Divider()
        if let run = controller.summary { ThreadMenuItems(run: run, sheets: $controller.sheets) }
    }
}

/// Under the topic in the bar: the state, live.
private struct NavStatus: View {
    var run: Run
    var held: Int

    var body: some View {
        HStack(spacing: 5) {
            StatusDot(status: held > 0 ? .waiting : .run(run.status), size: 6)
            if held > 0 {
                Text("Waiting for you")
            } else if run.status == .running {
                LiveText { now in Text(Format.duration(start: run.startedAt, now: now)).monospacedDigit() }
            } else {
                Text(run.status.label)
            }
        }
        .font(.caption)
        .foregroundStyle(SF.muted)
    }
}

// MARK: The conversation

/// Stays with the newest line unless you've scrolled up to read.
private struct Conversation: View {
    var controller: ThreadController
    @Binding var titleHidden: Bool
    @State private var position = ScrollPosition(edge: .bottom)
    /// Kept out of this view's state: scrolling writes to it, and only the button that returns you reads it.
    @State private var pin = BottomPin()
    @State private var touching = false

    private var thread: ThreadStore { controller.thread }

    /// Changes whenever new content lands.
    private var mark: Int {
        var h = Hasher()
        for t in thread.turns {
            h.combine(t.items.count)
            h.combine(t.liveText.count)
            h.combine(t.activity)
            h.combine(t.result != nil)
        }
        return h.finalize()
    }

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 0) {
                ThreadHeader(controller: controller).padding(.bottom, 22)
                if thread.turns.isEmpty {
                    ConversationSkeleton()
                } else {
                    let live = thread.live, current = thread.current?.id
                    ForEach(Array(thread.turns.enumerated()), id: \.element.id) { i, turn in
                        TurnRows(turn: turn, first: i == 0, previous: thread.previousAgentTurn(before: i), live: live && turn.id == current,
                                 waiting: thread.isWaiting(turn.id), theirs: controller.theirs, settled: !live, canRetry: thread.canRetry(turn), controller: controller)
                    }
                    if controller.showsPR, !controller.prDismissed { PRCard(controller: controller).padding(.top, 26) }
                }
            }
            .padding(.horizontal, SF.margin)
            .padding(.top, 6)
            .padding(.bottom, 18)
            .frame(maxWidth: 720)
            .frame(maxWidth: .infinity)
        }
        .scrollPosition($position)
        .defaultScrollAnchor(.bottom, for: .initialOffset)
        .defaultScrollAnchor(.top, for: .alignment)
        .scrollDismissesKeyboard(.interactively)
        .onScrollGeometryChange(for: CGFloat.self) { g in
            (g.contentSize.height + g.contentInsets.bottom - g.contentOffset.y - g.containerSize.height).rounded()
        } action: { _, below in
            // New lines push the end away too; only a finger means "I'm reading".
            if touching || below <= BottomPin.pinWithin { pin.bottomMoved(to: below) } else { follow() }
        }
        // With the height, so it's asked again when the conversation lands in place of the skeleton.
        .onScrollGeometryChange(for: TitleSpot.self) { TitleSpot(hidden: $0.contentOffset.y + $0.contentInsets.top > 56, height: $0.contentSize.height.rounded()) } action: { _, spot in
            if titleHidden != spot.hidden { titleHidden = spot.hidden }
        }
        .onScrollPhaseChange { _, phase in touching = phase == .interacting || phase == .decelerating || phase == .tracking }
        .onChange(of: mark) { _, _ in follow() }
        .onChange(of: thread.loaded) { _, _ in
            pin.pin()
            position.scrollTo(edge: .bottom)
        }
        .accessibilityIdentifier("conversation")
        .overlay(alignment: .bottom) {
            JumpToLatest(pin: pin) { withAnimation(.snappy(duration: 0.35)) { position.scrollTo(edge: .bottom) } }
        }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardDidShowNotification)) { _ in follow() }
    }

    private func follow() {
        if pin.pinned, !touching { position.scrollTo(edge: .bottom) }
    }
}

/// Whether the topic has scrolled away, in a conversation this tall.
private struct TitleSpot: Equatable {
    var hidden: Bool
    var height: CGFloat
}

/// Shown while you've scrolled up. It is the only view that reads `pin.pinned`, so scrolling redraws just this.
private struct JumpToLatest: View {
    var pin: BottomPin
    var onJump: () -> Void

    var body: some View {
        ZStack {
            if !pin.pinned {
                Button {
                    pin.pin()
                    onJump()
                } label: {
                    Image(systemName: "arrow.down").font(.subheadline.weight(.semibold)).foregroundStyle(SF.ink).frame(width: 40, height: 40).contentShape(Circle())
                }
                .buttonStyle(.plain)
                .floating(in: Circle(), interactive: true)
                .padding(.bottom, 12)
                .transition(.scale(scale: 0.7).combined(with: .opacity))
                .accessibilityLabel("Go to the latest message")
                .accessibilityIdentifier("jump")
            }
        }
        .animation(.snappy(duration: 0.2), value: pin.pinned)
    }
}

private struct ConversationSkeleton: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 24) {
            SkeletonBar(width: 230, height: 46).frame(maxWidth: .infinity, alignment: .trailing)
            VStack(alignment: .leading, spacing: 11) {
                SkeletonBar()
                SkeletonBar()
                SkeletonBar(width: 210)
            }
            VStack(alignment: .leading, spacing: 11) {
                SkeletonBar()
                SkeletonBar(width: 270)
            }
        }
        .accessibilityElement()
        .accessibilityLabel("Loading the conversation")
    }
}

/// The topic, then what you'd want to know at a glance: state, repo, machine, branch, pull request.
private struct ThreadHeader: View {
    var controller: ThreadController
    @Environment(Stores.self) private var stores
    @Environment(\.openURL) private var openURL

    private var thread: ThreadStore { controller.thread }
    private var fleet: FleetStore { stores.fleet }

    var body: some View {
        VStack(alignment: .leading, spacing: 13) {
            if controller.title.isEmpty {
                SkeletonBar(width: 260, height: 24)
            } else {
                Text(controller.title.asTitle)
                    .font(.title2.weight(.semibold))
                    .foregroundStyle(SF.ink)
                    .opacity(fleet.retitling.contains(controller.rootID) ? 0.4 : 1)
                    .textSelection(.enabled)
                    .accessibilityAddTraits(.isHeader)
            }
            if let root = controller.root, let run = thread.current { meta(root, run) }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func meta(_ root: Run, _ run: Run) -> some View {
        FlowRow(spacing: 8, lineSpacing: 8) {
            status(run)
            if controller.theirs {
                let login = fleet.login(root.createdBy)
                chip { Avatar(login: login, size: 16); Text("@\(login ?? "teammate")") }
            }
            chip { RepoTag(repo: root.repo) }
            if let machine = thread.machine {
                chip { StatusDot(status: controller.machineOnline ? .online : .offline, size: 6); Text(fleet.workerName(machine)) }
            }
            if let pr = controller.pr, let url = URL(string: pr.url) {
                Button { openURL(url) } label: {
                    chip { Image(systemName: pr.symbol).font(.caption.weight(.semibold)).foregroundStyle(pr.ink); Text("#\(pr.number)").monospacedDigit(); Text(pr.stateLabel).foregroundStyle(pr.ink) }
                }
                .buttonStyle(.plain)
                .accessibilityHint("Opens it on GitHub")
            }
            if let from = root.forkedFrom {
                Button { stores.open(from) } label: { chip { Image(systemName: "arrow.triangle.branch").font(.caption); Text("Forked from \(controller.forkedFromTitle ?? "another thread")") } }.buttonStyle(.plain)
            }
            if let room = root.roomID {
                Button { stores.push(.room(room)) } label: { chip { Image(systemName: "shippingbox").font(.caption); Text(controller.roomName ?? "Room") } }.buttonStyle(.plain)
            }
        }
    }

    @ViewBuilder private func status(_ run: Run) -> some View {
        if let start = run.startAt, run.isScheduled(now: fleet.now) {
            StatusPill(status: .queued, label: "Scheduled", extra: Format.startTime(start, now: fleet.now))
        } else if thread.held > 0 {
            StatusPill(status: .queued, label: "Waiting for your OK")
        } else if run.status == .running {
            LiveText { now in StatusPill(status: .running, extra: Format.duration(start: run.startedAt, now: now)) }
        } else {
            StatusPill(status: run.status)
        }
    }

    private func chip<C: View>(@ViewBuilder _ content: () -> C) -> some View {
        HStack(spacing: 5) { content() }
            .font(.footnote)
            .foregroundStyle(SF.ink.opacity(0.8))
            .lineLimit(1)
            .padding(.horizontal, 9)
            .padding(.vertical, 5)
            .background(SF.fill, in: Capsule())
            .accessibilityElement(children: .combine)
    }
}

/// Someone else's task: watch it, or carry on from it on a machine of yours.
private struct TeammateBar: View {
    var controller: ThreadController
    var root: Run
    @Environment(Stores.self) private var stores

    var body: some View {
        let login = stores.fleet.login(root.createdBy)
        VStack(spacing: 12) {
            HStack(spacing: 10) {
                Avatar(login: login, size: 24)
                Text("\(login.map { "@\($0)" } ?? "A teammate") started this. It runs on their machine, so only they can reply.").font(.footnote).foregroundStyle(SF.muted)
                Spacer(minLength: 0)
            }
            Button("Continue on my machine", systemImage: "arrow.triangle.branch") { controller.forkLatest() }
                .buttonStyle(PrimaryButtonStyle(wide: true))
                .disabled(controller.thread.forkTurn == nil)
        }
        .padding(16)
        .floating(in: RoundedRectangle(cornerRadius: 26, style: .continuous))
        .padding(.horizontal, 10)
        .padding(.bottom, 8)
    }
}

/// Asked at the bar it was asked from, which is where the dialog points.
private struct StopQuestion: ViewModifier {
    @Bindable var controller: ThreadController
    @Environment(Stores.self) private var stores

    private var thread: ThreadStore { controller.thread }

    func body(content: Content) -> some View {
        content
            .confirmationDialog("Stop this task?", isPresented: $controller.askingStop, titleVisibility: .visible) {
                Button("Stop", role: .destructive) { controller.stop() }
                Button("Stop, and don’t ask again", role: .destructive) {
                    stores.prefs.set(\.confirmStop, false)
                    controller.stop()
                }
                Button("Keep running", role: .cancel) {}
            } message: {
                let queued = thread.queuedCount
                Text("\(Format.agentName(thread.latest?.agent)) stops where it is. The files it changed stay as they are, and you can reply later to pick up from there."
                    + (queued > 0 ? " Your \(queued == 1 ? "queued message is" : "\(queued) queued messages are") dropped too." : ""))
            }
    }
}
