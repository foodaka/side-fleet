import AppKit
import SidefleetKit
import SwiftUI

// A question the agent asked with Claude Code's AskUserQuestion: a panel docked above the composer
// while it waits, and one line in the timeline once it's over. Never the approval card.

/// The question waiting on you, on top of the composer so the two read as one surface. While it's
/// open the composer is the free-text answer to the question showing (ThreadScreen swaps it).
struct QuestionPanel: View {
    var item: ApprovalItem
    var agent: AgentID
    @Binding var form: QuestionForm
    /// False on someone else's task: the question shows, without controls.
    var canAnswer: Bool
    /// The tallest the question and its options get before they scroll: the thread screen
    /// passes a share of the window's height, so the composer under it stays on screen.
    var maxBodyHeight: CGFloat = 340
    var dismissing = false
    var onPick: (Int) -> Void = { _ in }
    var onSend: () -> Void = {}
    var onDismiss: () -> Void = {}

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            header
            if !form.collapsed {
                // A long question scrolls inside, so the composer under it stays on screen.
                ScrollView {
                    content
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(maxHeight: maxBodyHeight)
                .fixedSize(horizontal: false, vertical: true)
            }
        }
        .modifier(QuestionKeys(enabled: canAnswer && !form.collapsed, digit: digit, submit: onSend))
        .accessibilityElement(children: .contain)
        .accessibilityLabel("\(Format.agentName(agent)) asks: \(form.current?.question ?? item.summary)")
    }

    private var header: some View {
        HStack(spacing: 8) {
            Image(systemName: "questionmark.bubble")
                .font(.system(size: 13))
                .foregroundStyle(SF.runInk)
            if form.collapsed {
                Text(form.oneLine.isEmpty ? item.summary : form.oneLine)
                    .font(SF.font(13))
                    .foregroundStyle(SF.ink.opacity(0.85))
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .contentShape(Rectangle())
                    .onTapGesture { form.collapsed = false }
            } else {
                Text(form.current?.title ?? "\(Format.agentName(agent)) has a question")
                    .font(SF.font(13, .medium))
                    .lineLimit(1)
            }
            if let position = form.position {
                Text(position)
                    .font(SF.font(12))
                    .monospacedDigit()
                    .foregroundStyle(SF.muted)
                    .accessibilityLabel("Question \(position.replacingOccurrences(of: "/", with: " of "))")
            }
            Spacer(minLength: 8)
            LiveText { now in
                Text(item.timeLeft(now: now))
                    .font(SF.font(11.5))
                    .monospacedDigit()
                    .foregroundStyle(SF.faint)
            }
            .help("If nobody answers in time, the agent carries on without an answer")
            Button {
                form.collapsed.toggle()
            } label: {
                Image(systemName: form.collapsed ? "chevron.up" : "chevron.down")
                    .font(.system(size: 11, weight: .medium))
                    .frame(width: 24, height: 24)
            }
            .buttonStyle(QuietButtonStyle(cornerRadius: 6))
            .help(form.collapsed ? "Show the question" : "Fold the question to read the chat")
            .accessibilityLabel(form.collapsed ? "Show the question" : "Fold the question")
            if canAnswer {
                Button(action: onDismiss) {
                    Image(systemName: "xmark")
                        .font(.system(size: 11, weight: .medium))
                        .frame(width: 24, height: 24)
                }
                .buttonStyle(QuietButtonStyle(cornerRadius: 6))
                .disabled(dismissing)
                .help("Dismiss question: the agent carries on with its best judgment")
                .accessibilityLabel("Dismiss question")
            }
        }
        .padding(.leading, 16)
        .padding(.trailing, 10)
        .padding(.top, 10)
        .padding(.bottom, form.collapsed ? 10 : 4)
    }

    @ViewBuilder private var content: some View {
        VStack(alignment: .leading, spacing: 10) {
            if form.questions.isEmpty {
                // Clipped or redacted on the way: only dismissing is left.
                Text(item.summary.isEmpty ? "The question didn't come through." : item.summary)
                    .font(SF.font(14, .medium))
                    .fixedSize(horizontal: false, vertical: true)
                Text("Its options didn't come through, so it can't be answered here. Dismiss it and the agent carries on.")
                    .font(SF.font(12.5))
                    .foregroundStyle(SF.muted)
                    .fixedSize(horizontal: false, vertical: true)
            } else if canAnswer, let q = form.current {
                question(q, index: form.step)
            } else {
                // Read-only: every question at once, nothing to step through.
                ForEach(Array(form.questions.enumerated()), id: \.offset) { i, q in
                    question(q, index: i)
                }
                Text("Only the task's owner can answer.")
                    .font(SF.font(12.5))
                    .foregroundStyle(SF.muted)
            }
        }
        .padding(.horizontal, 16)
        .padding(.top, 2)
        .padding(.bottom, 12)
    }

    private func question(_ q: AgentQuestion, index: Int) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(q.question)
                .font(SF.font(14, .medium))
                .lineSpacing(2)
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
            if q.multiSelect, !q.options.isEmpty {
                Text("Pick any that apply.").font(SF.font(12)).foregroundStyle(SF.muted)
            }
            VStack(spacing: 2) {
                ForEach(Array(q.options.enumerated()), id: \.offset) { i, option in
                    QuestionOptionRow(option: option, index: i, multi: q.multiSelect, picked: form.isPicked(i, question: index),
                                      enabled: canAnswer, action: { onPick(i) })
                }
            }
            .padding(.top, 2)
        }
    }

    private func digit(_ key: String) -> Bool {
        guard let option = form.option(forKey: key) else { return false }
        onPick(option)
        return true
    }
}

/// One option: a radio (single) or checkbox (several), the label, its description in smaller muted
/// text, a preview when there is one, and the key that picks it.
private struct QuestionOptionRow: View {
    var option: AgentQuestion.Option
    var index: Int
    var multi: Bool
    var picked: Bool
    var enabled: Bool
    var action: () -> Void
    @State private var hovering = false

    var body: some View {
        if enabled {
            Button(action: action) { row }
                .buttonStyle(.plain)
                .onHover { hovering = $0 }
                .accessibilityLabel(option.label)
                .accessibilityHint(option.description)
                .accessibilityAddTraits(picked ? AccessibilityTraits.isSelected : [])
        } else {
            row
        }
    }

    private var symbol: String {
        multi ? (picked ? "checkmark.square.fill" : "square") : (picked ? "largecircle.fill.circle" : "circle")
    }

    private var row: some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: symbol)
                .font(.system(size: 14))
                .foregroundStyle(picked ? SF.ink : SF.faint)
                .frame(width: 18, height: 18)
            VStack(alignment: .leading, spacing: 2) {
                Text(option.label.isEmpty ? "Option \(index + 1)" : option.label)
                    .font(SF.font(13.5, picked ? .medium : .regular))
                    .foregroundStyle(SF.ink)
                if !option.description.isEmpty {
                    Text(option.description)
                        .font(SF.font(12))
                        .foregroundStyle(SF.muted)
                }
                if let preview = option.preview {
                    Text(preview)
                        .font(SF.mono(11.5))
                        .foregroundStyle(SF.ink.opacity(0.85))
                        .lineLimit(8)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 6)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(SF.code, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                        .padding(.top, 4)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .fixedSize(horizontal: false, vertical: true)
            if enabled, index < 9 {
                Kbd(text: "\(index + 1)").help("Press \(index + 1) to pick it")
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
        .background(picked ? SF.selected : hovering ? SF.hover : .clear, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .contentShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
    }
}

/// What's left in the timeline once a question is over: "Answered: Colour → Teal · Style → Flat",
/// "Dismissed", "Nobody answered in time" or "Not answered: the run ended".
struct QuestionRecord: View {
    var item: ApprovalItem

    var body: some View {
        let answered = item.status == "approved"
        HStack(spacing: 8) {
            Image(systemName: answered ? "checkmark" : item.status == "pending" ? "questionmark.bubble" : "xmark")
                .font(.system(size: 10.5, weight: .medium))
                .frame(width: 20, height: 20)
                .background(answered ? SF.okSoft : SF.fill, in: RoundedRectangle(cornerRadius: 5))
                .foregroundStyle(answered ? SF.okInk : SF.muted)
            Text(item.questionOutcome)
                .font(SF.font(13))
                .foregroundStyle(answered ? SF.ink.opacity(0.85) : SF.muted)
                .lineLimit(2)
                .textSelection(.enabled)
        }
        .padding(.vertical, 4)
        .help(item.questions.map(\.question).joined(separator: "\n"))
    }
}

// MARK: Keys

/// 1 to 9 pick an option, and Return moves on or submits, while no text box has the keys. Holding a
/// key doesn't repeat it. Esc does nothing here, so a question is never dismissed by accident.
private struct QuestionKeys: ViewModifier {
    var enabled: Bool
    var digit: (String) -> Bool
    var submit: () -> Void
    @State private var box = QuestionKeyBox()
    @State private var monitor: Any?

    func body(content: Content) -> some View {
        // The monitor outlives this value: it reads the latest closures from the box.
        box.enabled = enabled
        box.digit = digit
        box.submit = submit
        return content
            .background(WindowFinder(box: box))
            .onAppear {
                guard monitor == nil else { return }
                let box = box
                monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
                    box.handle(event) ? nil : event
                }
            }
            .onDisappear {
                if let monitor { NSEvent.removeMonitor(monitor) }
                monitor = nil
            }
    }
}

private final class QuestionKeyBox {
    weak var window: NSWindow?
    var enabled = false
    var digit: (String) -> Bool = { _ in false }
    var submit: () -> Void = {}

    /// True when the key was the question's.
    func handle(_ event: NSEvent) -> Bool {
        guard enabled, let window, event.window === window, window.attachedSheet == nil,
              event.modifierFlags.intersection([.command, .control, .option]).isEmpty else { return false }
        let responder = window.firstResponder
        // A text box (or the field editor) keeps its keys; a list keeps Return.
        if responder is NSText { return false }
        if event.keyCode == 36 || event.keyCode == 76 {
            if responder is NSTableView { return false }
            if !event.isARepeat { submit() }
            return true
        }
        guard let key = event.charactersIgnoringModifiers, key.count == 1, let n = Int(key), (1...9).contains(n) else { return false }
        if event.isARepeat { return true }
        return digit(key)
    }
}

/// Tells the box which window the panel is in, so another window's keys are left alone.
private struct WindowFinder: NSViewRepresentable {
    let box: QuestionKeyBox

    func makeNSView(context: Context) -> NSView {
        let view = NSView()
        DispatchQueue.main.async { [weak view] in box.window = view?.window }
        return view
    }

    func updateNSView(_ view: NSView, context: Context) {
        DispatchQueue.main.async { [weak view] in box.window = view?.window }
    }
}
