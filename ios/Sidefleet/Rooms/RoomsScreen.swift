import SidefleetKit
import SwiftUI

/// Goals the team works on together.
struct RoomsScreen: View {
    @Environment(Stores.self) private var stores
    @State private var creating = false

    var body: some View {
        @Bindable var store = stores.rooms
        List {
            if let rooms = store.rooms {
                ForEach(rooms) { r in
                    NavigationLink(value: Dest.room(r.id)) {
                        VStack(alignment: .leading, spacing: 5) {
                            Text(r.name).font(.headline).foregroundStyle(SF.ink)
                            if !r.goal.isEmpty { Text(r.goal).font(.subheadline).foregroundStyle(SF.muted).lineLimit(2) }
                            HStack(spacing: 8) {
                                RepoTag(repo: r.repo)
                                Text("· \(Format.plural(r.taskCount, "task"))")
                                if r.activeCount > 0 {
                                    StatusDot(status: .run(.running), size: 6)
                                    Text("\(r.activeCount) running")
                                }
                            }
                            .font(.footnote).foregroundStyle(SF.muted)
                        }
                        .padding(.vertical, 5)
                    }
                    .accessibilityIdentifier("room-\(r.id)")
                }
                if rooms.isEmpty {
                    ContentUnavailableView(store.showArchived ? "No archived rooms" : "No rooms yet", systemImage: "shippingbox",
                                           description: Text("A room is a goal several tasks share: each one’s agent reads the goal and the notes, and finished work lands on one branch.")).listRowBackground(Color.clear)
                }
            } else {
                ForEach(0..<4, id: \.self) { _ in SkeletonBar(height: 54) }
            }
        }
        .ground()
        .navigationTitle("Rooms")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItemGroup(placement: .topBarTrailing) {
                Menu("More", systemImage: "ellipsis") { Toggle("Archived rooms", isOn: $store.showArchived) }
                Button("New room", systemImage: "plus") { creating = true }
            }
        }
        .task { await store.load() }
        .refreshable { await store.load() }
        .sheet(isPresented: $creating) { NewRoomSheet() }
    }
}

private struct NewRoomSheet: View {
    @Environment(Stores.self) private var stores
    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var goal = ""
    @State private var repo = ""
    @State private var busy = false
    @FocusState private var focused: Bool

    var body: some View {
        NavigationStack {
            Form {
                TextField("Name", text: $name).focused($focused)
                TextField("What are you working toward?", text: $goal, axis: .vertical).lineLimit(4...10)
                Picker("Repo", selection: $repo) { ForEach(stores.rooms.repoChoices, id: \.self) { Text(Format.repoLabel($0)).tag($0) } }
            }
            .ground()
            .navigationTitle("New room")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Create") {
                        busy = true
                        Task {
                            if let room = await stores.rooms.create(name: name, goal: goal, repo: repo) {
                                Haptics.success()
                                dismiss()
                                stores.push(.room(room.id))
                            }
                            busy = false
                        }
                    }
                    .disabled(busy || repo.isEmpty || name.trimmingCharacters(in: .whitespaces).isEmpty)
                }
            }
        }
        .onAppear {
            repo = stores.rooms.defaultRepo
            focused = true
        }
    }
}

/// A room: the goal, who's on what, and the notes its agents read.
struct RoomScreen: View {
    var id: String
    @Environment(Stores.self) private var stores
    @Environment(\.openURL) private var openURL
    @State private var store: RoomStore?
    @State private var note = ""
    @State private var starting = false

    var body: some View {
        Group {
            if let store {
                if let missing = store.missing {
                    ContentUnavailableView("Room not found", systemImage: "shippingbox", description: Text(missing))
                } else if let room = store.room {
                    content(store, room)
                } else {
                    ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            } else {
                Color.clear
            }
        }
        .background(SF.background.ignoresSafeArea())
        .navigationTitle(store?.room?.name ?? "Room")
        .navigationBarTitleDisplayMode(.inline)
        .task {
            let s = store ?? RoomStore(id: id, fleet: stores.fleet)
            store = s
            while !Task.isCancelled {
                await s.load()
                try? await Task.sleep(for: .seconds(5))
            }
        }
    }

    private func content(_ s: RoomStore, _ room: Room) -> some View {
        List {
            Section {
                VStack(alignment: .leading, spacing: 10) {
                    if !room.goal.isEmpty { MarkdownView(text: room.goal, style: .subheadline) }
                    HStack(spacing: 8) {
                        RepoTag(repo: room.repo, full: true)
                        if let url = s.compareURL { Button("Compare on GitHub") { openURL(url) }.fontWeight(.medium).buttonStyle(.borderless).foregroundStyle(SF.ink) }
                    }
                    .font(.footnote).foregroundStyle(SF.muted)
                }
                .padding(.vertical, 4)
            } header: { Text("Goal") }
            Section {
                ForEach(s.tasks) { task($0, s) }
                if room.archivedAt == nil { Button("Start a task here", systemImage: "plus") { starting = true }.foregroundStyle(SF.ink).accessibilityIdentifier("room-task") }
            } header: { Text("Tasks") } footer: { if s.tasks.isEmpty { Text("Split the goal into tasks. Each runs on its owner’s machine; finished work is added to the room’s branch, and new tasks start from it.") } }
            Section {
                ForEach(s.notes) { n in
                    VStack(alignment: .leading, spacing: 5) {
                        HStack(spacing: 6) {
                            Avatar(login: n.authorLogin, size: 18)
                            Text(n.authorLogin.map { "@\($0)" } ?? "Someone").fontWeight(.medium)
                            Text(Format.rel(n.createdAt, now: stores.fleet.now) + (n.editedAt != nil ? ", edited" : "")).foregroundStyle(SF.faint)
                        }
                        .font(.footnote)
                        MarkdownView(text: n.body, style: .subheadline)
                    }
                    .padding(.vertical, 3)
                    .swipeActions { if s.canDelete(n) { Button("Delete", systemImage: "trash", role: .destructive) { Task { await s.delete(note: n) } } } }
                }
                HStack(alignment: .bottom) {
                    TextField("Add a note", text: $note, axis: .vertical).lineLimit(1...6)
                    Button("Post") {
                        Task {
                            if await s.post(note: note) {
                                note = ""
                                Haptics.success()
                            }
                        }
                    }
                    .fontWeight(.semibold).buttonStyle(.borderless).disabled(s.posting || note.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            } header: { Text("Notes") } footer: { Text("Agents in the room read these. Decide things here: who takes what, what to avoid, what’s done.") }
        }
        .ground()
        .scrollDismissesKeyboard(.interactively)
        .refreshable { await s.load() }
        .sheet(isPresented: $starting) { RoomTaskSheet(room: room) }
    }

    private func task(_ t: TaskCard, _ s: RoomStore) -> some View {
        VStack(alignment: .leading, spacing: 9) {
            Button { stores.open(t.id) } label: {
                HStack(alignment: .firstTextBaseline, spacing: 10) {
                    StatusDot(status: .run(t.status)).alignmentGuide(.firstTextBaseline) { $0[.bottom] + 1 }
                    VStack(alignment: .leading, spacing: 4) {
                        Text(t.title).foregroundStyle(SF.ink).lineLimit(2).multilineTextAlignment(.leading)
                        HStack(spacing: 7) {
                            if let l = t.createdByLogin { Text("@\(l)") }
                            AgentIcon(agent: t.agent, size: 12)
                            if !t.files.isEmpty { DiffStatView(add: t.additions, del: t.deletions, style: .caption) }
                            if let i = t.integration {
                                Text(i.done ? "In the room" : i.adding ? "Adding…" : "Conflicts").foregroundStyle(i.done ? SF.okInk : i.adding ? SF.runInk : SF.errInk)
                            }
                        }
                        .font(.footnote).foregroundStyle(SF.muted)
                    }
                    Spacer(minLength: 0)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            if s.isMine(t), t.status == .succeeded, !t.files.isEmpty, t.integration?.done != true, t.integration?.adding != true {
                Button(t.integration?.failed == true && !(t.integration?.conflicts.isEmpty ?? true) ? "Ask the agent to resolve it" : "Add to the room") {
                    Haptics.tap()
                    Task { if t.integration?.failed == true, !(t.integration?.conflicts.isEmpty ?? true) { await s.askToFix(t) } else { await s.integrate(t) } }
                }
                .buttonStyle(SecondaryButtonStyle(compact: true)).disabled(s.busyTask != nil).padding(.leading, 18)
            }
        }
        .padding(.vertical, 3)
    }
}

/// A task in a room: its agent gets the goal, the notes and what the others are doing.
private struct RoomTaskSheet: View {
    var room: Room
    @Environment(Stores.self) private var stores
    @State private var model: RoomTaskModel?

    var body: some View {
        Group { if let model { Inner(room: room, m: model) } else { Color.clear } }
            .onAppear {
                guard model == nil else { return }
                let m = RoomTaskModel(fleet: stores.fleet, prefs: stores.prefs, defaults: stores.defaults)
                m.sync(room)
                model = m
            }
    }

    private struct Inner: View {
        var room: Room
        @Bindable var m: RoomTaskModel
        @Environment(Stores.self) private var stores
        @Environment(\.dismiss) private var dismiss
        @FocusState private var focused: Bool

        var body: some View {
            NavigationStack {
                Form {
                    Section { TextField("What should this one do?", text: $m.task, axis: .vertical).lineLimit(4...12).focused($focused) } footer: { Text(m.hint(room)) }
                    Section {
                        NavigationLink {
                            AgentPicker(agent: m.agent, model: m.model, effort: m.effort, models: m.models(room), unavailable: { m.unavailable($0, in: room) }, onAgent: { m.pick(agent: $0) }, onModel: { m.pick(model: $0) }, onEffort: { m.effort = $0 })
                        } label: { LabeledContent("Agent") { Text(Format.pickerModelName(m.model, models: m.models(room))) } }
                        Picker("Permissions", selection: Binding(get: { m.effectivePerm }, set: { m.perm = $0 })) { ForEach(Format.perms(for: m.agent)) { Text($0.name).tag($0.id) } }
                    } footer: { if let b = m.blocked(room) { Text(b).foregroundStyle(SF.errInk) } }
                }
                .ground()
                .navigationTitle("Task in \(room.name)")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                    ToolbarItem(placement: .confirmationAction) {
                        Button("Start") {
                            Task {
                                guard let id = await m.start(in: room) else { return }
                                Haptics.success()
                                dismiss()
                                stores.open(id)
                            }
                        }
                        .disabled(!m.canStart(room))
                    }
                }
            }
            .onAppear { focused = true }
        }
    }
}
