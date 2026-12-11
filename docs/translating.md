# Translating Yardmaster

Yardmaster's app is in English by default. Every string the app shows lives in JSON
files under `app/src/locales/<language>/`, one file per area of the app:

| File            | What it holds                                                    |
| --------------- | ---------------------------------------------------------------- |
| `common.json`   | Buttons, states, and words used everywhere (Cancel, Copy, Retry) |
| `shell.json`    | Window frame, sidebar, popover header, command palette, menus    |
| `settings.json` | Settings, menu-bar and popover customisation                     |
| `now.json`      | The Now tab: tiles, agent sessions, disk                         |
| `ports.json`    | Port rows and their detail panel                                 |
| `usage.json`    | Limits and tokens                                                |
| `reclaim.json`  | Reclaim: disk space and cleanup                                  |
| `config.json`   | Config: MCP servers, skills, rules, hooks, permissions           |
| `history.json`  | History: past sessions, search, activity                         |
| `hygiene.json`  | Hygiene: credentials and risky actions                           |
| `spotlight.json`| Spotlight (macOS): folders kept out of the index                 |

English (`en`) is the source. Each other language has the same files with the same
keys; an empty string (`""`) means "not translated yet" and the app shows English for
it. A language appears in Settings → Appearance → Language once 60 % of it is
translated.

## Translate a language

1. Find the language's tracking issue (label `translation`) and say you are working on it,
   so two people do not translate the same file.
2. Fill in the empty strings in `app/src/locales/<code>/*.json`. One file per pull
   request is fine.
3. Check your work: `cd app && pnpm i18n:check`. Try it: `pnpm dev` opens the UI in a
   browser with sample data; pick your language in Settings → Appearance.

Rules for the strings:

- Keep `{{placeholders}}` exactly as they are; move them where your grammar needs them.
  `"Stopped {{name}}"` → `"{{name}} durduruldu"`.
- Keep `<tags>` such as `<code>…</code>` or `<b>…</b>` around the matching words.
- Plurals: English has `key_one` and `key_other`. Your language needs the forms its
  grammar has (`pnpm i18n:sync` adds them: Russian gets `_one`, `_few`, `_many`,
  `_other`; Japanese only `_other`). `{{count}}` is the number.
- Do not translate product and agent names (Yardmaster, Claude Code, Codex, Cursor,
  Gemini, MCP), commands, paths, file names, or keyboard keys.
- Keep it short: most strings sit in narrow rows and buttons.

Some text still comes from Yardmaster's Rust core in English (session labels, the reason
an item cannot be cleaned, findings). That part is not translatable yet.

## Add a language

Add a line to `app/src/i18n/locales.json` (BCP 47 code, English name, native name), run
`cd app && pnpm i18n:sync` to create the folder with every key empty, and open a pull
request. Right-to-left languages also need layout work; open an issue first.

## For developers: adding text to the app

Never write user-visible text straight into a component. Add the English string to the
right namespace file in `app/src/locales/en/`, then use it:

```tsx
import { useT } from "../i18n";

function StopButton({ name, count }: { name: string; count: number }) {
  const { t, rich, lang } = useT(); // re-renders when the language changes
  return (
    <>
      <Button>{t("ports.stop")}</Button>
      <span>{t("ports.stopped", { name })}</span>
      <span>{t("ports.portCount", { count })}</span>
      <p>{rich("ports.runOnce", { cmd: "claude" }, { code: (s) => <code>{s}</code> })}</p>
      <span>{bytes.toLocaleString(lang)}</span>
    </>
  );
}
```

```json
{
  "stop": "Stop",
  "stopped": "Stopped {{name}}",
  "portCount_one": "{{count}} port",
  "portCount_other": "{{count}} ports",
  "runOnce": "Run <code>{{cmd}}</code> once"
}
```

- Keys are `<namespace>.<key>`; inside a file, keys are flat camelCase with dots for
  grouping (`"theme.title"`), never ending in `_one`, `_other`, … unless they are a
  plural form. TypeScript checks every key against the English files.
- Call `useT()` in each component that shows text, and call `t` while rendering, never at
  module level (a constant built at import time would not change with the language).
  Plain helpers may import `t` and call it, as long as a component calls them while
  rendering.
- Build sentences in the string, not by joining pieces in code; word order differs
  between languages. Use plurals instead of `count === 1 ? "" : "s"`.
- Dates and numbers: pass `lang` to `Intl` / `toLocaleString`.
- Add only English and Turkish (`tr` is kept complete; CI fails on an empty Turkish
  string), then run `pnpm i18n:sync` to add the new keys to every other language, and
  `pnpm i18n:check`.

## Turkish glossary

Turkish is maintained in the repository; use these terms so the app reads as one voice.

| English              | Türkçe                 |
| -------------------- | ---------------------- |
| agent                | ajan                   |
| session              | oturum                 |
| port                 | port                   |
| Now (tab)            | Şimdi                  |
| Reclaim (tab)        | Alan Kazan             |
| History (tab)        | Geçmiş                 |
| Usage (tab)          | Kullanım               |
| Config (tab)         | Yapılandırma           |
| Hygiene (tab)        | Hijyen                 |
| Settings             | Ayarlar                |
| limit                | limit                  |
| token                | token                  |
| Trash                | Çöp Sepeti             |
| clean / cleanup      | temizle / temizlik     |
| cache                | önbellek               |
| build output         | derleme çıktısı        |
| leftover (process)   | kalıntı süreç          |
| transcript           | konuşma kaydı          |
| credential           | kimlik bilgisi         |
| MCP server           | MCP sunucusu           |
| skill                | skill                  |
| rule file            | kural dosyası          |
| hook                 | hook                   |
| permissions          | izinler                |
| menu bar             | menü çubuğu            |
| popover              | açılır panel           |
| main window          | ana pencere            |
| dry run / preview    | önizleme               |
| stop (a process)     | durdur                 |
| force stop           | zorla durdur           |
| restore              | geri yükle             |

Tone: short, neutral, no exclamation marks. Buttons are imperatives (`Kaydet`, `Durdur`,
`Temizle`); status lines are past or present tense (`Durduruldu`, `Taranıyor…`).
