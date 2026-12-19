# Launch drafts

Drafts for launching Sidefleet. **None of this has been posted or submitted.** Mark rewrites it
in his own voice and posts it himself.

| File | What it is |
|---|---|
| `show-hn.md` | Three title options, the post, a first comment with `[Mark: ...]` gaps only he can fill, and a checklist to finish before posting |
| `subreddits.md` | One draft each for r/ClaudeAI, r/selfhosted, r/LocalLLaMA and r/ChatGPTCoding |
| `directories.md` | Where to list Sidefleet, with the one-line and 50-word texts to paste |
| `homebrew/sidefleet.rb` | A Homebrew cask for the Mac app |

Order: Show HN first, the subreddits over the following days, directories after that.

## The Homebrew cask

`homebrew/sidefleet.rb` installs `Sidefleet.app` from the GitHub release's `Sidefleet.dmg`, the
file `.github/workflows/macos-release.yml` attaches to each `v*` tag. It's pinned to v0.2.0 and
that DMG's SHA-256. It says `auto_updates true` because the app updates itself with Sparkle, so
`brew upgrade` leaves it alone, and `livecheck` reads the same `appcast.xml` feed the app does.

It needs a tap, a repository the founder creates, since homebrew/cask only takes apps that pass
its notability rules:

```sh
gh repo create foodaka/homebrew-sidefleet --public
# add the cask as Casks/sidefleet.rb in that repository, then:
brew install --cask foodaka/sidefleet/sidefleet
```

Before pushing it, run `brew audit --cask --new foodaka/sidefleet/sidefleet` and
`brew install --cask` on a Mac; neither was run for this draft (it was written on Linux, with no
Ruby or Homebrew). For each release after v0.2.0, update `version` and `sha256`:

```sh
gh release download v0.2.1 -R foodaka/side-fleet --pattern Sidefleet.dmg --dir "$(mktemp -d)"
shasum -a 256 <that folder>/Sidefleet.dmg
```
