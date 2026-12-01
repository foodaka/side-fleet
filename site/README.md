# Sidefleet website

The marketing site: static pages, no build step. `index.html` is the homepage and
`guardrails.html` (served at `/guardrails`) covers policies, approvals and the audit log for team
leads. Both use `styles.css` and `common.js` (the nav, sections fading in, analytics events and the
copy buttons). The homepage also loads `fibres.js` (the canvas strands and their travelling pulses)
and `page.js` (the animated stories in each section). The guardrails page's table and FAQ repeat
the default policies in `crates/server/src/control/policies.rs`, so change them together. Screenshots in `img/` are copies of
`docs/screenshots/`, except the `cp-*` ones: the control plane's screens, taken from a `sidefleet up`
with made-up tasks, in light and dark; Inter is the same font file the app ships.

The site is under [FSL-1.1-ALv2](../LICENSE-FSL-1.1-ALv2) with the rest of the control plane; see
[LICENSE](../LICENSE).

Preview it:

```sh
python3 -m http.server 8765 -d site
```

Live at https://www.sidefleet.xyz (Vercel project `sidefleet`, Stepracers team). Deploy from
this folder with `vercel deploy --prod --scope stepracers --project sidefleet`; `vercel.json`
sets caching and `.vercelignore` keeps the brand sources out. Vercel Web Analytics is on for
the project, with events for the sign-in, install, copy and GitHub clicks.

The "Book a demo" form posts to `api/demo.mjs`, which sends the request to Telegram, the same
chat as `api/feedback.mjs` (feedback from the app). Both need `TELEGRAM_BOT_TOKEN` and
`TELEGRAM_CHAT_ID` on the Vercel project.

## Brand

`brand/` holds the mark: the page on the left, fibres fanning out to two machines (cool
to one, warm to the other). `python3 brand/mark.py` regenerates every SVG from one
definition: `mark.svg` (adapts to light and dark), `mark-light.svg` / `mark-dark.svg`,
`mark-small.svg` (three strands, for 32px and below), `mark-animated.svg` (pulses run to
each machine in turn), `app-icon.svg`, `app-icon-small.svg` (for favicons) and `maskable.svg`
(Android's full-bleed icon). `node brand/render.mjs` renders the PNGs, `favicon.ico` and
the social card `og.png` (from `og.html`). The app serves copies from `web/static/`.
