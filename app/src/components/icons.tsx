import { useId, type CSSProperties } from "react";
import * as si from "simple-icons";
import { vendorColor } from "./ui";

/*
  Icon set: 16px, 1.5px strokes, round joins, hand-drawn so every glyph shares one
  weight. Runtime glyphs come from simple-icons (CC0) and are rendered monochrome.
*/

const stroke = {
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 1.5,
  strokeLinecap: "round",
  strokeLinejoin: "round",
} as const;

function Svg({ children, size = 16 }: { children: React.ReactNode; size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" {...stroke} aria-hidden>
      {children}
    </svg>
  );
}

export const Icon = {
  Eye: ({ off = false }: { off?: boolean }) => (
    <Svg>
      <path d="M1.5 8s2.3-4 6.5-4 6.5 4 6.5 4-2.3 4-6.5 4S1.5 8 1.5 8Z" />
      <circle cx="8" cy="8" r="2" />
      {off && <path d="M3 3l10 10" />}
    </Svg>
  ),
  Plus: () => (
    <Svg>
      <path d="M8 3v10M3 8h10" />
    </Svg>
  ),
  Refresh: () => (
    <Svg>
      <path d="M13.2 8a5.2 5.2 0 1 1-1.5-3.7" />
      <path d="M13.2 2.8v3h-3" />
    </Svg>
  ),
  Pin: () => (
    <Svg>
      <path d="M6 2.5h4l-.6 4 2.1 2V10H4.5V8.5l2.1-2L6 2.5Z" />
      <path d="M8 10v3.5" />
    </Svg>
  ),
  Gear: () => (
    <Svg>
      <path d="M14.48 6.74 L14.48 9.26 L12.90 9.00 L12.17 10.76 L13.47 11.69 L11.69 13.47 L10.76 12.17 L9.00 12.90 L9.26 14.48 L6.74 14.48 L7.00 12.90 L5.24 12.17 L4.31 13.47 L2.53 11.69 L3.83 10.76 L3.10 9.00 L1.52 9.26 L1.52 6.74 L3.10 7.00 L3.83 5.24 L2.53 4.31 L4.31 2.53 L5.24 3.83 L7.00 3.10 L6.74 1.52 L9.26 1.52 L9.00 3.10 L10.76 3.83 L11.69 2.53 L13.47 4.31 L12.17 5.24 L12.90 7.00Z" />
      <circle cx="8" cy="8" r="2.1" />
    </Svg>
  ),
  Chat: () => (
    <Svg>
      <path d="M2.5 4.5A1.5 1.5 0 0 1 4 3h8a1.5 1.5 0 0 1 1.5 1.5v5A1.5 1.5 0 0 1 12 11H7l-3 2.5V11h0A1.5 1.5 0 0 1 2.5 9.5v-5Z" />
    </Svg>
  ),
  Sun: () => (
    <Svg>
      <circle cx="8" cy="8" r="2.6" />
      <path d="M8 1.8v1.4M8 12.8v1.4M1.8 8h1.4M12.8 8h1.4M3.6 3.6l1 1M11.4 11.4l1 1M3.6 12.4l1-1M11.4 4.6l1-1" />
    </Svg>
  ),
  Monitor: () => (
    <Svg>
      <rect x="2" y="3" width="12" height="8.5" rx="1.5" />
      <path d="M6 14h4M8 11.5V14" />
    </Svg>
  ),
  Search: () => (
    <Svg>
      <circle cx="7" cy="7" r="4.2" />
      <path d="M10.2 10.2 13.5 13.5" />
    </Svg>
  ),
  Chevron: ({ open = false }: { open?: boolean }) => (
    <Svg>
      <path d={open ? "M4 6l4 4 4-4" : "M6 4l4 4-4 4"} />
    </Svg>
  ),
  /** Limit styles: a ring, a bar, a figure. */
  LimitRing: () => (
    <Svg>
      <circle cx="8" cy="8" r="5.5" />
      <path d="M8 2.5A5.5 5.5 0 0 1 13.5 8" strokeWidth="2.4" />
    </Svg>
  ),
  LimitBar: () => (
    <Svg>
      <path d="M2.5 5.5h11M2.5 10.5h11" />
      <path d="M2.5 5.5h6" strokeWidth="2.4" />
      <path d="M2.5 10.5h3.5" strokeWidth="2.4" />
    </Svg>
  ),
  LimitNumber: () => (
    <Svg>
      <path d="M6.5 3 5 13M11 3 9.5 13M3 6h10.5M2.5 10h10.5" />
    </Svg>
  ),
  ChevronLeft: () => (
    <Svg>
      <path d="M10 4 6 8l4 4" />
    </Svg>
  ),
  ChevronRight: () => (
    <Svg>
      <path d="M6 4l4 4-4 4" />
    </Svg>
  ),
  Star: ({ filled = false }: { filled?: boolean }) => (
    <svg
      width="14"
      height="14"
      viewBox="0 0 16 16"
      {...stroke}
      fill={filled ? "currentColor" : "none"}
      aria-hidden
    >
      <path d="M8 1.8l1.9 3.9 4.3.6-3.1 3 .7 4.3L8 11.6l-3.8 2 .7-4.3-3.1-3 4.3-.6L8 1.8Z" />
    </svg>
  ),
  Moon: () => (
    <Svg>
      <path d="M13 9.6A5.5 5.5 0 0 1 6.4 3a5.5 5.5 0 1 0 6.6 6.6Z" />
    </Svg>
  ),
  Globe: () => (
    <Svg>
      <circle cx="8" cy="8" r="6" />
      <path d="M2 8h12M8 2c2 2.2 2 9.8 0 12M8 2C6 4.2 6 11.8 8 14" />
    </Svg>
  ),
  External: () => (
    <Svg>
      <path d="M6.5 3.5H3.5v9h9V9.5" />
      <path d="M9 3h4v4M13 3 7.5 8.5" />
    </Svg>
  ),
  Copy: () => (
    <Svg>
      <rect x="5.5" y="5.5" width="8" height="8" rx="1.5" />
      <path d="M10.5 5.5v-2a1 1 0 0 0-1-1h-6a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2" />
    </Svg>
  ),
  Download: () => (
    <Svg>
      <path d="M8 2.5v7.5M4.75 6.75 8 10l3.25-3.25" />
      <path d="M3 11.5v1a1 1 0 0 0 1 1h8a1 1 0 0 0 1-1v-1" />
    </Svg>
  ),
  Folder: () => (
    <Svg>
      <path d="M2 4.5A1.5 1.5 0 0 1 3.5 3h3l1.5 1.5h4.5A1.5 1.5 0 0 1 14 6v5.5a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 2 11.5v-7Z" />
    </Svg>
  ),
  Terminal: () => (
    <Svg>
      <rect x="2" y="3" width="12" height="10" rx="1.5" />
      <path d="M5 6.5 7 8l-2 1.5M8.5 9.5h3" />
    </Svg>
  ),
  Code: () => (
    <Svg>
      <path d="M5.5 4.5 2 8l3.5 3.5M10.5 4.5 14 8l-3.5 3.5M9 3 7 13" />
    </Svg>
  ),
  Stop: () => (
    <Svg>
      <rect x="3.5" y="3.5" width="9" height="9" rx="2" />
    </Svg>
  ),
  Bolt: () => (
    <Svg>
      <path d="M9 1.5 3.5 9h4L7 14.5 12.5 7h-4L9 1.5Z" />
    </Svg>
  ),
  Close: () => (
    <Svg>
      <path d="M4 4l8 8M12 4l-8 8" />
    </Svg>
  ),
  Check: () => (
    <Svg>
      <path d="M3 8.5 6.5 12 13 4.5" />
    </Svg>
  ),
  Tag: () => (
    <Svg>
      <path d="M2.5 8.5V3.5a1 1 0 0 1 1-1h5l5 5-5.5 5.5-5.5-4.5Z" />
      <circle cx="6" cy="6" r="1" />
    </Svg>
  ),
  Sidebar: () => (
    <Svg>
      <rect x="2" y="3" width="12" height="10" rx="1.6" />
      <path d="M6 3v10" />
    </Svg>
  ),
  Window: () => (
    <Svg>
      <rect x="2" y="3" width="12" height="10" rx="1.6" />
      <path d="M2 6h12M6 6v7" />
    </Svg>
  ),
  Clock: () => (
    <Svg>
      <circle cx="8" cy="8" r="5.6" />
      <path d="M8 4.8V8l2.2 1.5" />
    </Svg>
  ),
  Disk: () => (
    <Svg>
      <ellipse cx="8" cy="4.2" rx="5" ry="1.8" />
      <path d="M3 4.2v7.6c0 1 2.2 1.8 5 1.8s5-.8 5-1.8V4.2" />
      <path d="M3 8c0 1 2.2 1.8 5 1.8s5-.8 5-1.8" />
    </Svg>
  ),
  Chart: () => (
    <Svg>
      <path d="M2.5 13.5h11" />
      <path d="M4.5 11V8M8 11V4M11.5 11V6.5" />
    </Svg>
  ),
  Sliders: () => (
    <Svg>
      <path d="M2.5 5h11M2.5 11h11" />
      <circle cx="10" cy="5" r="1.6" />
      <circle cx="6" cy="11" r="1.6" />
    </Svg>
  ),
  Shield: () => (
    <Svg>
      <path d="M8 2 13 3.8v4c0 3-2.2 5-5 6.2-2.8-1.2-5-3.2-5-6.2v-4L8 2Z" />
      <path d="m5.8 8 1.6 1.6L10.4 6.6" />
    </Svg>
  ),
  Sparkle: () => (
    <Svg>
      <path d="M8 2.5 9.3 6.7 13.5 8 9.3 9.3 8 13.5 6.7 9.3 2.5 8l4.2-1.3L8 2.5Z" />
    </Svg>
  ),
  Hammer: () => (
    <Svg>
      <path d="M3 5.5 6.5 2h3l1 1.5L8.5 5.5" />
      <path d="M7 4 13.5 10.5l-1.5 1.5L5.5 5.5" />
      <path d="M3 5.5 4.5 7" />
    </Svg>
  ),
  Phone: () => (
    <Svg>
      <rect x="4.5" y="1.8" width="7" height="12.4" rx="1.6" />
      <path d="M7.2 12h1.6" />
    </Svg>
  ),
  Package: () => (
    <Svg>
      <path d="M8 1.8 13.5 4.6v6.8L8 14.2 2.5 11.4V4.6L8 1.8Z" />
      <path d="M2.5 4.6 8 7.4l5.5-2.8M8 7.4v6.8" />
    </Svg>
  ),
  Wrench: () => (
    <Svg>
      <path d="M10.3 2.2a3.2 3.2 0 0 0-3.6 4.3L2.4 10.8a1.3 1.3 0 0 0 1.8 1.8l4.3-4.3a3.2 3.2 0 0 0 4.3-3.6l-1.9 1.9-1.6-.4-.4-1.6 1.4-2.4Z" />
    </Svg>
  ),
  Layers: () => (
    <Svg>
      <path d="M8 2 14 5 8 8 2 5 8 2Z" />
      <path d="m2 8 6 3 6-3M2 11l6 3 6-3" />
    </Svg>
  ),
  Trash: () => (
    <Svg>
      <path d="M2.8 4.2h10.4M6.2 4.2V2.8h3.6v1.4" />
      <path d="M4 4.2l.7 9h6.6l.7-9" />
    </Svg>
  ),
  Grid: () => (
    <Svg>
      <rect x="2.5" y="2.5" width="4.5" height="4.5" rx="1" />
      <rect x="9" y="2.5" width="4.5" height="4.5" rx="1" />
      <rect x="2.5" y="9" width="4.5" height="4.5" rx="1" />
      <rect x="9" y="9" width="4.5" height="4.5" rx="1" />
    </Svg>
  ),
};

/* --- runtime glyph -------------------------------------------------------------- */

interface Glyph {
  path: string;
  title: string;
}

const byFramework: Record<string, Glyph> = {
  "Next.js": si.siNextdotjs,
  Nuxt: si.siNuxt,
  Remix: si.siRemix,
  Astro: si.siAstro,
  SvelteKit: si.siSvelte,
  Angular: si.siAngular,
  Vite: si.siVite,
  Expo: si.siExpo,
  Storybook: si.siStorybook,
  Express: si.siExpress,
  Fastify: si.siFastify,
  NestJS: si.siNestjs,
  Hono: si.siHono,
  Electron: si.siElectron,
  Django: si.siDjango,
  FastAPI: si.siFastapi,
  Flask: si.siFlask,
  Rails: si.siRubyonrails,
  Laravel: si.siLaravel,
  Symfony: si.siSymfony,
  Phoenix: si.siPhoenixframework,
  "Spring Boot": si.siSpring,
  "ASP.NET Core": si.siDotnet,
  Gin: si.siGin,
};

const byProcess: Array<[RegExp, Glyph]> = [
  [/^node/i, si.siNodedotjs],
  [/^bun/i, si.siBun],
  [/^deno/i, si.siDeno],
  [/^python/i, si.siPython],
  [/^ruby/i, si.siRuby],
  [/^php/i, si.siPhp],
  [/^java$|^java\b/i, si.siOpenjdk],
  [/^(go|gopls)$/i, si.siGo],
  [/^(cargo|rustc)/i, si.siRust],
  [/^(postgres|pg_)/i, si.siPostgresql],
  [/^(mysqld|mariadbd)/i, si.siMysql],
  [/^redis/i, si.siRedis],
  [/^mongod/i, si.siMongodb],
  [/^nginx/i, si.siNginx],
  [/^caddy/i, si.siCaddy],
  [/^ollama/i, si.siOllama],
  [/docker|com\.docker/i, si.siDocker],
  [/^dotnet/i, si.siDotnet],
  [/^(mix|beam|erl)/i, si.siElixir],
];

function findGlyph(process: string, framework: string | null): Glyph | null {
  if (framework) {
    const key = framework.replace(/\s+\d+$/, "");
    const hit = byFramework[key];
    if (hit) return hit;
  }
  for (const [re, glyph] of byProcess) {
    if (re.test(process)) return glyph;
  }
  return null;
}

/* --- opener icons ------------------------------------------------------------- */

/** simple-icons fallbacks for editors and terminals whose real icon could not be read. */
const openerGlyphs: Record<string, Glyph> = {
  cursor: si.siCursor,
  windsurf: si.siWindsurf,
  zed: si.siZedindustries,
  sublime: si.siSublimetext,
  ghostty: si.siGhostty,
  iterm: si.siIterm2,
  warp: si.siWarp,
  alacritty: si.siAlacritty,
  wezterm: si.siWezterm,
  "x-terminal": si.siGnometerminal,
};

/** 16px icon for an "Open in …" target: the real app icon, else a brand glyph, else a
 *  generic editor/terminal mark. */
export function OpenerIcon({ id, name, kind, icon }: { id: string; name: string; kind: "editor" | "terminal"; icon: string | null }) {
  if (icon) {
    return <img src={icon} alt="" width={16} height={16} className="h-4 w-4 rounded-[3px]" draggable={false} />;
  }
  const glyph = openerGlyphs[id];
  if (glyph) {
    return (
      <svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor" aria-hidden>
        <title>{name}</title>
        <path d={glyph.path} />
      </svg>
    );
  }
  return kind === "editor" ? <Icon.Code /> : <Icon.Terminal />;
}

/** 24px tile with the runtime or framework mark; falls back to a terminal prompt. */
export function RuntimeTile({
  process,
  framework,
  muted = false,
}: {
  process: string;
  framework: string | null;
  muted?: boolean;
}) {
  const glyph = findGlyph(process, framework);
  return (
    <span
      className={`grid h-6 w-6 shrink-0 place-items-center rounded-sm bg-muted ${
        muted ? "text-muted-foreground" : "text-soft-foreground"
      }`}
      title={glyph?.title ?? process}
      aria-hidden
    >
      {glyph ? (
        <svg width="13" height="13" viewBox="0 0 24 24" fill="currentColor">
          <path d={glyph.path} />
        </svg>
      ) : (
        <svg width="13" height="13" viewBox="0 0 16 16" {...stroke}>
          <path d="M3 4.5 6.5 8 3 11.5M8 11.5h5" />
        </svg>
      )}
    </span>
  );
}

/* --- agent tiles ---------------------------------------------------------------- */

/** Brand glyphs by serde agent name; agents without a simple-icons mark get a prompt. */
const agentGlyphs: Record<string, Glyph> = {
  "claude-code": si.siClaude,
  "claude-desktop": si.siClaude,
  "gemini-cli": si.siGooglegemini,
  "copilot-cli": si.siGithubcopilot,
  cursor: si.siCursor,
  "opencode": si.siOpencode,
  pi: si.siPi,
  "qwen-code": si.siQwen,
  "kimi-code": si.siKimi,
};

/** 24px tile with the agent's mark, same shape as `RuntimeTile`. */
export function AgentTile({ agent, label, muted = false }: { agent: string; label: string; muted?: boolean }) {
  const glyph = agentGlyphs[agent];
  return (
    <span
      data-muted={muted || undefined}
      className={`agent-tile grid h-6 w-6 shrink-0 place-items-center rounded-sm bg-muted ${muted ? "text-muted-foreground" : "text-soft-foreground"}`}
      style={{ "--agent-color": vendorColor(agent) } as CSSProperties}
      title={label}
      aria-hidden
    >
      {glyph ? (
        <svg width="13" height="13" viewBox="0 0 24 24" fill="currentColor">
          <path d={glyph.path} />
        </svg>
      ) : (
        <svg width="13" height="13" viewBox="0 0 16 16" {...stroke}>
          <path d="M3 4.5 6.5 8 3 11.5M8 11.5h5" />
        </svg>
      )}
    </span>
  );
}

/*
  The brand mark: a mower on a patch of lawn, the same shape as the menu-bar glyph
  (app/src-tauri/src/glyph.rs). Holes are cut with a mask so it sits on any surface.
*/
const MARK_FRAME = "translate(18 18) scale(0.97) translate(-18.2 -17.9)";
const MARK_BODY =
  "M3 14.6C3.4 11.4 5.4 9.8 7.8 9.8L19.9 9.6C24.2 9.6 28 10.8 29.8 12.3C31.4 13.6 32.9 16 32.9 18.2L32.9 20.9C32.9 21.3 32.6 21.6 32.2 21.6L4.4 21.6C3.6 21.6 3 21 3 20.2Z";
const MARK_VISOR =
  "M21.6 13.3L30.9 13.3C31.3 13.3 31.6 13.6 31.7 14L32.2 16.9C32.3 17.4 31.9 17.8 31.5 17.8L22.6 17.8C22.2 17.8 21.9 17.5 21.8 17.1L21.1 14C21 13.6 21.2 13.3 21.6 13.3Z";
const MARK_PROMPT = "26.9,14.2 28.9,15.55 26.9,16.9";
const MARK_GRASS = [
  "M1 26.4L1 25.4L2.7 23.45L4.4 25.11L6.1 23.19L7.8 24.89L9.5 23L11.2 24.73L12.9 22.87L14.6 24.63L16.3 22.81L18 24.6L19.7 22.81L21.4 24.63L23.1 22.87L24.8 24.73L26.5 23L28.2 24.89L29.9 23.19L31.6 25.11L33.3 23.45L35 25.4L35 26.4L31.6 26.69L28.2 26.91L24.8 27.07L21.4 27.17L18 27.2L14.6 27.17L11.2 27.07L7.8 26.91L4.4 26.69L1 26.4Z",
  "M0.08 24.9Q-0.28 23 -0.51 21.44Q1.63 23.34 1.78 24.9ZM2.63 24.9Q2.96 22.74 4.82 20.96Q4.46 23.13 4.33 24.9ZM1.31 24.9Q1.36 22.26 2.39 20.1Q3.11 22.74 3.09 24.9Z",
  "M32.15 24.7Q31.73 22.48 31.37 20.67Q33.78 22.89 33.95 24.7ZM34.85 24.7Q35.24 22.17 37.32 20.11Q36.81 22.63 36.65 24.7ZM33.45 24.7Q33.51 21.62 34.62 19.1Q35.37 22.18 35.34 24.7Z",
];

/** Brand mark in `currentColor`; `accent` paints the `>` prompt in the accent, as on the app icon. */
export function Mark({ size = 20, accent = false }: { size?: number; accent?: boolean }) {
  const id = `mark${useId().replace(/[^a-zA-Z0-9_-]/g, "")}`;
  const prompt = (stroke: string) => (
    <polyline
      points={MARK_PROMPT}
      fill="none"
      stroke={stroke}
      strokeWidth={1.7}
      strokeLinecap="round"
      strokeLinejoin="round"
    />
  );
  return (
    <svg width={size} height={size} viewBox="0 0 36 36" aria-hidden className="shrink-0">
      <mask id={id} maskUnits="userSpaceOnUse" x="0" y="0" width="36" height="36">
        <g transform={MARK_FRAME}>
          <path d={MARK_BODY} fill="#fff" />
          <path d={MARK_VISOR} fill="#000" />
          {!accent && prompt("#fff")}
          <circle cx="7.7" cy="18.8" r="6.4" fill="#000" />
          <circle cx="7.7" cy="18.8" r="4.9" fill="#fff" />
          <circle cx="19.9" cy="21.2" r="4.6" fill="#000" />
          <circle cx="19.9" cy="21.2" r="3.2" fill="#fff" />
          {MARK_GRASS.map((d) => (
            <path key={`h${d}`} d={d} fill="#000" stroke="#000" strokeWidth={1.7} strokeLinejoin="round" />
          ))}
          {MARK_GRASS.map((d) => (
            <path key={d} d={d} fill="#fff" />
          ))}
        </g>
      </mask>
      <rect width="36" height="36" fill="currentColor" mask={`url(#${id})`} />
      {accent && <g transform={MARK_FRAME}>{prompt("var(--primary)")}</g>}
    </svg>
  );
}
