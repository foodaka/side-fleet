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

`llms.txt` is a plain-text summary of the product with links to the docs, for AI assistants and
agents. It repeats facts from `index.html` (agents, platforms, the free plan, licenses), so change
it when those change.

The "Book a demo" form posts to `api/demo.mjs`, which sends the request to Telegram, the same
chat as `api/feedback.mjs` (feedback from the app). Both need `TELEGRAM_BOT_TOKEN` and
`TELEGRAM_CHAT_ID` on the Vercel project.

## Blog

`blog/` holds the blog: `index.html` lists the posts, and each post is one plain HTML file served
at `/blog/<slug>` (Vercel's `cleanUrls` drops the `.html`). `blog.css` adds the article styles on
top of `styles.css`, and `blog.js` sends the same Vercel Web Analytics events as the home page,
with `where` naming the post.

Every page has its own `<title>` and meta description, a canonical URL, Open Graph and Twitter
tags, `BlogPosting` and `BreadcrumbList` JSON-LD, one `<h1>`, and links to the home page and to
three related posts. The nav and footer are copies of the ones in `index.html` with absolute
links, so copy any change there into the blog pages too.

To add a post, copy an existing one and change all of the above, including `datePublished`, the
table of contents and the related cards. Then add it to `blog/index.html` (the list and the `Blog`
JSON-LD), to `sitemap.xml`, to the Guides list in `llms.txt`, and as a related card on two or three posts on the same topic. Check
every command and feature against the README and the code before publishing, and name no
competitors.

`python3 -m http.server` doesn't do clean URLs, so links between posts 404 there. Open the `.html`
files directly, or run `vercel dev` from `site/`.

`security.html` and `changelog.html` are plain pages served at `/security` and `/changelog`
(`cleanUrls`). They copy the head, the SVG symbols, the nav and the footer from `index.html`
with links pointing at `/#…`, and load only `styles.css` and the analytics lines, so nothing on
them may use the `reveal` class. A change to the nav or footer goes into every page: these two, `index.html`, `guardrails.html`,
`mark.html` and the blog. Keep
`/security` in step with `HOSTED.md` and the code: it claims nothing else. To add a release to
the changelog, copy the top `<section class="doc-sec">` in `changelog.html`, change the tag, id,
date and `datetime`, and write three to six bullets of changes people can see, each ending with
a link to its merged pull request.

## Brand

`brand/` holds the mark: the page on the left, fibres fanning out to two machines (cool
to one, warm to the other). `python3 brand/mark.py` regenerates every SVG from one
definition: `mark.svg` (adapts to light and dark), `mark-light.svg` / `mark-dark.svg`,
`mark-small.svg` (three strands, for 32px and below), `mark-animated.svg` (pulses run to
each machine in turn), `app-icon.svg`, `app-icon-small.svg` (for favicons) and `maskable.svg`
(Android's full-bleed icon). `node brand/render.mjs` renders the PNGs, `favicon.ico` and
the social card `og.png` (from `og.html`). The app serves copies from `web/static/`.
