# Guides

How-to pages at `https://www.sidefleet.xyz/guides/<name>`, each answering one question someone
would search for. Plain HTML, no build step. Vercel's `cleanUrls` (in `../vercel.json`) serves
`claude-code-on-a-vps.html` at `/guides/claude-code-on-a-vps` and `index.html` at `/guides`.

| File | Page |
|---|---|
| `index.html` | The list of guides |
| `claude-code-from-your-phone.html` | Run Claude Code from your phone |
| `claude-code-on-a-headless-mac-mini.html` | Run Claude Code on a headless Mac mini |
| `claude-code-on-a-vps.html` | Run Claude Code on a VPS |
| `guides.css` | The article layout, loaded after `/styles.css` |

`../sitemap-guides.xml` lists all four URLs, and `../robots.txt` points to it.

## Rules for these pages

- Every command, flag, port and menu name in a guide has to exist. Check them against the docs
  below and `sidefleet <command> --help` before changing a guide.
- Links are absolute (`/#how`, `/styles.css`), because the pages live one folder down.
- The nav and footer are copies of the ones in `../index.html`. When those change, copy them here.
- No scripts apart from the two Vercel Web Analytics lines, and no `reveal` class: it hides a
  section until `page.js` shows it, and these pages don't load `page.js`.
- Second person, steps as numbered lists, commands in `<pre><code>` blocks. No comparisons with
  named competitors, no numbers nobody measured, no testimonials.

## What they repeat

The guides restate steps from these, so they drift when these change. Check them when you edit:

- `README.md`: Install, Quick start, Agents, Command line and Known limitations
- `HOSTING.md` (Tailscale, `loginctl enable-linger`) and `HOSTED.md` (what the hosted service
  stores, approve-on-the-page enrollment, plan limits)
- `docs/API.md`, "Agents whose sign-in expired" (signing an agent in from the page)
- `install.sh` (where it installs, the PATH line) and `crates/cli/src/main.rs` (`connect`, the
  launchd and systemd services, `status`, `update`)
- The FAQ answer "Is it OK to run my subscription this way?" in `../index.html`

## Preview

`python3 -m http.server` doesn't do clean URLs, so links between the guides 404 there. Open the
`.html` files directly (`http://localhost:8765/guides/claude-code-on-a-vps.html`), or run
`vercel dev` from `site/`.
