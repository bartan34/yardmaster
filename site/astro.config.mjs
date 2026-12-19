import { defineConfig } from "astro/config";
import starlight from "@astrojs/starlight";
import react from "@astrojs/react";
import sitemap from "@astrojs/sitemap";
import tailwindcss from "@tailwindcss/vite";
import { existsSync } from "node:fs";
import { hasFullHistory, lastCommitDates } from "./scripts/history.mjs";

// One build for getyardmaster.app: the landing page (src/pages/index.astro, one React
// island) and the docs (Starlight, src/content/docs/docs/ so URLs start with /docs/).
// Cloudflare Pages deploys `dist/`. Tailwind is imported only by the landing page
// (src/styles/landing.css); Starlight pages load docs.css and Starlight's own styles.
const SOCIAL_IMAGE = "https://getyardmaster.app/shots/og-dark.png";
const SOCIAL_IMAGE_ALT =
  "Yardmaster, mission control for the AI coding agents on your machine, beside the app's Now screen: live sessions, ports, tokens, and plan limits.";

// Dates from git ("Last updated", `dateModified`, the sitemap's `lastmod`) are
// published only when the whole history is here; a shallow clone would date every
// page at its newest commit (scripts/history.mjs, which `pnpm build` runs first).
const HISTORY = hasFullHistory();
const DATES = HISTORY ? lastCommitDates() : new Map();
// What the landing page is built from, as paths from site/.
const LANDING_SOURCES = [
  "src/pages/index.astro",
  "src/Landing.tsx",
  "src/App.tsx",
  "src/content.ts",
  "src/sections/",
  "src/components/landing/",
  "src/components/ui.tsx",
  "src/styles/landing.css",
];

/** When a page of the built site last changed: the same date a docs page shows. */
function lastModified(url) {
  const path = new URL(url).pathname.replace(/^\/|\/$/g, "");
  let time = 0;
  if (path === "") {
    for (const [file, at] of DATES) {
      if (at > time && LANDING_SOURCES.some((source) => file.startsWith(source))) time = at;
    }
  } else {
    const base = `src/content/docs/${path}`;
    const file = [`${base}.mdx`, `${base}.md`, `${base}/index.mdx`, `${base}/index.md`].find((f) =>
      existsSync(new URL(f, import.meta.url)),
    );
    time = (file && DATES.get(file)) || 0;
  }
  return time ? new Date(time).toISOString() : undefined;
}

export default defineConfig({
  site: "https://getyardmaster.app",
  server: { port: 5180 },
  integrations: [
    react(),
    // Starlight adds its own sitemap only when none is here; this one adds `lastmod`.
    sitemap({
      serialize(item) {
        const lastmod = lastModified(item.url);
        return lastmod ? { ...item, lastmod } : item;
      },
    }),
    starlight({
      title: "Yardmaster",
      description:
        "Mission control for the AI coding agents on your machine. Documentation for the app, the CLI, and the MCP server.",
      logo: { src: "./public/favicon.svg", alt: "Yardmaster" },
      favicon: "/favicon.svg",
      social: [
        { icon: "github", label: "GitHub", href: "https://github.com/bartan34/yardmaster" },
      ],
      editLink: { baseUrl: "https://github.com/bartan34/yardmaster/edit/main/site/" },
      lastUpdated: HISTORY,
      pagefind: true,
      customCss: ["./src/styles/docs.css"],
      components: {
        SiteTitle: "./src/components/docs/SiteTitle.astro",
        Head: "./src/components/docs/Head.astro",
      },
      // Link previews of a docs page show the same picture as the landing page.
      head: [
        { tag: "meta", attrs: { property: "og:image", content: SOCIAL_IMAGE } },
        { tag: "meta", attrs: { property: "og:image:type", content: "image/png" } },
        { tag: "meta", attrs: { property: "og:image:width", content: "1200" } },
        { tag: "meta", attrs: { property: "og:image:height", content: "630" } },
        { tag: "meta", attrs: { property: "og:image:alt", content: SOCIAL_IMAGE_ALT } },
        { tag: "meta", attrs: { name: "twitter:image", content: SOCIAL_IMAGE } },
        { tag: "meta", attrs: { name: "twitter:image:alt", content: SOCIAL_IMAGE_ALT } },
        { tag: "meta", attrs: { name: "robots", content: "max-image-preview:large" } },
      ],
      sidebar: [
        {
          label: "Getting started",
          items: [
            { label: "What is Yardmaster", slug: "docs" },
            { label: "Install", slug: "docs/getting-started/install" },
            { label: "First five minutes", slug: "docs/getting-started/first-five-minutes" },
          ],
        },
        {
          label: "Features",
          items: [
            { label: "Now and ports", slug: "docs/features/now" },
            { label: "Usage and limits", slug: "docs/features/usage" },
            { label: "Reclaim", slug: "docs/features/reclaim" },
            { label: "History", slug: "docs/features/history" },
            {
              label: "Config",
              items: [
                { label: "Overview", slug: "docs/features/config" },
                { label: "MCP servers", slug: "docs/features/config/mcp-servers" },
                { label: "Skills", slug: "docs/features/config/skills" },
                { label: "Rules", slug: "docs/features/config/rules" },
              ],
            },
            { label: "Hygiene", slug: "docs/features/hygiene" },
          ],
        },
        {
          label: "Interfaces",
          items: [
            { label: "The app", slug: "docs/interfaces/app" },
            { label: "CLI reference", slug: "docs/reference/cli" },
            { label: "MCP reference", slug: "docs/reference/mcp" },
          ],
        },
        {
          label: "Concepts",
          items: [
            { label: "How attribution works", slug: "docs/concepts/attribution" },
            { label: "Supported agents", slug: "docs/concepts/supported-agents" },
            { label: "Where data lives", slug: "docs/concepts/data" },
          ],
        },
        { label: "Safety and privacy", slug: "docs/safety" },
        { label: "Troubleshooting", slug: "docs/troubleshooting" },
        { label: "Contributing", slug: "docs/contributing" },
      ],
    }),
  ],
  vite: { plugins: [tailwindcss()] },
  build: { format: "directory" },
});
