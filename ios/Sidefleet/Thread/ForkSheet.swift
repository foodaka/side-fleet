import SidefleetKit
import SwiftUI

/// Fork a thread at one message into a new thread, with any agent and model.
struct ForkSheet: View {
    var request: ForkRequest
    @Environment(Stores.self) private var stores
    @State private var model: ForkModel?

    var body: some View {
        Group { if let model { ForkForm(m: model) } else { Color.clear } }
            .onAppear {
                if model == nil { model = ForkModel(run: request.run, hasFiles: request.hasFiles, fleet: stores.fleet, prefs: stores.prefs) }
            }
    }
}

private struct ForkForm: View {
    @Bindable var m: ForkModel
    @Environment(Stores.self) private var stores
    @Environment(\.dismiss) private var dismiss
    @FocusState private var focused: Bool

    private func submit() {
        Task {
            if let id = await m.submit() {
                Haptics.success()
                dismiss()
                stores.open(id)
            }
        }
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("What should \(Format.agentName(m.agent)) do next?", text: $m.task, axis: .vertical).lineLimit(3...10).focused($focused).accessibilityIdentifier("fork-task")
                } footer: {
                    Text(m.explanation)
                }
                Section {
                    NavigationLink {
                        AgentPicker(agent: m.agent, model: m.model, effort: m.effort, models: m.models, unavailable: { m.unavailable($0) },
                                    onAgent: { m.pick(agent: $0) }, onModel: { m.model = $0 }, onEffort: { m.effort = $0 })
                    } label: {
                        LabeledContent("Agent") {
                            HStack(spacing: 6) {
                                AgentIcon(agent: m.agent)
                                Text(Format.pickerModelName(m.model, models: m.models))
                            }
                        }
                    }
                    Picker("Machine", selection: Binding(get: { m.chosen?.id ?? "" }, set: { m.machine = $0 == m.filesOn ? "" : $0 })) {
                        if let files = m.filesOn { Text("\(stores.fleet.workerName(files)) (has the files)").tag("") } else { Text("Any machine").tag("") }
                        ForEach(m.choices.filter { $0.id != m.filesOn }) { w in Text(w.displayName + (w.online ? "" : " (offline)")).tag(w.id) }
                    }
                    Picker("Permissions", selection: Binding(get: { m.effectivePerm }, set: { m.perm = $0 })) {
                        ForEach(Format.perms(for: m.agent)) { Text($0.name).tag($0.id) }
                    }
                } footer: {
                    Text(m.status.text).foregroundStyle(m.status.tone == .warning ? SF.errInk : SF.muted)
                }
            }
            .ground()
            .navigationTitle(m.theirs ? "Continue on my machine" : "Fork")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) { Button(m.busy ? "Forking…" : "Fork", action: submit).disabled(!m.can) }
            }
        }
        .onAppear { focused = true }
    }
}
