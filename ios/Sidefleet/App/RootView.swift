import SidefleetKit
import SwiftUI

/// Signed in: the tabs. Signed out: the way in.
struct RootView: View {
    var session: AppSession

    var body: some View {
        Group {
            if let stores = session.stores, !session.needsSignIn {
                MainView(stores: stores)
                    // Another account is another app: nothing on screen carries over.
                    .id(ObjectIdentifier(stores))
                    .transition(.opacity)
            } else {
                SignInScreen(session: session).transition(.opacity)
            }
        }
        .animation(.easeOut(duration: 0.25), value: session.stores == nil || session.needsSignIn)
        .tint(SF.ink)
    }
}

extension EnvironmentValues {
    /// Ties the "What should we run?" pill to the sheet it grows into.
    @Entry var composeNamespace: Namespace.ID?
}

private struct MainView: View {
    @Bindable var stores: Stores
    @Namespace private var compose

    var body: some View {
        TabView(selection: $stores.tab) {
            Tab("Tasks", systemImage: "bubble.left.and.text.bubble.right", value: AppTab.tasks) {
                NavigationStack(path: $stores.tasksPath) { TasksScreen().destinations() }
            }
            .badge(stores.needsCount)
            Tab("Pull requests", systemImage: "arrow.triangle.pull", value: AppTab.pulls) {
                NavigationStack(path: $stores.pullsPath) { PullRequestsScreen().destinations() }
            }
            Tab("Machines", systemImage: "desktopcomputer", value: AppTab.machines) {
                NavigationStack(path: $stores.machinesPath) { MachinesScreen().destinations() }
            }
            .badge(stores.machinesCount)
            Tab("You", systemImage: "person.crop.circle", value: AppTab.you) {
                NavigationStack(path: $stores.youPath) { YouScreen().destinations() }
            }
        }
        .minimizingTabBar()
        .environment(stores)
        .environment(\.composeNamespace, compose)
        .overlay(alignment: .top) { ToastOverlay(center: stores.toasts) }
        .sheet(isPresented: $stores.composing) {
            NewTaskScreen()
                .environment(stores)
                .navigationTransition(.zoom(sourceID: "compose", in: compose))
                .overlay(alignment: .top) { ToastOverlay(center: stores.toasts) }
        }
        .sheet(item: $stores.signInTarget) { SignInAgentSheet(target: $0).environment(stores) }
        .sheet(item: $stores.joining) { JoinSheet(code: $0.code).environment(stores) }
        .preferredColorScheme(stores.prefs.appearance.colorScheme)
    }
}

extension View {
    /// Where any tab's rows lead.
    func destinations() -> some View {
        navigationDestination(for: Dest.self) { dest in
            switch dest {
            case .thread(let id): ThreadScreen(runID: id).id(id)
            case .archived: ArchivedScreen()
            case .rooms: RoomsScreen()
            case .room(let id): RoomScreen(id: id).id(id)
            case .usage: UsageScreen()
            case .team: TeamScreen()
            case .settings: SettingsScreen()
            }
        }
    }

    /// The tab bar gets out of the way as you scroll down, where the system can.
    @ViewBuilder fileprivate func minimizingTabBar() -> some View {
        if #available(iOS 26, *) { tabBarMinimizeBehavior(.onScrollDown) } else { self }
    }
}
