# Design system

How the tray app looks and why. Tokens live in `app/src/styles.css`; primitives in
`app/src/components/ui.tsx`; icons in `app/src/components/icons.tsx`.

## Stance

A calm instrument panel for the agents on your machine. The popover respects its
platform (system font, translucent surface, hairline separators) and earns its own
identity through tabular monospace numerals with character, a glyph tile on every row,
and colour used as *signal*. Quiet by default; loud only when something needs a
decision (a server reachable from the LAN, a process that survived SIGTERM, a limit
near its end, a refusal).

Numbers that change over time get a picture, in the manner of iStat Menus: thin
coloured bars, rings, and meters on the plain panel. The colour is in the data marks
only; chrome stays neutral. Native first, then colourful where the data is.

Not: gradients, glows, gridlines, 3D, mascots, badge rainbows, colour without words.

## Tokens

| Token | Light | Dark | Use |
|---|---|---|---|
| `panel` | warm paper over blur | cool graphite over blur | popover surface; alpha = `--panel-alpha` (setting, 70–100 %, default 95) |
| `surface` | warm paper | cool graphite | opaque twin of `panel` for the main window |
| `ink` / `ink-2` / `ink-3` | 20 % / 40 % / 50 % lightness | 96 % / 78 % / 66 % | text hierarchy; `ink-3` on `panel` stays ≥ 4.5:1 |
| `line`, `wash`, `wash-2`, `field`, `tile`, `raised` | black at 4.5–9 %, white 92 % | white at 5.5–10 %, white 16 % | separators, hover, inputs, glyph tiles, the raised thumb of a `Segmented` |
| `accent` | `oklch(66% c h)` | `oklch(80% 0.9c h)` | selection wash, focus ring, pin, LAN badge, brand mark |
| `accent-ink` | `oklch(42% …)` | `oklch(87% …)` | accent text on washes |
| `danger` | red | red | Stop, refusals |
| `live`, `db`, `docker` | green, violet, blue | same | the 6 px category dot only |
| `bar`, `bar-2` | solid greys | solid greys | the menu-bar mock in Settings only |
| `series-1` | accent hue at 58 % L | accent hue at 66 % L | first chart series (the accent itself is ~2.4:1 on paper) |
| `series-2` | per-preset hue at 52 % L | same at 60 % L | second chart series |
| `kind-1` … `kind-4` | `ink` at 85 / 55 / 32 / 16 % | same (follows `ink`) | token kinds in a price stack (output, cache writes, cache reads, input), and "other models" (`kind-3`) |
| `track` | black 8 % | white 10 % | unfilled ring, bar slot |
| `level-ok` / `level-warn` / `level-over` | blue / yellow / red | same, lighter | limit level of a ring or meter |
| `vendor-claude` / `-codex` / `-gemini` / `-opencode` / `-cursor` / `-antigravity` / `-pi` / `-qwen` / `-kimi` | terracotta / green / blue / pink / teal / purple / ochre / lime / crimson (hues 40, 165, 265, 330, 215, 295, 95, 125, 5) | same, lighter | an agent's dot and chart series |
| `text-figure` | 22 px | | the one figure of a `StatCard` |
| `text-hero` | 34 px | | the Usage page's KPI and agent-card numerals |

One accent. Its hue and chroma come from `--accent-h` / `--accent-c`, chosen by
`data-accent` on `<html>`: amber (default, the link LED on a network port, doubles as
"attention"), blue, green, violet, rose, teal, graphite (chroma 0). Lightness stays per
scheme so every preset keeps the same contrast. Anything stale (orphan, user-hidden) is
a *ghost*: lower-contrast text, a moon glyph, muted tile. Never a colour.

Scheme: `data-theme` is `light` or `dark`; the app resolves "system" with `matchMedia`
so the stylesheet has one dark block. All four attributes and `--panel-alpha` are set by
`hooks/useAppearance.ts` from `AppSettings`; nothing else touches `<html>`.

Type: `--font-sans` is the system stack (SF Pro on macOS, Segoe UI Variable on
Windows). `--font-mono` is Geist Mono (OFL 1.1, bundled via `@fontsource-variable`)
for ports, pids, memory, paths, and keys, always with tabular figures (`.tnum`). Sizes
are tokens (`text-port` … `text-badge`) multiplied by `--text-scale` (`data-text`:
small 0.92, medium 1, large 1.1); title and port weights are `font-title` /
`font-port` (`data-weight`: light 400/500, regular 500/600, bold 600/700). Components
never use a literal pixel size.

| Role | Token | Default | Notes |
|---|---|---|---|
| Port | `text-port` `font-port` mono | 15 / 600 | tracking −0.02em |
| Title | `text-title` `font-title` | 13 / 500 | tracking −0.01em, truncates, keeps ≥38 % of the row |
| Body (inputs, setting labels) | `text-body` | 12.5 | |
| UI (buttons, `dt`, menu items, section labels) | `text-ui` | 12 | section labels sentence case, semibold, `ink-2`, no tracking |
| Meta | `text-meta` | 12 | `ink-3`; `runtime · framework · ⎇ branch · uptime` |
| Fine print, small buttons | `text-fine` | 11.5 | |
| Badge, kbd | `text-badge` | 11 | |

Radius: panel 12, row 8, control 6, badge 4. Badges are square-ish; no pills. Boxes
(cards, panels, list containers, detail sections, sheets) never get a border or ring:
separate them by background tone (`bg-wash`, `bg-wash-2` on hover or selected,
`bg-accent/10` for an active card) and floating panels by `shadow-(--panel-shadow)`.
Hairline dividers between rows stay. No box, card, or step carries a coloured edge strip (an accent or status `border-top` /
`border-left`); a box's state is an icon and a word. Motion:
150 ms ease-out on hover and press (`scale 0.97`), 180 ms `rise` for revealed content,
200 ms `seg-slide` for the thumb or rule of an option switch, nothing spring-loaded;
`prefers-reduced-motion` turns it all off.

## Components

- **Panel**: translucent surface, 1 px inner border, tinted shadow, 8 px transparent
  inset above for the arrow. The arrow x arrives from Rust (`window://anchor`) and is
  hidden when the popover was not opened from the tray icon.
- **Header**: brand mark (amber power glyph) + name + mono count; eye / rescan / pin /
  gear icon buttons; search field with `⌘F` hint. The field also takes commands:
  `kill 3000`, `open 5173`, `copy 8080`, `pin 3000`, `hide 5000`.
- **Row**: `RuntimeTile` (simple-icons glyph, CC0, monochrome) · port · category dot ·
  title · badges (agent, LAN) · meta · memory · pin star on hover. Selected = amber wash
  and a 2 px left bar. Right-click opens the context menu with the same actions as the
  detail panel (`lib/actions.tsx` is the single source).
- **Detail**: hairline `dl`; inline label editor; three compact action lines (Open · URL ·
  LAN URL · Port; folder → Finder/Explorer and every installed editor and terminal, each
  with its real app icon when the OS exposes one; explain → Copy prompt · Ask
  ‹assistant› · Search); a plain-language safety sentence computed in Rust
  (`view::safety`) beside the Stop button; Stop confirm → result → optional Force.
- **Footer**: counts · live dot / "3 s ago" / transient flash · Stop all (⌘⇧K, with
  inline confirm) · Quit.
- **IconButton** (`ui.tsx`): a square ghost button with a glyph and an `aria-label`.
  `busy` spins the glyph and ignores clicks (Measure again while a scan runs);
  `disabled` rests it at 50 % (a carousel arrow at its end).
- **Option switch** (`Segmented`, `components/Segmented.tsx`, re-exported from
  `ui.tsx`): one choice out of a few, chosen in place. Props stay
  `value · options · onChange · label`; all new ones are optional.
  - `variant="segmented"` (default): a recessed `wash` track with a `line` hairline and
    a raised `raised` thumb that slides to the choice. The chosen label is `ink` and
    semibold, the others `ink-3` with a `wash` hover, so the choice reads by position,
    lift, weight, and contrast, never by colour alone. Labels are rendered twice in one
    grid cell (an invisible semibold copy sets the width) so nothing shifts when the
    weight changes. Sizes: `md` 24 px tall, `text-ui`; `size="sm"` 20 px, `text-fine`.
  - `variant="tabs"`: text tabs on a hairline with the same 2 px accent rule as
    `TabBar`, sliding. Use it when the switch changes what the page *shows* (a
    section: Config, Hygiene, History's Show, the Settings tabs); keep `segmented` for
    filters and values (period, agent, theme).
  - Long lists: with more than `MENU_AFTER` (7) text options, `overflow="auto"`
    (default) renders a compact button (`label` muted, the choice semibold, a chevron)
    over a transparent native `<select>`: the platform menu, typeahead, and screen
    reader come for free and the row never wraps or scrolls (Usage, Config, Hygiene
    agents). `overflow="menu"` forces it, `overflow="scroll"` keeps the track and lets
    it scroll sideways without a bar (arrow keys scroll the focused option into
    view). Options with icon labels never collapse.
  - Keyboard: `radiogroup` / `radio` (tabs: `tablist` / `tab`) with a roving tabindex:
    Tab reaches the chosen option only, ←/→ (and ↑/↓) move and choose, wrapping, Home
    and End jump to the ends; handled keys do not bubble to page shortcuts. The focus
    ring is the global accent outline, inset 2 px inside the track.
  - Motion: the thumb or rule slides 200 ms on `ease-out-quick`; it does not slide on
    first paint or after the row was hidden, and not at all under
    `prefers-reduced-motion`.
- **Settings**: four tabs in a `Segmented` control. *General*: shortcut, notifications,
  list, launch at login, assistant and search engine for "what is this". *Appearance*:
  theme, accent `Swatches`, opacity `Slider` (live preview while dragging, saved on
  release), text size and weight, window width and height `Stepper`s with a reset.
  *Menu bar*: a menu-bar strip with the item exactly as Rust draws it (`menu_bar_preview`,
  tinted with the ink colour, refreshed every 5 s), its width against the 150 pt cap,
  four presets (Minimal, Agents, Limits, Everything), "In the menu bar" (ordered by
  dragging the grip or with ↑/↓ on it; a style `Segmented` per slot; × moves it out;
  slots that do not fit are dimmed and say so), "Only in the panel" with Add, then the
  mark's shape, pulse, and attention dot. *Keys*: `Kbd` grid, filter commands, config path.
  Every row is a `Field` (label + hint left, control right); `Switch` is 26×16 with a
  10 px travel.
- **Popover tabs**: under the brand row, `TabBar` (text tabs, the active one in `ink`
  with a 2 px accent rule that slides, counts in muted mono; no pills; ←/→, Home, End): Limits · Sessions *n* ·
  Ports *n* · Tokens · Disk, ⌘1–⌘5; with "Pin a summary to the menu bar popover" on (`popover_now`)
  a Now tab comes first and the shortcuts run ⌘1–⌘6. The filter field shows on Sessions and Ports only; the eye only on
  Ports; the header drops its count badge. *Limits*: per tool a section label with
  the `VendorDot` and "Updated 2m ago" (or "No local data") right, then a `Meter` per
  window: `5-hour limit` left, `13% · Resets 16:00` right, a 4 px bar, the level's words
  under it only at 75 % and up; a tool without a reading shows its reason in `ink-3`,
  never a 0 % bar. *Sessions*: Agents, Left behind, then "Finished today" (muted tile,
  title in `ink-2`, "Ended 14:32" right, no actions). The footer on Limits and Sessions
  reads `3 running · 1 waiting · 2 finished` with Refresh (Limits) and Quit.
- **Agents section** (Now, popover and window): "Agents" section label with an
  accent "1 waiting" readout; rows reuse the port row rhythm: `AgentTile` (simple-icons
  brand mark, CC0, or a prompt glyph) · title · status · meta line (`agent · project ·
  5 processes · 520 MB`) · mono ports right. Status: *waiting* is the one accent badge
  ("Waiting for you"), *working* a shimmering ink dot with the word, *idle* plain `ink-3`
  text with "for 18 minutes", *unknown* shows nothing. A row expands into folder,
  where it runs, pid and child names, detached trees, session id, and an "End session"
  action (or "Runs inside Claude Desktop; end it there."). When agents are listed the
  port list gets its "Listening" label.
- **Left behind** (below Agents): section label with a `2 left behind · 210 MB`
  readout; rows use a muted `AgentTile`, the redacted command in mono `ink-2`, the state
  in `ink-3` text (never a badge), and the usual meta line and ports. A row expands into
  one explaining sentence, folder, pid, and Stop. "Stop all N" (small danger button)
  appears only for two or more sweepable rows.
- **Stop flow** (`StopFlow`, shared by End session, Stop, Stop all): danger button →
  wash strip with the consequence in one sentence, Cancel, and the same danger action →
  "Stopping…" → a `live` check line, or an `accent-ink` sentence with Leave it / Force
  stop when something ignored SIGTERM. Force is never the first action.
- **Main window**: opaque `surface` (the `panel` colour without alpha, because the
  window is not transparent), a sidebar on `wash` with nav items (icon · label · mono readout: port count, size
  safe to clean, session count; active = accent wash, no bar): a 48 px icon rail that
  widens to 188 px over the view on hover (panel shadow, labels fade in), or stays
  open beside it when pinned (header button or `sidebar_pinned`),
  and the view on the right. Views start with `ViewHeader` (title in `text-port`, one
  line of context in `text-meta`, actions right). Reclaim rows: label and folder line ·
  a 6 px bar in `accent/70` on `wash-2` · mono size · session count. History rows: a
  column grid (session · agent · active · turns · tokens · size) with title, `neutral`
  tags (`+15 subagents`, `archived`), and a meta line; a row expands into a hairline
  term list (asked, id, resume, folder, version, activity, on disk, export) with Copy
  buttons for the id and the resume command. A title taken from the first prompt uses
  `ink-2`; untitled sessions use `ink-3`, never a colour. A content match adds
  "· N matches" to the meta line and up to two snippet lines (`ink-3` speaker, `ink-2`
  text, the match as a `mark` on `accent/25` in `ink`). Export is a `tint` "Save as
  Markdown" with "to Downloads, secrets masked." in `ink-3` and a ghost "Save
  unmasked"; the result is a flash in the header subtitle.
- **Reclaim** (main window, ⌘2): two columns. On the left `ReclaimList` (248 px):
  "All" with the measured total, then every group as a header (fold chevron, the
  group's glyph in its group colour, name, mono size) over its targets, then "AI agent
  data" and "Moved to the Trash". Folding is per window, in memory only. When part of a
  group is safe, hovering or focusing its header swaps the size for a `tint`
  "Clean 4.2 GB", which only opens the group page with its dry run showing. The group
  page has a header with the glyph, the size, "N places · X safe to remove in M of
  them", "Clean this group" (a `CleanSheet` limited to the group's safe targets) and
  its targets as rows that open in place. On the right is a page. The overview starts with the disk: free space in mono `text-figure`
  (`level-warn` under the low-space limit), a 10 px bar on `wash` split into clean up
  elsewhere · review first · safe to remove · other (`ink-3/40`), and a legend of words
  with mono sizes. Then one Rust sentence in `ink-2`, then four `StatCard`s. Free now,
  Safe to clean, and Worth reviewing are buttons: each opens a drill panel beneath
  them (the active card gets a 1 px accent ring) listing what stands behind the number,
  every row with its name, a Rust meta line, a 4 px bar, and a mono size. Safe rows have
  a Clean button that opens a `CleanSheet` under the row, review rows have Review, and
  the safe panel also has Quick clean. In the Trash keeps Show. Next come
  "Suggestions": a row of 272 px wash cards that snap as they scroll sideways, with
  ‹ › `IconButton`s that rest disabled at either end. Each card shows glyph, name, a
  mono headline, and why in two lines. It offers "Move to the Trash" + Show for a safe
  target, "Review items" for a large untouched review target, or "Show the command"
  for one whose owner cleans it. The Rust side ranks them, eight at most. Then the
  growth chart (`Segmented` 30 d · 90 d · 1 y, stacked by class, days without a scan
  left empty, the fastest growers under it), a treemap of every target, and everything
  as rows (`Segmented` By group · By size). In By group each group folds; every target
  row has a chevron that peeks at its six largest items (a multi-path item lists its
  paths under it), and its name opens the page.
- **Class colours** (Reclaim only): safe `live`, review first `accent`, clean up
  elsewhere `level-ok`. They mark a 6 px square, a bar, a chart segment, or a row's
  bar, always beside the class in words (`ClassTag`); text never takes them.
- **Group colours** (Reclaim only, `--group-*` in `styles.css`, `components/groups.tsx`):
  one categorical hue per group, so the map and the list read as one picture. The class
  colours answer "can it go?"; a map of 30 tiles in three class colours could not show
  which tiles belong together. These are the only new colours, and they mark identity
  only: the list glyph, the legend swatch, the map tile. Text stays ink. Fixed order,
  never cycled: Xcode blue, package caches orange, Android green-teal, project build
  output amber, editors pink, toolchains green, local AI violet, containers red. Every
  other group (test browsers, Downloads, app caches) folds into a neutral
  `--group-other` rather than a ninth hue. Light and dark use separate steps, checked
  with the dataviz palette validator on 2026-12-04: on light `surface` the worst
  adjacent pair is ΔE 11.8 under colour-blind simulation and 20.5 with normal vision; on
  dark it is 10.1 and 21.1, with every step at least 3:1 against the surface. On light,
  four steps fall below 3:1, so a tile never relies on its colour. The map tints each
  tile with 26 % of its group colour on `surface` under a 2 px top edge in full colour
  (44 % on hover and focus), names it in ink, and has a legend of group buttons beneath
  (swatch, name, mono size) that open the group. Clicking a tile opens its target.
- **Target page**: name in `text-title`, what it is and what happens after it goes in
  `ink-2`, a busy notice in `accent-ink` while its owner app runs. A "clean up
  elsewhere" target shows the owner's command in mono with Copy, and for the three Yardmaster
  may run (`xcrun simctl delete unavailable`, `xcrun simctl runtime delete`, `pnpm store
  prune`) a "Run…" beside it. For runtimes the sheet has a checkbox per runtime (none
  ticked; a blocked one shows why in `accent-ink` and has no box) and an `accent` "Delete 1
  runtime (8.5 GB)" that stays disabled until something is ticked. Run…
  opens a wash sheet: the exact command line with the resolved binary, what it removes
  (each simulator with its runtime and size, or the pnpm store and its size), an `ink-3`
  line saying it does not go to the Trash, Cancel, and an `accent` "Delete 5.6 GB" or
  "Run". The result is a line in `live`, `accent-ink` (partial), or `danger`, with the
  end of the output in a closed `details`. Items are rows with a checkbox for those that
  may move ("Select all safe", or "Select all" on a review target); a kept item shows
  its reason in `accent-ink` instead of a checkbox. The `accent` button reads "Move 3
  items to the Trash".
- **Clean sheet** (`CleanSheet`, the one way anything moves: Quick clean, a target, the
  popover): a wash card with what moves (largest first), what stays and why, "Moved to
  the Trash, not deleted", Cancel, and an `accent` "Move 2.4 GB to the Trash" (accent, not
  danger: nothing is lost yet). A preview that went stale is refused and asks for a new
  one. The result (`ResultNote`) stays until dismissed.
- **Trash page**: one row per batch (what · when · mono size · `tint` Put back), items
  under it with their own Put back and their state in `ink-3` (in the Trash, put back,
  gone).
- **AI agent data** (a page of Reclaim): the agent sizes by agent and project, and the
  clean-up line: a what `Segmented` (Sessions · Leftovers · Worktrees · All) · "not used
  for" · age `Segmented` (1 w · 30 d · 90 d · 6 mo · 1 y, default 30 d) · agent
  `Segmented` · `tint` Review. Review shows the same wash card as the clean sheet with
  "Move 1.2 GB to the Trash". Changing a control drops the preview instead of running a
  stale one. Below it, the archive from before the Trash: one row per batch with
  Restore and Delete, and a small danger "Empty archive"; Delete and Empty open a confirm
  strip whose sentence says it cannot be undone, Cancel focused, the danger action
  second. These two controls are the only hard delete in the app.
- **Popover Disk tab**: "Free on Macintosh HD" as a `StatCard`, "Safe to clean" with an
  `accent` Quick clean (the compact clean sheet), "Biggest" (the four largest targets,
  each with its `ClassTag` and mono size), and "Open Reclaim". It reads the last scan and never polls.
- **Usage** is an editorial page that reads top to bottom, one `get_usage_page`
  snapshot per range, count, and set of hidden agents (the previous numbers dim to 60 %
  while the next one loads). The header carries the range `Segmented` (24 h · 7 d ·
  30 d · 90 d · All, default 7 d), Prices, and refresh. Then:
  - *KPIs*: five figures without cards, sentence-case `ink-3` labels over a mono
    `text-hero` numeral (regular weight, tight tracking): counted tokens with
    "▲ 27% vs the 7 days before" (none under All), sessions with tokens per session,
    cache hit with a 2 px `series-1` underline, output with its share and reasoning,
    and the busiest weekday-and-hour.
  - *Controls*: agent chips (dot, name, mono total; a pressed chip is shown, the others
    dim) and the Count `Segmented` (All tokens · No cache reads · Input + output ·
    Output). Count changes every figure on the page except cache hit.
  - *Agents*: sections open on a hairline over the head (title, `ink-3` hint, trailing
    note), 46 px apart, no boxes. One card per agent in an auto-fit grid (200 px
    minimum): dot and name, the `text-hero` total (`—` when none), "mostly <model>",
    a `BarStrip` in the vendor colour (hover reads a bucket into the card), sessions
    and share, then the window closest to its limit as text ("Weekly window · 82% used
    · resets Mon 09:31") over a `ThinMeter` with the level's words or the pace line.
    Without a reading: "No plan limit read" over an empty track. A card is a button:
    the first click shows only that agent (an accent wash at 10 % marks it), the second
    shows all again.
  - *When* beside *Top projects* (two columns from `@4xl`, 1.15 : 1): the dot heatmap,
    and the top seven folders as name, a 90 px `BarStrip` in the lead agent's colour,
    cache share, and mono tokens.
  - *Running total*: one monotone curve per shown agent (see Data).
  - *Breakdown*: text tabs Model · Day (Hour at 24 h, Month under a long All) ·
    Project, a sortable table (`aria-sort`, ↓ / ↑ beside the active head) with agents
    as a 70 × 5 px split underline in vendor colours, sessions, input, cache read,
    cache write, output, cache hit, and tokens. A kind the Count leaves out shows `—`
    and a fine note says so. The table scrolls sideways inside its section under
    720 px; the page never does.
  - *Limits*: the full limit cards below (next item), then the untracked lines and
    footnotes.

  The *Limits* section does not depend on the period: its section label carries
  only the style `Segmented` (ring · bar · figure icons, "Rings" / "Bars" / "Numbers",
  `usage_limit_style`). One wash card per tool (two columns from `md`, three from `xl`;
  cards in a row share a height): vendor dot, title, "As of …" on the right (it wraps
  under a long title rather than truncating it); a `LimitGauge` per window. A window
  that reset since the snapshot draws in `ink-3`; a tool without a reading says why in
  one `ink-3` line, never 0 %. Cards reorder by dragging the card itself (after a
  4 px move, so clicks and buttons keep working) or its grip, or with Move earlier /
  later (‹ ›); the drop target shows a 2 px accent bar on the side it will land; × hides
  a tool and "Hidden: …" brings it back. Bars reorder up/down inside their card; a
  window hides with its own ×.
- **Popover Tokens** (`TokensPanel`, ⌘4): the token report at popover size.
  Period (default Today) and agent `Segmented` on one line, the total in mono
  `text-title` with its summary and split, the per-day `BarChart` at 88 px with the
  split switch on its own right-aligned line (hidden when there is one bar), then
  text tabs Agents · Projects · Models · (Providers) · Sessions, each the top five as
  compact rows (dot · label · 44 px share bar · mono value · percent) with "Show all
  N", and an "Open Usage" link. It rescans on focus after 60 s and every 60 s while
  open, dimming the old numbers while it loads.
- **Now** (window): a dashboard of tiles in the user's order (`now_tiles`, hidden ones in
  `now_tiles_hidden`), grouped by kind into rows. *Stat* tiles share a row of equal
  `NowCard`s (wash, label in `ink-3`, one mono `text-figure`, `ink-3` detail lines, and a
  graphic pinned to the bottom so cards of a row end on one line; a card that leads
  somewhere is one button): Agents running (state bar working / waiting / idle and the
  count per tool), Disk from Reclaim ("Free on Macintosh HD", the
  free bytes, "Safe to clean", a used-share bar in `ink-3` that turns accent when space
  runs low, then the three biggest targets as 4 px bars in their class colour). *Wide*:
  Usage & limits (`UsageTile`, a container-query wash card with the limits gear in its
  corner: a checklist of tools and windows, closest or every window, the pace line, and
  a note that order and hiding are shared with Usage). On top, today's tokens in mono
  `text-figure` with "tokens today · yesterday N", the day's `BarStrip` by hour (00:00
  to 24:00, hours still to come left empty, hover lists the hour's agents), and a 6 px
  share bar by agent with the three largest named; side by side from `@2xl`, the share
  bar in a third column from `@4xl`. Under it one column per agent (auto-fill, at least
  172 px, a hairline on top): dot, name, and "N running" (else the plan) in `ink-3`;
  today's tokens in mono `text-figure`; "tokens today · 64.8% of all" (a hovered hour
  swaps in that hour); the agent's own 26 px `BarStrip` on the shared scale; then the
  closest window as a `LimitLine`, and a link "N more windows" / "Closest window only".
  An agent with tokens and no limits source still gets a column. *List*: sessions
  and ports, two columns that scroll on their own from `lg` with at least 22 rem,
  stacked below. The page itself scrolls, so tall tiles never squeeze the lists. The
  header's sliders open Customize: each tile with a grip, up / down, and a `Switch`,
  the popover pin, and Reset layout. Menus anchored to a button never run past the
  window's bottom (they scroll) and close when the page under them scrolls.
- **Popover Now** (`NowPopover`): sections in the user's order, each foldable: Agents
  (running · waiting · finished in one line), Usage & limits, and Disk ("Free space · N
  safe to clean", the disk as one stacked bar, opens the Disk tab). Usage & limits
  (`PopoverUsage`): today's tokens in mono `text-figure` with "yesterday N" right, and
  the day's `BarStrip` by hour with 00 / 06 / 12 / 18 / 24 under it (the block opens the
  Tokens tab); then one row per agent: dot, name, plan in `ink-3`, today's tokens in mono
  right, and a chevron when there is more to open; under it the closest window as a
  compact `LimitLine` (opened: every window, then "As of · source", resets, and the
  stale note). A tool without a reading shows `NoLimitLine` in its place. It scans
  sessions on mount and again on focus after 60 s.
- **States**: skeleton rows while the first scan runs; composed empty state; notices
  for errors and unsaved config.

## Data

Charts follow one method (form first, colour by job, validate, then marks), checked
with a palette validator against `surface` in both schemes on 2026-10-31.

Colour by job:

- **Series** (identity of a measure, e.g. input and output tokens): `series-1`, then
  `series-2`, in that order. `series-1` is the accent hue at chart lightness, so the
  theme preset still colours the charts. `series-2` is set per preset
  (`--series-2-h` / `--series-2-c` beside `--accent-h`): accent + 150° failed the
  colour-blind check for rose and teal, so each preset names a partner that passes
  (amber → teal-blue, blue → orange, green → violet, violet → ochre, rose → blue,
  teal → orange, graphite → blue against a neutral grey).
- **Vendor** (identity of an agent): `vendor-*`, fixed order Claude Code, Codex,
  Gemini CLI, OpenCode, Cursor, Antigravity, Pi, Qwen Code, Kimi Code (the five added
  later are spread over the remaining hues). Only for dots, tile strokes, and chart series, and always
  beside the vendor's name: Claude's terracotta and Codex's green are 7.4 ΔE apart for
  a red-green reader, legal only with a label. Agents without a colour get `ink-3`.
- **Level** (state of a limit): a fixed ramp, independent of the accent, because the
  default amber equals the warning colour. Under 75 % `level-ok`, 75–89 % `level-warn`,
  90 % and up `level-over`. Rust decides the level and its words (`usage_view::Level`,
  `level_label`: "Near limit", "At limit", "Over limit" past 100 %); the UI shows the words with a warning mark,
  never colour alone.
- **Text** never wears a data colour. Values and labels are ink; the coloured mark sits
  beside them.

- **Kind** (token type inside an estimate): `kind-1` … `kind-4`, four steps of `ink`,
  so a stack split by token type never borrows a vendor's or the accent's hue. A model
  in a price stack takes its lead agent's vendor colour, mixed into `surface` at
  100 / 62 / 38 / 22 % for that agent's first to fourth model (Rust sends the agent and
  the step).

Every mark is ≥ 3:1 on the panel except older bars at 55 % and `kind-4` (input, the
smallest share; the hover readout, legend, and tooltip carry their numbers).

Primitives (`components/ui.tsx`):

- **`Ring`**: 52 px, 6 px stroke starting at 12 o'clock, round cap, a sliver for any
  value above zero; mono value inside; caption (`5-hour`) and a detail line (reset
  time) or the level's words under it. `role="meter"` with the value and level as text.
  With a pace (`Pace.marker` from Rust) a short radial tick in `ink-2` across the
  stroke marks where an even spread would be now, and the `PaceLine` sits under it.
- **`Meter`**: label and mono value on one line, a 4 px bar whose track is the fill's
  colour at 22 %, then the level's words and the note (reset time) in fine type. The
  pace tick is a 1.5 px `ink-2` line overhanging the bar by 2 px.
- **`PaceLine`**: "6% in reserve · Lasts until reset" in fine `ink-3`, or "12% in
  deficit · Runs out in 1d 20h" in `level-warn` (the words carry it). Each half stays
  whole, so a narrow gauge breaks at the dot.
- **`LimitGauge`**: one limit window in the user's `LimitStyle`: `ring` (a `Ring`),
  `bar` (a `Meter`), or `number` (the percentage in mono `text-port`, caption, level
  words or reset, pace line; no graphic). Shared by the Usage cards and the Now Limits
  tile; hover controls sit in the bar's label row or float at the gauge's corner.
- **`BarChart`**: stacked columns, 8 px wide in a slot that keeps the rest as air, 2 px
  surface gap between series, 1.5 px rounded cap, square at the baseline; the current
  bucket in full colour, older ones at 55 %, a hovered one at full. No gridlines, a
  hairline baseline. Values only on the current and the tallest bar; the hovered bar's
  `title` in a readout at the top right. A legend (square swatch + ink label) for two
  series or more, none for one; while a bar is hovered each legend entry adds that
  bar's value in mono `ink` (`valueLabels`), so the readout stays short. Dates under every bar up to 12, else every fifth
  ending today.
- **`StatCard`**: wash card, sentence-case `ink-3` label, one mono `text-figure` value,
  an `ink-3` detail line, and an optional graphic (rings, meters) under them. One row
  of these per view, never nested. With `onOpen` the whole card is a button to the
  view behind its figure (hover `wash-2`); a figure not known yet is `—`, never `0`.
- **`VendorDot`** / `vendorColor(agent)`: the vendor's 8 px dot and its colour.

Chart primitives (`components/charts.tsx`, hand-made SVG, no chart library):

- **`BarStrip`**: a sparkline of thin bars, one per bucket, on a hairline baseline; the
  current bucket in full colour, the others at 50 %; while one is marked it is full and
  the rest drop to 25 %. No axis and no values: the card or row beside it carries them.
  `peak` puts strips side by side on one scale (Now's agent columns); `current` names
  the bucket the clock is in.
- **`LimitLine`** (`components/LimitLine.tsx`): one window as words over a `ThinMeter`:
  "Weekly window · **82% used** · resets Mon 11:27" in `ink-2` (each part kept whole),
  the meter with its pace tick, then one line: the level's `LevelNote` with the pace
  label ("Near limit · 12% in deficit · Runs out in 1d 20h", wrapping between halves),
  else the pace label in `ink-3`. A stale reading or one that reset since draws its
  fill in `ink-3`, drops the tick, and says "As of …". `NoLimitLine` says why there is
  no reading: source off with Turn on, the Claude sign-in or Gemini Connect CLI guide,
  else "No plan limit read" with the reason. `StaleNote` is the clock line under a
  stale tool (or its last error with Refresh).
- **Dot heatmap** (`UsageHeat`): weekday × hour in local time, Monday first, one round
  dot per hour. Rust picks each dot's step on a square-root ramp (so one busy hour does
  not flatten the rest); the UI paints steps 0–4 as `series-1` mixed into `surface` at
  12 / 28 / 48 / 72 / 100 %, and an hour without use as `wash`. "Less ○○○○○ More" sits
  on the section head; hour labels every three hours; hover lists the hour's agents.
- **Curves** (`UsageRunning`, `monotonePath`): running totals as monotone cubic curves
  (Fritsch–Carlson, so a curve never dips below zero or overshoots a step), 1.5 px in
  the vendor colour, no fill and no area, 1-2-5 ticks (`niceScale`) on the left, first,
  middle, and last bucket under it. A crosshair snaps to a bucket and dots every curve
  there. Adapted from T3 Code (MIT); the attribution stays in the code comment.
- **`ThinMeter`**: a limit as a 2 px line: the fill in the level's colour, clamped at
  100 % (the used percentage itself is not clamped, and past 100 % the words say "Over
  limit"), and the pace tick as a 1.5 px `ink-2` line overhanging it by 3 px.
- **`StackedColumns`**: stacked columns on a value axis (1-2-5 ticks, dashed
  gridlines, first / middle / last label under it), used by the Prices page. Columns
  fill their slot but for a 2.5 px gap (less when 168 hourly columns share the width),
  parts split by a 0.6 px seam; the current bucket at full strength, the rest at 85 %;
  hovering one drops the others to 30 % and opens a `ChartTip`. Optional `ticks`: a
  1.5 px ink line at 55 % across a column at a comparison value (the same day of the
  period before), inside or above the stack. Optional `marks`: a hollow 1.6 px dot under
  a column (tokens without a price in it), left out by hour, where 168 dots would read
  as a rule.
- **`Curves`**: monotone curves on a value axis with the same crosshair and tooltip as
  the running totals; the first series ends in a dot, a series with `dash` is a
  comparison (the period before), `area` adds a 5 % wash under a curve, and `band` fills
  between the first two curves in the given colour at 22 % (the cache savings band
  between the uncached list price and the estimate). Each `CurveSeries` names its
  colour, label, and values.
- **`ChartTip`**: the tooltip inside a plot, beside the pointer and flipped to the other
  side at the plot's right or bottom edge (T3 Code's rule); title, then rows of swatch,
  ink label, and mono value, then optional `notes` (label and value under a hairline,
  for totals and unpriced tokens) or an `empty` line. It never takes the pointer.

## Icons

Hand-drawn 16 px set, 1.5 px strokes, round joins (`icons.tsx`); the settings glyph is
a real eight-tooth cog, not a sun. Runtime glyphs come from `simple-icons` and are
matched first by framework label, then by process name; unknown runtimes get a terminal
prompt. Opener icons (`OpenerIcon`) prefer the app's own icon read by Rust, then a
`simple-icons` brand glyph, then the generic editor or terminal mark.

## Brand mark

A bone-white robot mower with an amber `>` prompt in its visor, on a patch of grey
lawn, on graphite (`app/src-tauri/icons`). From 64 px up the app icon is the
illustration; at 16 and 32 px it is a hand-drawn simplification of it. The menu-bar
glyph is not an asset: `glyph.rs` rasterises that silhouette (or a dot) at 36 px with
an alpha channel only, so macOS tints it as a template image, adds a badge with a moat
when something needs attention, and fades it for the pulse. Windows and Linux get the
same shape in amber. In the UI the mark (`Mark` in `components/icons.tsx`, and in the
site's `ui.tsx`) is the same shape in `currentColor`, with the prompt in the accent
next to the app name.

On macOS the slots the user picks are drawn into the same image (`menubar.rs`):
Geist Mono Medium widened by one pixel at 2× (its stems are too thin to survive a 1×
display otherwise). Sizes are cap heights, not font sizes: 8 pt capitals for one-line
text, a 6 pt label over an 8 pt value when stacked (the menu bar's own 13 pt text has
9 pt capitals); 3 pt bars with a 35 % track, a 16 pt ring with a 3 pt stroke; 6 pt
between slots. Every baseline, cap top, glyph advance, bar edge and slot width is a
whole point, so the copy a 1× display gets (macOS halves the 2× image) stays sharp. Monochrome on
purpose: a template image follows the menu bar's light or dark look by itself, and a
coloured item would need its own appearance detection (a separate decision). Expect a redraw when the final
name lands.
