/** True on Apple platforms, where the shortcut modifier is ⌘ rather than Ctrl. */
export const IS_MAC =
  typeof navigator !== "undefined" && /Mac|iPhone|iPad/i.test(navigator.platform || navigator.userAgent);

/** Shortcut text written with macOS symbols, spelled for this OS (⌘1 → Ctrl+1). */
export function keys(text: string): string {
  return IS_MAC ? text : text.replace(/⌘/g, "Ctrl+").replace(/⇧/g, "Shift+");
}

/** Single keycap label written with macOS symbols (`⌘` → `Ctrl`, `⇧` → `Shift`). */
export function keyCap(symbol: string): string {
  return keys(symbol).replace(/\+$/, "");
}
