import QuickLook
import SidefleetKit
import SwiftUI

extension ToolSummary.Icon {
    var symbol: String {
        switch self {
        case .terminal: "terminal"
        case .file: "doc.text"
        case .search: "magnifyingglass"
        case .edit: "pencil"
        case .web: "globe"
        case .plan: "checklist"
        case .page: "macwindow"
        case .tool: "wrench.adjustable"
        }
    }
}

/// A run of consecutive tool calls folded into one line ("Ran 2 commands, read a file"). Opens to the
/// individual rows; images and pages stay visible while folded.
struct ToolGroupView: View {
    var tools: [ToolCall]
    var live: Bool
    @State private var open = false

    private var failed: Int { tools.filter(\.isError).count }
    private var pending: Bool { live && tools.contains { $0.output == nil } }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button {
                withAnimation(.snappy(duration: 0.22)) { open.toggle() }
            } label: {
                HStack(spacing: 8) {
                    if pending { ProgressView().controlSize(.mini) }
                    Text(ToolSummary.line(tools)).lineLimit(1)
                    if failed > 0 { Text("\(failed) failed").foregroundStyle(SF.errInk) }
                    Image(systemName: "chevron.right").font(.caption2.weight(.bold)).opacity(0.5).rotationEffect(.degrees(open ? 90 : 0))
                    Spacer(minLength: 0)
                }
                .font(.subheadline)
                .foregroundStyle(SF.muted)
                .frame(minHeight: 36)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(open ? "Expanded" : "Collapsed")
            .accessibilityIdentifier("tools")

            if open {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(tools) { ToolRow(item: $0, live: live) }
                }
                .padding(.leading, 12)
                .overlay(alignment: .leading) { Capsule().fill(SF.border).frame(width: 2) }
                .padding(.bottom, 6)
                .transition(.opacity)
            } else {
                media(tools)
            }
        }
    }

    @ViewBuilder private func media(_ tools: [ToolCall]) -> some View {
        let images = tools.flatMap(\.images)
        if !images.isEmpty { ImageStrip(images: images).padding(.vertical, 6) }
        ForEach(tools.compactMap(\.page)) { PageCard(ref: $0).padding(.vertical, 6) }
    }
}

/// One tool call: a line ("Ran `git status`") that opens to its output. Failures show their first line.
private struct ToolRow: View {
    var item: ToolCall
    var live: Bool
    @State private var open = false

    private var pending: Bool { item.output == nil && live }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button {
                withAnimation(.snappy(duration: 0.2)) { open.toggle() }
            } label: {
                HStack(spacing: 9) {
                    Group {
                        if pending { ProgressView().controlSize(.mini) } else { Image(systemName: ToolSummary.icon(item.name).symbol).font(.caption) }
                    }
                    .frame(width: 24, height: 24)
                    .background(item.isError ? SF.errSoft : SF.fill, in: RoundedRectangle(cornerRadius: 7, style: .continuous))
                    .foregroundStyle(item.isError ? SF.errInk : SF.muted)
                    Text(item.verb).font(.subheadline).foregroundStyle(SF.muted).lineLimit(1).fixedSize()
                    Text(item.summary.isEmpty ? item.name : item.summary).font(.mono(.footnote)).foregroundStyle(SF.ink.opacity(0.85)).lineLimit(1).truncationMode(.middle)
                    Spacer(minLength: 0)
                }
                .frame(minHeight: 38)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .allowsHitTesting(item.output != nil)
            .accessibilityElement(children: .combine)
            .accessibilityValue(open ? "Expanded" : item.isError ? "Failed" : "")
            if open {
                VStack(alignment: .leading, spacing: 8) {
                    // The row cuts a long command short; here it is in full.
                    if item.summary.count > 34 { OutputBlock(text: item.summary, maxLines: nil) }
                    OutputBlock(text: item.output?.isEmpty == false ? item.output! : "(no output)", isError: item.isError, truncated: item.truncated)
                }
                .padding(.top, 2)
                .padding(.bottom, 8)
                .transition(.opacity)
            } else if item.isError, !item.firstOutputLine.isEmpty {
                Text(item.firstOutputLine).font(.footnote).foregroundStyle(SF.errInk).lineLimit(2).padding(.leading, 33).padding(.bottom, 6)
            }
            if !item.images.isEmpty { ImageStrip(images: item.images).padding(.vertical, 6) }
            if let page = item.page { PageCard(ref: page).padding(.vertical, 6) }
        }
    }
}

/// A command's output: its first lines, then the rest on asking. No scroll view inside the scroll view.
struct OutputBlock: View {
    var text: String
    var isError = false
    var truncated = false
    var maxLines: Int? = 14
    @State private var all = false

    private var long: Bool { maxLines.map { n in text.count > n * 60 || text.split(separator: "\n", omittingEmptySubsequences: false).count > n } ?? false }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(text)
                .font(.mono(.caption))
                .lineSpacing(2)
                .foregroundStyle(isError ? SF.errInk : SF.ink.opacity(0.85))
                .lineLimit(all ? nil : maxLines)
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
            if long {
                Button(all ? "Show less" : "Show all") { withAnimation(.snappy(duration: 0.2)) { all.toggle() } }
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(SF.muted)
                    .buttonStyle(.plain)
                    .frame(minHeight: 28)
            }
            if truncated, all || !long { Text("Output cut to 2 KB.").font(.caption).foregroundStyle(SF.faint) }
        }
        .padding(12)
        .background(isError ? SF.errSoft.opacity(0.6) : SF.code, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .contextMenu { Button("Copy", systemImage: "doc.on.doc") { Clipboard.copy(text) } }
    }
}

// MARK: Images

/// Fetches images from the control plane, which needs auth, and keeps them: they never change.
@MainActor
private enum ImageCache {
    static let images: NSCache<NSString, UIImage> = {
        let c = NSCache<NSString, UIImage>()
        c.totalCostLimit = 96 * 1024 * 1024
        return c
    }()
}

struct ImageStrip: View {
    var images: [ImageRef]

    var body: some View {
        if images.count == 1, let one = images.first {
            RemoteImage(ref: one).frame(maxHeight: 320, alignment: .leading)
        } else {
            ScrollView(.horizontal) {
                HStack(spacing: 8) { ForEach(images) { RemoteImage(ref: $0).frame(height: 200) } }
            }
            .scrollIndicators(.hidden)
            .scrollClipDisabled()
        }
    }
}

struct RemoteImage: View {
    var ref: ImageRef
    @Environment(Stores.self) private var stores
    @State private var image: UIImage?
    @State private var failure: String?
    @State private var previewing: URL?

    var body: some View {
        Group {
            if let image {
                Button { preview(image) } label: { Image(uiImage: image).resizable().aspectRatio(contentMode: .fit) }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Image")
                    .accessibilityHint("Opens it full screen")
            } else if let failure {
                Label(failure, systemImage: "photo.badge.exclamationmark").font(.footnote).foregroundStyle(SF.muted).padding(12)
            } else {
                Rectangle().fill(SF.fill).frame(width: 220, height: 140).overlay(ProgressView())
            }
        }
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(SF.border))
        .quickLookPreview($previewing)
        .task(id: ref.id) { await load() }
    }

    private func load() async {
        let key = ref.id as NSString
        if let cached = ImageCache.images.object(forKey: key) {
            image = cached
            return
        }
        do {
            let data = try await stores.api.image(ref.id)
            guard let loaded = await UIImage(data: data)?.byPreparingForDisplay() else {
                failure = "Could not load the image"
                return
            }
            ImageCache.images.setObject(loaded, forKey: key, cost: Int(loaded.size.width * loaded.size.height * 4))
            image = loaded
            failure = nil
        } catch {
            if Task.isCancelled { return }
            failure = (error as? APIError)?.httpStatus == 404 ? "Image not found" : "Could not load the image"
        }
    }

    private func preview(_ image: UIImage) {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("Image \(ref.id.prefix(8)).png")
        try? image.pngData()?.write(to: url)
        previewing = url
    }
}

// MARK: Approvals

/// A tool call the agent is waiting on: what it wants to do, in full, with Approve and Deny. Once decided
/// it folds to one line, so the thread keeps a record of who allowed what.
struct ApprovalCard: View {
    var item: ApprovalItem
    var agent: AgentID
    var live: Bool
    /// Nil when it's someone else's task: only its owner can answer.
    var onChoose: ((ApprovalItem, ApprovalChoice) async throws -> Void)?
    @Environment(Stores.self) private var stores
    @State private var choosing: ApprovalChoice?
    /// The one-line explainer shows until the first hold is answered.
    @AppStorage("sf.policyHoldExplained") private var explained = false

    var body: some View {
        if item.status == "pending", live { pending } else { decided }
    }

    private var pending: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Image(systemName: item.isPolicyHold ? "hand.raised.fill" : "questionmark.circle.fill").foregroundStyle(SF.queue)
                Text("\(Format.agentName(agent)) wants to \(item.ask)").font(.headline).foregroundStyle(SF.ink)
                Spacer(minLength: 0)
            }
            if let shown = item.main ?? item.detail {
                ScrollView {
                    Text(shown)
                        .font(.mono(.footnote))
                        .lineSpacing(3)
                        .foregroundStyle(SF.ink.opacity(0.95))
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(12)
                }
                .frame(maxHeight: 260)
                .fixedSize(horizontal: false, vertical: true)
                .background(SF.code, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            }
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Text(item.note ?? "").font(.subheadline).foregroundStyle(SF.muted)
                Spacer(minLength: 0)
                if let expires = item.expiresAt { TimeLeft(until: expires).layoutPriority(1) }
            }
            if item.isPolicyHold {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Held by the \(item.policyName ?? "org’s") rule").font(.footnote.weight(.semibold)).foregroundStyle(SF.queueInk)
                    if let guidance = item.guidance { Text(guidance) }
                    if !explained { Text("Sidefleet checks each command against your org’s rules before it runs. Nothing runs while this waits.") }
                }
                .font(.footnote)
                .foregroundStyle(SF.muted)
            }
            choices
        }
        .padding(16)
        .background(SF.card, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 20, style: .continuous).strokeBorder(SF.queue.opacity(0.5), lineWidth: 1))
        .padding(.vertical, 8)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("approval")
    }

    @ViewBuilder private var choices: some View {
        if onChoose != nil {
            let held = item.isPolicyHold
            VStack(spacing: 8) {
                HStack(spacing: 8) {
                    button(.approve, held).buttonStyle(PrimaryButtonStyle(wide: true)).accessibilityIdentifier("approve")
                    button(.deny, held).buttonStyle(SecondaryButtonStyle(wide: true)).accessibilityIdentifier("deny")
                }
                if held {
                    Menu {
                        ForEach(ApprovalChoice.choices(held: true, repo: stores.fleet.isOwner, agent: true), id: \.self) { c in
                            if case .always = c { Button(c.title(held: true)) { choose(c) } }
                        }
                    } label: {
                        HStack(spacing: 5) {
                            if case .always? = choosing { Text("Allowing…") } else { Text("Always allow this command") }
                            Image(systemName: "chevron.up.chevron.down").font(.caption2.weight(.semibold))
                        }
                        .font(.subheadline.weight(.medium)).foregroundStyle(SF.muted).frame(maxWidth: .infinity, minHeight: 40).contentShape(Rectangle())
                    }
                    .accessibilityIdentifier("always")
                }
            }
            .disabled(choosing != nil)
        } else {
            Text("Only the task’s owner can answer: it runs on their machine.").font(.footnote).foregroundStyle(SF.muted)
        }
    }

    private func button(_ c: ApprovalChoice, _ held: Bool) -> some View {
        Button { choose(c) } label: { Text(choosing == c ? c.busyTitle : c.title(held: held)).frame(maxWidth: .infinity).lineLimit(1).minimumScaleFactor(0.8) }
    }

    private var decided: some View {
        let approved = item.status == "approved", denied = item.status == "denied" || item.status == "expired"
        return VStack(alignment: .leading, spacing: 3) {
            HStack(spacing: 7) {
                Image(systemName: approved ? "checkmark.circle.fill" : "xmark.circle.fill")
                Text(item.outcome)
            }
            .font(.subheadline)
            .foregroundStyle(approved ? SF.okInk : denied ? SF.errInk : SF.muted)
            Text(item.summary.isEmpty ? item.name : item.summary).font(.mono(.footnote)).foregroundStyle(SF.muted).lineLimit(2).truncationMode(.middle)
        }
        .padding(.vertical, 6)
        .accessibilityElement(children: .combine)
    }

    private func choose(_ c: ApprovalChoice) {
        guard choosing == nil, let onChoose else { return }
        choosing = c
        Haptics.tap()
        Task {
            do {
                try await onChoose(item, c)
                if item.isPolicyHold { explained = true }
                if c == .deny { Haptics.warning() } else { Haptics.success() }
                stores.offerNotifications()
            } catch {
                stores.toasts.error(c == .deny ? "Could not deny" : c == .approve ? "Could not approve" : "Could not allow it", error)
            }
            choosing = nil
        }
    }
}

/// A call one of the org's policies blocked, with what to do instead; or, while only watching, a quiet line
/// saying what Balanced would have done.
struct PolicyNoticeRow: View {
    var notice: PolicyNotice

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            Label(notice.headline, systemImage: notice.blocked ? "nosign" : "eye")
                .font(notice.blocked ? .subheadline.weight(.semibold) : .footnote)
                .foregroundStyle(notice.blocked ? SF.errInk : SF.muted)
            if !notice.command.isEmpty {
                Text(notice.command).font(.mono(.footnote)).foregroundStyle(notice.blocked ? SF.ink.opacity(0.85) : SF.muted).lineLimit(3)
            }
            if notice.blocked, let advice = notice.advice { Text(advice).font(.footnote).foregroundStyle(SF.muted) }
        }
        .padding(notice.blocked ? 14 : 0)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(notice.blocked ? SF.errSoft.opacity(0.7) : .clear, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .padding(.vertical, 5)
        .accessibilityElement(children: .combine)
    }
}

/// How full the agent's context window is: a ring, and the numbers on asking.
struct ContextRing: View {
    var fill: ContextFill?
    var agent: AgentID
    @State private var explaining = false

    private var percent: Int? { fill?.percent }
    private var tone: Color {
        guard let percent else { return SF.faint }
        return percent >= 90 ? SF.err : percent >= 75 ? SF.queue : SF.muted
    }

    private var detail: String {
        guard let fill else { return "\(Format.agentName(agent)) didn’t report how full its context is. Older machines and some models don’t." }
        guard let limit = fill.limit else { return "\(fill.used.formatted()) tokens. \(Format.agentName(agent)) didn’t say how big the model’s window is." }
        var s = "\(fill.used.formatted()) of \(limit.formatted()) tokens (\(percent ?? 0)%)."
        if (percent ?? 0) >= 75 { s += " When it fills up the agent condenses the conversation and forgets details; fork or start a new task to begin fresh." }
        return s
    }

    var body: some View {
        Button { explaining = true } label: {
            ZStack {
                Circle().stroke(tone.opacity(0.22), lineWidth: 2.5)
                if let percent {
                    Circle()
                        .trim(from: 0, to: CGFloat(max(percent, 3)) / 100)
                        .stroke(tone, style: StrokeStyle(lineWidth: 2.5, lineCap: .round))
                        .rotationEffect(.degrees(-90))
                        .animation(.easeOut(duration: 0.7), value: percent)
                }
            }
            .frame(width: 17, height: 17)
            .frame(width: 36, height: SF.touch)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .popover(isPresented: $explaining) {
            VStack(alignment: .leading, spacing: 6) {
                Text("Context").font(.subheadline.weight(.semibold))
                Text(detail).font(.footnote).foregroundStyle(SF.muted).fixedSize(horizontal: false, vertical: true)
            }
            .padding(16)
            .frame(width: 280, alignment: .leading)
            .presentationCompactAdaptation(.popover)
        }
        .accessibilityLabel("Context \(percent.map { "\($0)% full" } ?? "unknown")")
    }
}
