# sideporch.app

Sideporch's website and documentation, built with [Zola](https://www.getzola.org)
and searched with [Pagefind](https://pagefind.app). Vercel serves it at
<https://sideporch.app> (project root directory `website`).

```sh
mise run site         # preview with live reload at http://127.0.0.1:1111
mise run site-build   # build into website/public, with the search index
mise run site-check   # check every link, internal and external, then build
```

To look at a build with a plain static server, give it the address:
`SITE_URL=http://127.0.0.1:8765 mise run site-build`, then
`python3 -m http.server -d website/public 8765`.

## Layout

- `content/_index.md`: the landing page; its layout is `templates/index.html`.
- `content/docs/`: the documentation, one directory per section, and one
  per group of pages inside a section (like `integrations/automations/`);
  the sidebar, breadcrumbs and previous/next links follow that nesting. Order
  pages and groups with `weight` in their front matter, and give a moved page
  `aliases` with its old URL. `content/docs/integrations/automations/api.md`
  is generated from `src/automations/api.rs`; see its first lines.
- `templates/`: `base.html` (head, navigation, footer), the landing page, the
  docs page and section layouts, and Tera components in `components/`. Pages
  use them for screenshots and callouts:
  `{{<shot name="search" alt="…" caption="…" />}}` and
  `{% <note kind="tip"> %}…{% </note> %}` (`kind` is `info`, `tip` or `warning`),
  and diagrams in Mermaid's language: `{% <diagram caption="…"> %}…{% </diagram> %}`
  (no blank lines inside). `site.js` draws them with the Mermaid build
  Sideporch ships; `vendor.sh` unpacks it into `static/vendor/` before each
  build and preview.
- `static/`: the stylesheet, `chat.js` (the sample chat), `site.js` (copy buttons,
  search, the docs menu and the screenshot viewer), fonts, the logo and
  `img/<version>/`, where every screenshot lives, named after the version it
  shows (`data/screenshots.toml`; `mise run screenshots` retakes them and
  updates it). The README uses them too.
  `og.png` is the 1200×630 picture link previews show; remake it when the
  look or the channel screenshot changes a lot.

## Sample chat and daily totals

Visitors can [reply and vote](https://sideporch.app/#try) without signing in.
The sample lives in [the homepage](templates/partials/chat.html) and
[chat.js](static/chat.js). The [live demo](https://sideporch-demo.fly.dev)
still runs a separate server and resets every night.

The ten sample ballots split 4, 4 and 2. Whatever the visitor ranks, the taco
truck drops out first. One of its two original votes goes to each finalist.
Rank tacos alone to see a tie, or rank another place second to break it.
If you change the sample ballots, check the tally against
[Sideporch’s rules](../src/polls.rs).

Only the homepage on sideporch.app sends counts. A visible page counts
`view` once. Adding a local reply counts `reply` and casting a ballot counts
`vote`. Links to the live demo, documentation and repository count `demo`,
`docs` and `github`. Opening installation instructions or copying the Docker
command counts `install`. Each action counts at most once per page load.
Browser automation, Do Not Track and Global Privacy Control skip counting.

[Vercel middleware](middleware.js) runs at the edge and accepts empty same-origin posts to
`/_events/<action>/`. Keep the final slash. Vercel redirects paths without it,
and the browser refuses redirects for these posts. The [relay](counters/relay.mjs)
sends a fresh request with just the action name to a Cloudflare Worker.
It copies no visitor headers, replies or rankings. The Worker limits each action
to 120 requests per minute and calls the private `SideporchMetrics` binding.
The marker header is public, so treat totals as estimates.

### Check the example

From the repository root, build the site first. The browser checks use the
production URL with local assets and intercept all count requests.

```sh
mise run site-build
npm install --prefix website/tests --no-save --package-lock=false playwright@1.63.0 axe-core@4.10.3
website/tests/node_modules/.bin/playwright install chromium webkit
node --test website/tests/counters.test.mjs
node website/tests/browser.mjs
```

## Deploying

Deploy the private receiver with `SideporchMetrics` first. Set `COUNTER_SERVICE`
to its Worker name. From the repository root, build the ignored configuration
and deploy the counting Worker before pushing the website to Vercel.

```sh
node website/counters/config.mjs
npx wrangler@4.173.1 deploy --config website/counters/.wrangler/production.json --dry-run
npx wrangler@4.173.1 deploy --config website/counters/.wrangler/production.json
```

After Vercel deploys, run `node website/tests/browser.mjs --live`.
It blocks browser counts and checks the live endpoint with Do Not Track enabled.
Separately check a real visit in the daily totals.
To roll back, restore the previous Vercel deployment first. Keep the Worker
available while any deployed page still uses it.

Zola and Pagefind are pinned in the repository's `mise.toml`, with their
download checksums in `mise.lock`. Vercel (and the Dagger `site` check) run
`ci-build.sh`, which downloads the same files from the URLs in `mise.lock`,
checks their checksums and builds. It does not use mise, because mise would
check the downloads' GitHub attestations through the GitHub API, whose
unauthenticated limit Vercel's builders share. Preview deployments link to
their own address.

Vercel deploys when this directory or the tool pins changed since its last
deployment (`ignoreCommand` in `vercel.json`), so pushing several commits at
once still deploys website changes that aren't in the last one. When the
last deployment's commit isn't in Vercel's shallow clone, it builds.

To upgrade Zola or Pagefind, change `mise.toml`, then run
`GITHUB_TOKEN=$(gh auth token) mise lock --platform linux-x64,linux-arm64,macos-arm64,macos-x64`.
