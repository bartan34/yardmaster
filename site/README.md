# getyardmaster.app

The website: the landing page at `/` and the documentation at `/docs/`. One
[Astro](https://astro.build) project with [Starlight](https://starlight.astro.build) for
the docs, built to a static `dist/` and deployed to Cloudflare Pages. Captures of the real
app come from `scripts/shots.mjs`, which runs the app's browser-only dev mode (fixture
data, no Tauri) through headless Chrome.

## Develop

```bash
pnpm install
pnpm dev          # http://localhost:5180 (landing), /docs/ (documentation)
pnpm typecheck    # astro sync + tsc
pnpm build        # dist/: landing, docs, and the Pagefind search index
pnpm preview      # serve dist/ (search only works here, not in dev)
```

Astro sends anonymous usage data by default. Yardmaster has no telemetry, so turn it off
once with `pnpm astro telemetry disable` (or set `ASTRO_TELEMETRY_DISABLED=1`).

## Structure

```
astro.config.mjs        Astro, React, Starlight (sidebar, title, edit link), the sitemap, Tailwind (Vite plugin)
src/pages/index.astro   the landing page: <head> plus one React island (src/Landing.tsx)
src/Landing.tsx         App; src/sections, src/components, src/content.ts (every string)
src/styles/landing.css  Tailwind's reset and the landing's styles (dark only); imported by index.astro only
src/content/docs/docs/  the docs (Markdown/MDX); the path is the URL
src/components/docs/    UiPath, Shot, SafetyNote, SiteTitle, Head (docs components)
src/styles/docs.css     Starlight theme variables; loaded by docs pages only
public/                 static files (favicon.svg, shots/, _headers, robots.txt, llms.txt)
scripts/                shots.mjs, og-card.html, history.mjs, gen-reference.mjs, demo-gif.mjs
```

The landing and the docs do not share CSS: Tailwind's reset is imported by the landing
only, and Starlight's styles by the docs only.

## Search engines and link previews

- `public/robots.txt` allows everything and names the sitemap (`sitemap-index.xml`, written
  by the build from every page, each with the `lastmod` of its last commit).
- The landing's `<head>` is in `src/pages/index.astro`: title, description, canonical URL,
  Open Graph and Twitter tags, and JSON-LD (`WebSite`, `SoftwareApplication`). Keep the
  title under 60 characters and the description under 160.
- Docs pages get theirs from Starlight; `astro.config.mjs` adds the preview image and
  `src/components/docs/Head.astro` adds JSON-LD (`TechArticle`, `BreadcrumbList`). A page's
  `description` in its frontmatter is what search results show: one or two sentences,
  110 to 160 characters.
- The preview image is `public/shots/og-dark.png` (1200×630): `scripts/og-card.html`, the
  headline beside the `now` capture, rendered by `pnpm shots landing og`.
- The landing preloads the two font files its first screen is set in (Geist and Geist Mono,
  Latin); the links are in `src/pages/index.astro`.

### Dates

"Last updated" on a docs page, `dateModified` in its JSON-LD, and `lastmod` in the sitemap
are the date of the file's newest commit. Cloudflare Pages and the CI checkout clone only
the newest commits, which would date every page the same, so `pnpm build` runs
`scripts/history.mjs` first: on a build host (`CI` is set) it fetches the rest of the
history, without file contents. With a shallow clone it could not complete, the build goes
on and publishes no dates at all. The landing's date is the newest commit to its sources
(`LANDING_SOURCES` in `astro.config.mjs`).

## Docs

Pages live in `src/content/docs/docs/`; `features/now.mdx` is `/docs/features/now/`. The
sidebar order is explicit in `astro.config.mjs`: a new page needs its file and a sidebar
entry. Pages that use components or tabs are `.mdx`. Feature pages show each task in
`<Tabs syncKey="interface">` with the tabs `App`, `CLI`, `MCP` (the reader's choice is kept
in `localStorage` and applied on every page with that key). See the docs'
[Contributing page](src/content/docs/docs/contributing.mdx) for the writing rules.
Search is Pagefind, built at the end of `pnpm build`.

## Refresh the captures

The images in `public/shots/` are the app's own UI: dark for the landing page (it has
no light theme), light and dark for the docs (`public/shots/docs/`). `pnpm shots`
captures the 1120 × 720 window at 2x (2240 px wide); the set in the repository is
1600 px wide. A figure scales to the page, so both sizes can sit side by side. When the
app's look changes:

```bash
pnpm --dir ../app dev        # in one terminal, serves the UI with fixture data on :1420
pnpm shots                   # in another; needs Google Chrome, or CHROME=/path/to/chrome
```

## Deploy (Cloudflare Pages)

Connect the repository and use:

| Setting | Value |
|---|---|
| Root directory | `site` |
| Build command | `pnpm build` |
| Build output directory | `dist` |
| Node version | from `.node-version` (22) |

`public/_headers` sets long cache lifetimes for hashed assets (`/_astro/`) and the captures. No
functions, no environment variables, no analytics. The build command also fetches the
repository's history when the clone is shallow (see Dates above); nothing to set up.

## Dependencies

| Package | Why | License |
|---|---|---|
| `@phosphor-icons/react` | the interface icons | MIT |
| `@fontsource-variable/geist`, `-geist-mono` | self-hosted Geist, same mono the app uses | MIT (fonts OFL 1.1) |
| `simple-icons` | brand marks in the "works with" row, same source as the app | CC0 |
| `astro` | static site build | MIT |
| `@astrojs/starlight` | the docs: layout, sidebar, tabs, Pagefind search | MIT |
| `@astrojs/react` | renders the landing's React code as an island | MIT |
| `@astrojs/sitemap` | the sitemap; Starlight already installs it, declared here to add `lastmod` | MIT |
