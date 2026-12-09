import { useLayoutEffect, useSyncExternalStore } from "react";
import { resolveLanguage, setLanguage } from "../i18n";
import type { AppSettings } from "../types";

const opacityListeners = new Set<() => void>();
let opacityPreview: number | null = null;

/** Live preview of `panel_opacity` while dragging its slider; pass `null` to restore the saved value. */
export function setPanelOpacityPreview(opacity: number | null): void {
  if (opacityPreview === opacity) return;
  opacityPreview = opacity;
  for (const listener of opacityListeners) listener();
}

function subscribeOpacity(listener: () => void): () => void {
  opacityListeners.add(listener);
  return () => {
    opacityListeners.delete(listener);
  };
}

/**
 * Push the appearance settings onto `<html>` as data attributes and one inline
 * variable; `styles.css` does the rest. "system" is resolved here with `matchMedia`
 * so the stylesheet needs a single dark block instead of a media query and a class.
 */
export function useAppearance(s: AppSettings) {
  const preview = useSyncExternalStore(subscribeOpacity, () => opacityPreview);
  const opacity = preview ?? s.panel_opacity;

  useLayoutEffect(() => {
    const root = document.documentElement;
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const applyTheme = () => {
      root.dataset.theme = s.theme === "system" ? (media.matches ? "dark" : "light") : s.theme;
    };
    applyTheme();
    media.addEventListener("change", applyTheme);
    root.dataset.accent = s.accent;
    root.dataset.text = s.text_size;
    root.dataset.weight = s.text_weight;
    if (s.colored_agent_icons) delete root.dataset.agentIcons;
    else root.dataset.agentIcons = "mono";
    root.style.setProperty("--panel-alpha", String(opacity / 100));
    return () => media.removeEventListener("change", applyTheme);
  }, [s.theme, s.accent, s.text_size, s.text_weight, opacity, s.colored_agent_icons]);
}

/**
 * Apply the interface language: the setting, or the OS language under "system" (followed
 * live when the OS language changes). Sets `<html lang>` for hyphenation and screen readers.
 */
export function useLanguage(setting: string) {
  useLayoutEffect(() => {
    const apply = () => {
      const lang = resolveLanguage(setting);
      setLanguage(lang);
      document.documentElement.lang = lang;
    };
    apply();
    window.addEventListener("languagechange", apply);
    return () => window.removeEventListener("languagechange", apply);
  }, [setting]);
}
