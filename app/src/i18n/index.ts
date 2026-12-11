import { Fragment, createElement, type ReactNode, useSyncExternalStore } from "react";
import { LOCALES, PICKER_COVERAGE, SOURCE_LOCALE, type LocaleInfo } from "./locales";
import type common from "../locales/en/common.json";
import type shell from "../locales/en/shell.json";
import type settings from "../locales/en/settings.json";
import type now from "../locales/en/now.json";
import type ports from "../locales/en/ports.json";
import type usage from "../locales/en/usage.json";
import type reclaim from "../locales/en/reclaim.json";
import type config from "../locales/en/config.json";
import type history from "../locales/en/history.json";
import type hygiene from "../locales/en/hygiene.json";
import type spotlight from "../locales/en/spotlight.json";

/**
 * A small i18n layer with no dependency. The files are i18next JSON v4 (flat keys per
 * namespace, `{{name}}` placeholders, plural forms as `key_one` / `key_other` / … by
 * `Intl.PluralRules`), so Weblate, Crowdin, and i18n editors can read them as they are.
 *
 * Keys are `<namespace>.<key>`: `t("settings.theme.title")` reads `"theme.title"` from
 * `locales/<lang>/settings.json`. A string that is missing or empty in the current
 * language falls back to English. Components call `useT()` so they re-render when the
 * language changes; `scripts/i18n.mjs` keeps every language's keys in step with English.
 */

export { LOCALES, SOURCE_LOCALE, type LocaleInfo } from "./locales";

interface Resources {
  common: typeof common;
  shell: typeof shell;
  settings: typeof settings;
  now: typeof now;
  ports: typeof ports;
  usage: typeof usage;
  reclaim: typeof reclaim;
  config: typeof config;
  history: typeof history;
  hygiene: typeof hygiene;
  spotlight: typeof spotlight;
}

type PluralSuffix = "zero" | "one" | "two" | "few" | "many" | "other";
type Base<K> = K extends `${infer B}_${PluralSuffix}` ? B : K;

/** Every key the English files define, with plural suffixes folded into their base. */
export type TKey = {
  [N in keyof Resources]: `${N}.${Base<keyof Resources[N] & string>}`;
}[keyof Resources];

/** Values for `{{name}}` placeholders; `count` also picks the plural form. */
export type TVars = Record<string, string | number>;

type Table = Record<string, string>;

// Every file of every language, bundled: the app works offline and a language switch
// never waits. Untranslated languages hold empty strings only, so this stays small.
const files = import.meta.glob<Table>("../locales/*/*.json", { eager: true, import: "default" });

const tables = new Map<string, Table>();
for (const [path, table] of Object.entries(files)) {
  const m = /\/locales\/([^/]+)\/([^/]+)\.json$/.exec(path);
  if (!m) continue;
  const [, lang = "", ns = ""] = m;
  const merged = tables.get(lang) ?? {};
  for (const [k, v] of Object.entries(table)) {
    if (typeof v === "string" && v !== "") merged[`${ns}.${k}`] = v;
  }
  tables.set(lang, merged);
}

const source = tables.get(SOURCE_LOCALE) ?? {};

/** The share of English strings that `code` translates, 0 to 1. */
export function coverage(code: string): number {
  if (code === SOURCE_LOCALE) return 1;
  const table = tables.get(code) ?? {};
  const keys = Object.keys(source);
  if (keys.length === 0) return 0;
  const done = keys.filter((k) => k in table).length;
  return done / keys.length;
}

/** Languages the picker offers: English and every language translated far enough. */
export function pickerLocales(): LocaleInfo[] {
  return LOCALES.filter((l) => coverage(l.code) >= PICKER_COVERAGE);
}

/**
 * The language to show for a setting: a locale code, or `"system"` for the OS language
 * (exact match first, then the same base language, `de-AT` → `de`, `pt-PT` → `pt-BR`).
 * A language that is not translated far enough falls back to English.
 */
export function resolveLanguage(setting: string, preferred: readonly string[] = navigator.languages): string {
  const offered = pickerLocales().map((l) => l.code);
  const candidates = setting === "system" ? preferred : [setting];
  for (const want of candidates) {
    const exact = offered.find((c) => c.toLowerCase() === want.toLowerCase());
    if (exact) return exact;
    const base = want.split("-")[0]?.toLowerCase();
    const sameBase = offered.find((c) => c.split("-")[0]?.toLowerCase() === base);
    if (sameBase) return sameBase;
  }
  return SOURCE_LOCALE;
}

let current = SOURCE_LOCALE;
const listeners = new Set<() => void>();

/** The language strings are shown in now (a resolved code, never `"system"`). */
export function language(): string {
  return current;
}

/** Switch the language and re-render every component that called `useT()`. */
export function setLanguage(code: string) {
  if (code === current) return;
  current = code;
  for (const l of listeners) l();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Run `f` with strings read in `code`, without telling any component (for search aliases). */
export function withLanguage<T>(code: string, f: () => T): T {
  const saved = current;
  current = code;
  try {
    return f();
  } finally {
    current = saved;
  }
}

const pluralRules = new Map<string, Intl.PluralRules>();
function pluralCategory(lang: string, count: number): string {
  let rules = pluralRules.get(lang);
  if (!rules) {
    rules = new Intl.PluralRules(lang);
    pluralRules.set(lang, rules);
  }
  return rules.select(count);
}

function lookup(lang: string, key: string, count: number | undefined): string | undefined {
  const table = tables.get(lang);
  if (!table) return undefined;
  if (count !== undefined) {
    const form = table[`${key}_${pluralCategory(lang, count)}`] ?? table[`${key}_other`];
    if (form !== undefined) return form;
  }
  return table[key];
}

function raw(key: string, vars: TVars | undefined): string {
  const count = typeof vars?.count === "number" ? vars.count : undefined;
  const found = lookup(current, key, count) ?? lookup(SOURCE_LOCALE, key, count);
  if (found !== undefined) return found;
  if (import.meta.env.DEV) console.warn(`i18n: missing key ${key}`);
  return key;
}

const PLACEHOLDER = /\{\{\s*(\w+)\s*\}\}/g;

/** The string for `key` in the current language, with `{{name}}` filled from `vars`. */
export function t(key: TKey, vars?: TVars): string {
  const s = raw(key, vars);
  if (!vars) return s;
  return s.replace(PLACEHOLDER, (whole, name: string) => {
    const v = vars[name];
    return v === undefined ? whole : String(v);
  });
}

const RICH = /<(\w+)>([\s\S]*?)<\/\1>|\{\{\s*(\w+)\s*\}\}/g;

/**
 * Like `t`, for a sentence with markup inside it. The translation marks parts with
 * `<name>…</name>` (no nesting) and `tags.name` renders each part; placeholders may be
 * React nodes too. `rich("x.runOnce", { cmd: "claude" }, { code: (s) => <code>{s}</code> })`
 * renders `"Run <code>{{cmd}}</code> once"` with a real `<code>` element.
 */
export function rich(
  key: TKey,
  vars: Record<string, ReactNode> = {},
  tags: Record<string, (children: ReactNode) => ReactNode> = {},
): ReactNode {
  const count = typeof vars.count === "number" ? vars.count : undefined;
  const s = raw(key, count === undefined ? undefined : { count });
  const fill = (text: string): ReactNode[] =>
    text.split(PLACEHOLDER).map((part, i) => (i % 2 === 1 ? (vars[part] ?? `{{${part}}}`) : part));
  const out: ReactNode[] = [];
  let last = 0;
  for (const m of s.matchAll(RICH)) {
    out.push(...fill(s.slice(last, m.index)));
    const [whole, tag, inner, name] = m;
    if (tag !== undefined) {
      const render = tags[tag];
      const children = fill(inner ?? "");
      out.push(render ? render(children) : children);
    } else if (name !== undefined) {
      out.push(vars[name] ?? whole);
    }
    last = m.index + whole.length;
  }
  out.push(...fill(s.slice(last)));
  return createElement(Fragment, null, ...out.map((node, i) => createElement(Fragment, { key: i }, node)));
}

/**
 * Subscribe a component to the language. Call it in every component that shows text so
 * it re-renders on a switch; `lang` is the code for `Intl` formatters
 * (`n.toLocaleString(lang)`).
 */
export function useT() {
  const lang = useSyncExternalStore(subscribe, language, language);
  return { t, rich, lang };
}
