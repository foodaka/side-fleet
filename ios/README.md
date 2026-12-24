# Sidefleet for iPhone

A native iPhone app, in SwiftUI. Start tasks on your machines, follow them live, approve held commands,
review changes and merge, from your pocket. It talks to the same control plane as the web page and the
Mac app, and shares the Mac app's `SidefleetKit` for everything that isn't drawing.

iOS 18 or later. Built with the iOS 26 SDK, so it uses Liquid Glass where the phone has it.

> [!NOTE]
> **Written on Linux, built and driven on GitHub's Mac runners.** The `ios` workflow compiles the app and
> runs its UI tests in demo mode on a simulator. Nobody has yet used it by hand on a phone, so push from
> Apple, GitHub sign-in, the camera and haptics are untried.

## Run it

Open `Sidefleet.xcodeproj` in Xcode 26 or later, pick your team under Signing & Capabilities, and run the
`SidefleetMobile` scheme. To look around without a control plane, tap **Look around with made-up data** on the
sign-in screen, or turn on the scheme's `--demo` argument.

Your own `sidefleet serve` works from the phone when the phone can reach it: over Tailscale, or on the same
network. Sign in with its address and the developer key from `~/.sidefleet/server.env`.

## Notifications

With an Apple key on the control plane (`SIDEFLEET_APNS_KEY`, see [HOSTED.md](../HOSTED.md)), it pushes when a
task starts waiting on you. Without one, the app looks for itself in the background when iOS lets it, which can
be a long while after the fact. Either way a notification says which task and why, never what the agent wrote.

A held command can't be approved from the lock screen: you'd be approving something you can't read. The
notification opens the task at the command. A finished task can be replied to right from its notification.

The key has to come from the developer account the app is signed with, and `SIDEFLEET_APNS_TOPIC` has to match
its bundle ID. So a build you sign yourself needs your own key on your own control plane.

## Layout

```
Sidefleet/App/       sign-in state, navigation, notifications, background refresh, Siri shortcuts
Sidefleet/Design/    colours, marks, buttons, haptics
Sidefleet/Tasks/     the list, held commands, swipes and menus
Sidefleet/Thread/    the conversation, reply box, approvals, pull request card
Sidefleet/Compose/   the new-task sheet and its pickers
Sidefleet/Review/    diffs
Sidefleet/Machines/  machines, letting one in, signing an agent in
Sidefleet/You/       usage, team, settings
SidefleetUITests/    drives the demo and takes the pictures
```

The folders are synchronized with the project, so a new file needs no change to `project.pbxproj`.

## Tests

```sh
scripts/test.sh                 # builds, drives the demo on a simulator, saves pictures to build/screenshots
```

Launch arguments open the demo anywhere: `--demo --open sidefleet://runs/demo-ledger --appearance dark`,
`--demo --tab machines`. Logic belongs in `macos/Sources/SidefleetKit`, where it's tested on Linux too
(`macos/Tests/SidefleetKitTests/MobileTests.swift` covers what only the phone uses).

## What it leaves to the web page and the Mac app

Benchmarks, the control plane's admin pages (agents, policies, the audit log), connecting chat apps, worker
tokens, cleaning up worktrees, starting a new project, picking project icons, editing snooze choices and
side-by-side diffs. On an iPad it runs as an iPhone app.
