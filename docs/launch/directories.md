# Directory submissions

Not submitted. "Yes" means the place takes submissions from the maker as far as we know; "check"
means read its current rules first, because it may not accept this kind of project, may want an
OSI licence, or may only list things its editors pick. The control plane is FSL-1.1-ALv2, which is
source-available, not OSI open source: say so wherever a listing asks for the licence.

The same two texts work almost everywhere. Use the self-hosted variant where the audience runs
its own servers.

**One-line:** Run coding agents on your own machines, from anywhere.

**50-word blurb (default):** Sidefleet runs Claude Code, Codex or opencode on machines you own,
from one web page. Type a task on any device; a machine with the repo runs it in its own git
worktree and streams every step back live. It uses each machine's agent sign-in and needs
no open ports.

**50-word blurb (self-hosted):** Sidefleet is a self-hostable control plane for coding agents. One
command, `sidefleet up`, starts the web page, API and Postgres; each machine runs a worker that
makes only outbound calls. Tasks run Claude Code, Codex or opencode in their own git worktrees.
Worker MIT, control plane FSL-1.1-ALv2. macOS and Linux.

| Place | Submit at | Accepts | Text | Notes |
|---|---|---|---|---|
| Product Hunt | producthunt.com | yes | default | Pick a launch day; needs a gallery (use `site/img/`) and a maker comment. Not the same day as Show HN |
| AlternativeTo | alternativeto.net | yes | default | List as an alternative to tools people already search for there; licence: "Source-available (FSL)" plus "Open source (MIT) worker" |
| SaaSHub | saashub.com | yes | default | |
| DevHunt | devhunt.org | yes | default | Launches weekly; check the queue length |
| Uneed | uneed.best | check | default | Free listing may wait in a queue |
| awesome-claude-code | github.com/hesreallyhim/awesome-claude-code | check | default | Read its CONTRIBUTING for how it takes submissions |
| awesome-selfhosted | github.com/awesome-selfhosted/awesome-selfhosted-data | check | self-hosted | Wants free software; FSL may only fit its non-free list |
| selfh.st apps | selfh.st/apps | check | self-hosted | |
| OpenAlternative | openalternative.co | check | default | May require an OSI licence for the whole project |
| Console.dev | console.dev | check | default | A newsletter that picks dev tools; suggest, don't expect |
| Changelog News | changelog.com/news/submit | check | default | |
| Homebrew | a tap of our own | yes | | See `homebrew/sidefleet.rb` and `README.md`; homebrew/cask itself has a notability bar, so start with our own tap |

Links to use: site `https://www.sidefleet.xyz`, repo `https://github.com/foodaka/side-fleet`,
Mac app `https://github.com/foodaka/side-fleet/releases/latest/download/Sidefleet.dmg`. Logo and
icons are in `site/brand/` (`icon-512.png`, `mark.svg`); screenshots in `site/img/`.
