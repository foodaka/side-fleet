# Show HN draft

Not posted. Mark rewrites the first comment in his own words before anything goes up, and works
through the checklist at the bottom first.

## Title (pick one, all under 80 characters)

1. `Show HN: Sidefleet – Run Claude Code on your own machines from a web page` (73)
2. `Show HN: Sidefleet – Drive Claude Code on your Mac mini or VPS from your phone` (78)
3. `Show HN: Sidefleet – Run Claude Code, Codex and opencode on machines you own` (76)

URL field: `https://github.com/foodaka/side-fleet` (HN readers want the code first; the site is
linked from the README).

## Post body

Sidefleet lets you type a coding task on a web page and have a machine you own run it: your desk
Mac, a Mac mini, a VPS. It runs Claude Code, Codex or opencode in its own git worktree and streams
the agent's narration back live, and you reply to keep the conversation going.

I built it because [Mark: the moment that started it, e.g. what you were doing when SSH from a
phone into a running Claude Code session stopped being good enough].

How it works: a worker (`sidefleet connect`) runs on each machine and only makes outbound HTTP
calls to the control plane: register, heartbeat, claim, events. No open ports. It uses the agent
sign-ins already on that machine, so there are no API keys to hand over for Claude Code or Codex.
Each task gets its own worktree and `sidefleet/<id>` branch, so several tasks on one repo run side
by side without touching your checkout. The control plane (`sidefleet serve`, or `sidefleet up`,
which brings its own Postgres in Docker) is the web page, the API and the database. You can host it
yourself, or use the hosted one at app.sidefleet.xyz, free for 2 machines.

Licensing, in the words of the LICENSE file: "What runs on your machines is MIT. What serves the
web page is FSL." The worker, the shared core, the CLI, `install.sh` and the Mac app are MIT. The
server, the web app and the site are FSL-1.1-ALv2: "Self-hosting for your own use is allowed",
offering it as a competing commercial service isn't, and "each version becomes available under the
Apache License 2.0 two years after it is released."

What doesn't work yet:

- Self-hosted, there is one shared developer key and no TLS of its own, so keep it on a LAN or
  Tailscale.
- The control plane is one process; live events fan out in memory, so it doesn't scale out yet.
- Only Claude Code can relay its permission prompts to the page ("Ask me"). For Codex and
  opencode, whatever the permission mode doesn't allow is denied.
- opencode's output format was mapped from its source, not yet from a live run.
- Redaction of secrets is pattern-based: a safety net, not a guarantee.
- No Windows.

One caveat up front: Sidefleet drives your own agent sign-ins, headless, and usage counts against
those accounts' plans. Check the terms of your subscriptions for automated or unattended use, and
never share or resell access to an account through it.

Install and connect to the hosted page:

    curl -fsSL https://raw.githubusercontent.com/foodaka/side-fleet/main/install.sh | sh
    sidefleet connect --control https://app.sidefleet.xyz

Or run everything yourself with `sidefleet up`.

## First comment (Mark, first person)

Hi HN, I'm Mark. [Mark: one line on who you are and what you work on.]

I run [Mark: how many] machines: [Mark: which ones, e.g. a MacBook, a Mac mini at home, a
Hetzner box]. Before Sidefleet I [Mark: what you did before, honestly: tmux and SSH, Claude Code
on one laptop, something else].

The part I'm least sure about is [Mark: the open question you want feedback on, e.g. the FSL
split, or whether people want the hosted control plane at all].

Things I'd like to hear about:

- Whether the outbound-only worker is enough for your security people, or what they'd ask next.
  What the hosted control plane stores is listed in HOSTED.md.
- Which agent you'd want next after Claude Code, Codex and opencode.
- [Mark: anything else you want people to try, e.g. "Move if it drops" on a laptop that sleeps.]

I'll be here answering questions for the next [Mark: hours].

## Before posting

- [ ] **PR 1 (`claude/site-pricing-trust`) merged and deployed.** The homepage's Security section
      must stop saying code never leaves your machines before HN reads it, and the pricing section
      has to show the prices Mark confirmed (or be dropped).
- [ ] **PR 2 (`claude/plan-entitlements`) merged**, and a decision on `SIDEFLEET_PLAN_GATES=1`:
      PR 1's Team card is only true once the gates are on.
- [ ] **PR 3 (`claude/stripe-billing`) merged and tested** with one test-mode checkout, so someone
      who wants Pro on launch day can pay. If not ready, the Pro button keeps saying "Ask for Pro".
- [ ] **PR 4 (`claude/activation-funnel`) merged** a few days before, so the funnel view shows what
      launch traffic does after signing up.
- [ ] This PR's guides deployed, with a "Guides" link in the site footer.
- [ ] Private vulnerability reporting turned on for the repo (the `/security` page links to it).
- [ ] The README GIF and hero video recorded, if they're going to be in by launch.
- [ ] The install line and `sidefleet connect --control https://app.sidefleet.xyz` tried once on a
      clean machine, and the hosted sign-up tried with a fresh GitHub account.
- [ ] Mark has a free few hours after posting to answer comments.
