import SidefleetKit
import SwiftUI

/// The first run's progress across the top: signed in, a machine connected, the safety level, the first task.
struct StepStrip: View {
    enum Current { case safety, firstTask }
    var current: Current
    @Environment(Stores.self) private var stores

    var body: some View {
        let fleet = stores.fleet
        HStack(spacing: 8) {
            StripStep(state: .done, number: 1, text: "Signed in")
            line(done: true)
            StripStep(state: .done, number: 2, text: "\(fleet.myOnline.first?.displayName ?? "Machine") connected")
            line(done: current == .firstTask)
            if current == .safety {
                StripStep(state: .current, number: 3, text: "Safety")
            } else if fleet.enforcement != .off {
                StripStep(state: .done, number: 3, text: fleet.enforcement.title)
            }
            if current == .safety || fleet.enforcement != .off { line(done: false) }
            StripStep(state: current == .firstTask ? .current : .next, number: current == .safety || fleet.enforcement != .off ? 4 : 3, text: "First task")
        }
        .font(SF.font(13))
        .foregroundStyle(SF.muted)
        .accessibilityElement(children: .combine)
    }

    private func line(done: Bool) -> some View {
        Rectangle().fill(done ? SF.ok.opacity(0.5) : SF.border).frame(width: 20, height: 1).accessibilityHidden(true)
    }
}

private struct StripStep: View {
    enum State { case done, current, next }
    var state: State
    var number: Int
    var text: String

    var body: some View {
        HStack(spacing: 6) {
            Group {
                if state == .done {
                    Image(systemName: "checkmark").font(.system(size: 8, weight: .heavy)).foregroundStyle(.white)
                } else {
                    Text("\(number)").font(.system(size: 10)).monospacedDigit().foregroundStyle(state == .current ? SF.background : SF.muted)
                }
            }
            .frame(width: 16, height: 16)
            .background(state == .done ? SF.ok : state == .current ? SF.ink : Color.clear, in: Circle())
            .overlay(Circle().strokeBorder(state == .next ? SF.off : Color.clear))
            Text(text)
                .font(SF.font(13, state == .current ? .semibold : .regular))
                .foregroundStyle(state == .current ? SF.ink : SF.muted)
        }
    }
}

/// "How careful should agents be?": the org owner picks a safety level once, before the first task.
struct SafetyStepView: View {
    @Environment(Stores.self) private var stores
    @State private var choice: EnforcementMode = .watch
    @State private var saving = false

    var body: some View {
        ScrollView {
            VStack(spacing: 28) {
                StepStrip(current: .safety)
                VStack(spacing: 8) {
                    Text("How careful should agents be?").font(SF.font(28, .medium)).tracking(-0.4)
                    Text("Sidefleet checks every command an agent runs before it runs. Pick a starting point; you can fine-tune each rule later.")
                        .font(SF.font(15)).foregroundStyle(SF.muted).multilineTextAlignment(.center)
                        .frame(maxWidth: 560).fixedSize(horizontal: false, vertical: true)
                }
                VStack(alignment: .leading, spacing: 10) {
                    ForEach(EnforcementMode.choices) { mode in option(mode) }
                    if !stores.control.lockedModes.isEmpty { PlanLine(text: Entitlements.enforcementLine) }
                }
                .accessibilityElement(children: .contain)
                .accessibilityLabel("Safety level")
                examples
                HStack(spacing: 16) {
                    Text("Change it any time under Control plane, Policies.").font(SF.font(13)).foregroundStyle(SF.muted)
                    Spacer()
                    Button(saving ? "Saving…" : "Continue", action: save)
                        .buttonStyle(PrimaryButtonStyle())
                        .disabled(saving)
                        .keyboardShortcut(.defaultAction)
                }
            }
            .frame(maxWidth: 820)
            .frame(maxWidth: .infinity)
            .padding(.horizontal, 24)
            .padding(.vertical, 48)
        }
        .background(SF.background)
    }

    private func option(_ mode: EnforcementMode) -> some View {
        let on = choice == mode
        // Not on the org's plan: shown, but can't be picked.
        let locked = stores.control.lockedModes.contains(mode)
        return Button {
            choice = mode
        } label: {
            HStack(alignment: .top, spacing: 12) {
                Image(systemName: on ? "largecircle.fill.circle" : "circle")
                    .font(.system(size: 15))
                    .foregroundStyle(on ? SF.ink : SF.faint)
                    .padding(.top, 2)
                VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 8) {
                        Text(mode.title).font(SF.font(15, .semibold)).foregroundStyle(SF.ink)
                        if mode == .watch {
                            Text("Recommended to start").font(SF.font(11.5, .medium)).foregroundStyle(SF.okInk)
                                .padding(.horizontal, 8).padding(.vertical, 2).background(SF.okSoft, in: Capsule())
                        }
                        if locked { PlanChip() }
                    }
                    Text(mode.detail).font(SF.font(13.5)).foregroundStyle(SF.muted).fixedSize(horizontal: false, vertical: true)
                }
                .opacity(locked ? 0.6 : 1)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 18)
            .padding(.vertical, 16)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(SF.card, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(on ? SF.ink : SF.border, lineWidth: on ? 2 : 1))
            .contentShape(RoundedRectangle(cornerRadius: 12))
        }
        .buttonStyle(.plain)
        .disabled(locked)
        .accessibilityAddTraits(on ? [.isSelected] : [])
        .accessibilityLabel(locked ? "\(mode.title), part of the Team plan. \(mode.detail)" : "\(mode.title). \(mode.detail)")
    }

    private var examples: some View {
        VStack(alignment: .leading, spacing: 10) {
            (Text("With ") + Text(choice.title).fontWeight(.semibold).foregroundColor(SF.ink) + Text(", if an agent tries to…"))
                .font(SF.font(12.5)).foregroundStyle(SF.muted)
            ForEach(choice.examples) { e in
                VStack(spacing: 8) {
                    Divider()
                    HStack(spacing: 12) {
                        Text(e.command).font(SF.mono(12.5)).padding(.horizontal, 6).padding(.vertical, 2)
                            .background(SF.code, in: RoundedRectangle(cornerRadius: 5))
                        Text(e.what).font(SF.font(12.5)).foregroundStyle(SF.muted)
                        Spacer(minLength: 8)
                        ToneChip(text: e.result, tone: e.tone)
                    }
                }
            }
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 16)
        .card(cornerRadius: 12)
        .animation(.easeOut(duration: 0.15), value: choice)
    }

    private func save() {
        guard !saving else { return }
        saving = true
        Task {
            if stores.onboardingPreview == .safety {
                // The tour's look at the step: nothing to save.
                stores.onboardingPreview = nil
            } else {
                await stores.fleet.setEnforcement(choice, quiet: true)
            }
            saving = false
        }
    }
}

/// A coloured pill with a dot: ok, waits, blocked.
struct ToneChip: View {
    var text: String
    var tone: SafetyTone

    var body: some View {
        let (soft, ink, dot): (Color, Color, Color) = switch tone {
        case .ok: (SF.okSoft, SF.okInk, SF.ok)
        case .warn: (SF.queueSoft, SF.queueInk, SF.queue)
        case .err: (SF.errSoft, SF.errInk, SF.err)
        }
        HStack(spacing: 6) {
            Circle().fill(dot).frame(width: 6, height: 6)
            Text(text).font(SF.font(12, .medium))
        }
        .foregroundStyle(ink)
        .padding(.horizontal, 9)
        .frame(height: 22)
        .background(soft, in: Capsule())
    }
}
