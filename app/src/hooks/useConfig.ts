import { useEffect, useState } from "react";
import { getConfig } from "../lib/ipc";
import type { AppSettings, ConfigPayload } from "../types";

export const defaultSettings: AppSettings = {
  shortcut: "Alt+Shift+P",
  notify_new_ports: false,
  notify_orphans: false,
  notify_agents: true,
  notify_quota: true,
  hygiene_scan: "off",
  notify_hygiene: true,
  auto_clean: "off",
  auto_clean_targets: [],
  low_space_gb: 15,
  notify_low_space: false,
  notify_reclaim_worth: false,
  reclaim_worth_gb: 10,
  notify_reclaim_growth: false,
  reclaim_growth_gb: 5,
  reclaim_agent_folders: true,
  reclaim_roots: [],
  reclaim_exclude: [],
  reclaim_downloads: false,
  reclaim_scan: "daily",
  show_hidden: false,
  theme: "system",
  accent: "amber",
  panel_opacity: 95,
  text_size: "medium",
  text_weight: "regular",
  window_width: 400,
  window_height: 520,
  tray_icon: "mark",
  tray_count: "all",
  menu_bar: null,
  tray_pulse: true,
  tray_attention: true,
  colored_agent_icons: true,
  assistant: "claude",
  search_engine: "duckduckgo",
  claude_limits_source: "auto",
  keychain_access: "on_click",
  limits_refresh: "five_minutes",
  limits_show: "used",
  reset_style: "countdown",
  show_pace: true,
  cursor_limits_source: "off",
  codex_resets: false,
  gemini_local_limits: false,
  gemini_web_limits: false,
  gemini_cli_limits: false,
  prices_enabled: false,
  update_check: true,
  limits_order: [],
  limits_hidden: [],
  limits_windows_order: [],
  limits_windows_hidden: [],
  usage_limit_style: "ring",
  now_limit_style: "bar",
  now_tiles: [],
  now_tiles_hidden: [],
  now_limits_hidden: [],
  now_windows_hidden: [],
  popover_now: true,
  popover_sections: [],
  popover_sections_hidden: [],
  popover_sections_collapsed: [],
  popover_limit_windows: "closest",
  popover_limit_style: "bar",
  popover_limits_hidden: [],
  popover_windows_hidden: [],
  popover_pace: true,
  sidebar_pinned: false,
  skills_hidden_agents: [],
  claude_config_dir: null,
  language: "system",
  spotlight: { enabled: false, chosen: [], extra_paths: [], sample: true, impact_range: "total" },
};

const empty: ConfigPayload = {
  config: { protected: [], labels: {}, pins: [], hidden: [], app: defaultSettings, mcp: { disabled_tools: [] } },
  path: null,
  error: null,
  unread: null,
};

/**
 * Config as owned by the Rust side. `onConfig` from the ports subscription feeds updates
 * in; this hook only fetches the initial value.
 */
export function useConfig(latest: ConfigPayload | null) {
  const [initial, setInitial] = useState<ConfigPayload>(empty);

  useEffect(() => {
    let cancelled = false;
    getConfig()
      .then((c) => {
        if (!cancelled) setInitial(c);
      })
      .catch(() => {
        /* the Rust side reports config errors through the payload */
      });
    return () => {
      cancelled = true;
    };
  }, []);

  return latest ?? initial;
}
