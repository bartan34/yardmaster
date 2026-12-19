import type { ReactNode } from "react";
import { Icon } from "./icons";

/*
  Reclaim groups: one categorical colour (tokens `--group-*` in styles.css) and one
  glyph per group slug from `space_view::group_slug`. The colour is identity only,
  always beside the group's name; groups past the eight slots share `--group-other`.
*/

const COLOR: Record<string, string> = {
  xcode: "var(--group-xcode)",
  package_caches: "var(--group-package-caches)",
  android: "var(--group-android)",
  projects: "var(--group-projects)",
  editors: "var(--group-editors)",
  toolchains: "var(--group-toolchains)",
  local_ai: "var(--group-local-ai)",
  containers: "var(--group-containers)",
};

const GLYPH: Record<string, () => ReactNode> = {
  agent_data: Icon.Chat,
  xcode: Icon.Hammer,
  android: Icon.Phone,
  package_caches: Icon.Package,
  toolchains: Icon.Wrench,
  test_browsers: Icon.Globe,
  editors: Icon.Code,
  local_ai: Icon.Sparkle,
  containers: Icon.Layers,
  projects: Icon.Folder,
  downloads: Icon.Download,
  app_caches: Icon.Grid,
};

/** The group's colour as a CSS value. */
export function groupColor(id: string): string {
  return COLOR[id] ?? "var(--group-other)";
}

/** The group's glyph in its colour; decorative, its name sits beside it. */
export function GroupIcon({ id }: { id: string }) {
  const Glyph = GLYPH[id] ?? Icon.Disk;
  return (
    <span aria-hidden className="inline-flex shrink-0" style={{ color: groupColor(id) }}>
      <Glyph />
    </span>
  );
}

/** A small square swatch in the group's colour, for legends. */
export function GroupSwatch({ id }: { id: string }) {
  return <span aria-hidden className="size-2 shrink-0 rounded-[2px]" style={{ background: groupColor(id) }} />;
}

const TILE = { sm: "size-[22px] rounded-[6px]", md: "size-7 rounded-sm", lg: "size-9 rounded-md" } as const;

/** The group's glyph on a tile tinted with its colour (page heads, suggestion cards, lists). */
export function GroupTile({ id, size = "md" }: { id: string; size?: keyof typeof TILE }) {
  const Glyph = GLYPH[id] ?? Icon.Disk;
  const color = groupColor(id);
  return (
    <span
      aria-hidden
      className={`grid shrink-0 place-items-center ${TILE[size]}`}
      style={{ color, background: `color-mix(in oklab, ${color} 16%, transparent)` }}
    >
      <Glyph />
    </span>
  );
}
