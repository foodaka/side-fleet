# Subreddit drafts

Not posted. Before posting in any of these, read that subreddit's rules and sidebar for
self-promotion, flair and "project day" rules; they change, and a post that breaks them gets
removed and can get the account banned. Post as Mark, from an account with some history there,
and stay to answer comments. Space the posts out over several days rather than posting all four
at once.

## r/ClaudeAI

**Title:** I made a way to run Claude Code on my own machines from my phone

I wanted to start Claude Code tasks on my Mac mini while away from my desk, and SSH from a phone
was miserable. So I built Sidefleet: a small worker on each machine runs Claude Code headless
(`claude -p`) in its own git worktree and streams what it does to a web page. You can reply to
keep the session going, and with the "Ask me" permission mode, Claude Code edits files on its own
and asks you on the page (phone included) before anything else, such as a shell command.

It uses the Claude sign-in already on that machine, so usage counts against your plan. Check your
subscription's terms for automated or unattended use before you rely on it, and never share
access to an account through it.

The machine only makes outbound calls, so no open ports. The worker is MIT; the control plane is
source-available (FSL) and you can host it yourself, or use the hosted page, free for 2 machines.

Repo and install: https://github.com/foodaka/side-fleet. Guide for the phone setup:
https://www.sidefleet.xyz/guides/claude-code-from-your-phone

Feedback welcome, especially from people already running Claude Code unattended.

## r/selfhosted

**Title:** Sidefleet: run coding agents on your own boxes, driven from a self-hosted web page

Sidefleet is a control plane (web page, API, Postgres) plus a worker you run on each of your
machines. You type a task on the page; a machine with the repo picks it up and runs Claude Code,
Codex or opencode in its own git worktree, streaming the output back.

Self-hosting it:

- `sidefleet up` starts the control plane, a worker on that box and its own Postgres in Docker
  (on 127.0.0.1, never touching a Postgres already on 5432), and opens the page signed in.
- Other machines run `sidefleet connect --control <url>`, which installs a launchd or systemd user
  service. Workers only make outbound HTTP calls to the control plane: no ports to open on them.
- There is one shared developer key and no TLS of its own, so keep it on your LAN or Tailscale.
  Don't put it on the open internet.
- One Rust binary, macOS and Linux (x86_64 and arm64). No Windows.

Licence, to be upfront: the worker, CLI and Mac app are MIT. The control plane is FSL-1.1-ALv2,
which is source-available, not OSI open source: self-hosting for your own use is allowed,
offering it as a competing commercial service isn't, and each version becomes Apache 2.0 two
years after release. There's also a hosted version, but nothing requires it.

https://github.com/foodaka/side-fleet

## r/LocalLLaMA

**Title:** Run opencode with local models on your own machines, from one web page

Sidefleet runs coding agents on machines you own and gives you a web page to start and follow
tasks on all of them. One of the agents it drives is opencode, which brings any model it has a
provider for, including local ones: add Ollama or LM Studio as an opencode provider and the
machine offers those models for tasks. `sidefleet connect` reports the Ollama models it finds on
a machine.

Each task runs in its own git worktree, its output streams live, and you can fork a thread from
any message into another agent and model, say from Claude Code into a local model through
opencode.

Honest limits for this crowd:

- opencode's output format was mapped from its source (1.19), not yet tested against a live run.
- Only Claude Code can ask you before a command. With opencode, whatever the permission mode
  doesn't allow is denied.
- The control plane is FSL (source-available); the worker is MIT. You can host it all yourself
  with `sidefleet up`.

https://github.com/foodaka/side-fleet. I'd like to hear which local setups people want it to
work with.

## r/ChatGPTCoding

**Title:** Pick Claude Code, Codex or opencode per task, and run them on your own machines

Sidefleet is a web page for running coding agents on machines you own: a laptop, a Mac mini, a
VPS. You pick the agent, model and repo per task; the least busy machine with that repo and agent
picks it up and runs it in its own git worktree, streaming the agent's narration back.

A few things it does that a single terminal session doesn't:

- No API keys for Claude Code or Codex: it uses the sign-in already on each machine. Usage counts
  against those accounts, so check your plans' terms for unattended use.
- When a machine hits its usage limit, its task can move to another machine signed in to a
  different account.
- Fork a thread from any message into another agent: a Claude Code thread continued in Codex
  starts from the files as they were at that message, with the conversation as a transcript.
- Every message's files are snapshotted, so "Restore to before" puts the worktree back.

Worker MIT, control plane FSL-1.1-ALv2. Hosted page free for 2 machines, or self-host.
https://github.com/foodaka/side-fleet
