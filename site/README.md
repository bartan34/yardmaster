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
astro.config.mjs        Astro, React, Starlight (sidebar, title, edit link), Tailwind (Vite plugin)
src/pages/index.astro   the landing page: <head> plus one React island (src/Landing.tsx)
src/Landing.tsx         ThemeProvider + App; src/sections, src/components, src/content.ts, src/theme.tsx
src/styles/landing.css  Tailwind and the landing's tokens; imported by index.astro only
src/content/docs/docs/  the docs (Markdown/MDX); the path is the URL
src/components/docs/    UiPath, Shot, SafetyNote, SiteTitle (docs components)
src/styles/docs.css     Starlight theme variables; loaded by docs pages only
public/                 static files (favicon.svg, shots/, _headers); same paths as before
scripts/                shots.mjs, demo-gif.mjs
```

The landing and the docs do not share CSS: Tailwind's reset is imported by the landing
only, and Starlight's styles by the docs only.

## Docs

Pages live in `src/content/docs/docs/`; `features/now.mdx` is `/docs/features/now/`. The
sidebar order is explicit in `astro.config.mjs`: a new page needs its file and a sidebar
entry. Pages that use components or tabs are `.mdx`. Feature pages show each task in
`<Tabs syncKey="interface">` with the tabs `App`, `CLI`, `MCP` (the reader's choice is kept
in `localStorage` and applied on every page with that key). See the docs'
[Contributing page](src/content/docs/docs/contributing.mdx) for the writing rules.
Search is Pagefind, built at the end of `pnpm build`.

## Refresh the captures

The images in `public/shots/` are the app's own UI, light and dark, at 2x. When the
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
functions, no environment variables, no analytics.

## Dependencies

| Package | Why | License |
|---|---|---|
| `@phosphor-icons/react` | the eight interface icons | MIT |
| `@fontsource-variable/geist`, `-geist-mono` | self-hosted Geist, same mono the app uses | MIT (fonts OFL 1.1) |
| `simple-icons` | brand marks in the "works with" row, same source as the app | CC0 |
| `astro` | static site build | MIT |
| `@astrojs/starlight` | the docs: layout, sidebar, tabs, Pagefind search | MIT |
| `@astrojs/react` | renders the landing's React code as an island | MIT |
