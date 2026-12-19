# Design system

The visual language of the app is called Studio. This page describes what the code does
today; when the two disagree, the code (`app/src/styles.css`, `app/src/components/ui.tsx`,
`app/src/components/Segmented.tsx`) is right and this page is stale. Read it before a
visual change, and update it in the same change.

## Stance and principles

A control panel for things that run on your machine. It is quiet until something needs
attention, then it says so in words.

- **Dark first, light at equal quality.** Both schemes are designed, not derived: every
  token has a value in each, and both are checked, not only the one the author uses.
- **One accent.** The user picks one hue (seven presets); it is the primary button, the
  focus ring, the active tab, the selection wash, and the first chart series. Everything
  else is neutral. Neutrals carry a whisper of the accent hue (`--tint-c`, 0.006), so the
  accent never sits on a foreign grey.
- **Signal colour is rare.** Green, yellow, and red appear only for state (a limit level,
  a failure, a warning) and always with a word or a glyph beside them.
- **Accessibility is binding, not a polish pass.** Text is at least 4.5:1 and marks at
  least 3:1 against what they sit on, in both schemes, on every accent preset, and over
  any wallpaper behind a glass surface. Consequently `--primary-foreground` is dark on
  every preset (`--on-primary-dark`): white reaches at most 3.7:1 on the light primary and
  2.2:1 on the dark one, dark text reaches 5.1 to 5.6:1 and 8.4 to 10:1. Never put white
  text on the accent. Colour never carries meaning alone. Focus is always visible.
  Motion respects `prefers-reduced-motion`.
- **Numbers are the content.** Figures use the display face with tabular digits; paths,
  ports, and commands use the mono face.
- **Words over decoration.** No gradients on content, no illustration, no emoji. State
  has a label.
- **Existing rules that still hold:**
  - Sizes are tokens (`text-title`, `text-meta`, `text-fine`, ...), never `text-[13px]`,
    so the text-size setting keeps working.
  - No new colour without a reason that this page records.
  - Row actions live once, in `app/src/lib/actions.tsx`, and serve both the detail panel
    and the context menu.
  - Appearance settings (theme, accent, text size, weight, panel opacity, agent icons)
    reach the DOM only through `hooks/useAppearance.ts`, as `data-*` attributes and CSS
    variables on the root.
  - No user-visible English literal in a component: strings come from `useT()` and
    `app/src/locales/<lang>/<area>.json` (`docs/translating.md`).

## No left accent borders

**Never draw a thick left border, stripe, or bar on a card, row, notice, blockquote, or
on a selected or "new" item. Not in the app, not on the site, not in docs.** It reads as
a template default and it is the first thing people notice.

Show state in one of these ways instead:

- a surface wash or tint (`bg-selected`, `bg-accent`, a 4 to 12 % tint of the state's
  colour);
- a full hairline ring around the whole element (`.card-chosen`: a 1 px ring in 60 %
  primary plus a 4 px halo in 18 % primary; it is a ring, not a side);
- a glyph plus a word ("New", "Risky:", "Near limit").

The sidebar's active item, a selected list row, and the active tab pill are all a wash.
The Reclaim treemap tile has a 2 px edge on its top; that is a data mark of the tile's
group colour, and it is the only edge-coloured shape.

## Tokens

All tokens are CSS variables in `app/src/styles.css`, mapped to Tailwind names. They use
shadcn's role names with one twist: **`primary` is the accent preset, and `accent` is the
hover surface** (black 5.5 % in light, white 7.5 % in dark).

### Surfaces

| Token | Use |
| --- | --- |
| `background` | the window behind everything |
| `sidebar` | the main window's sidebar |
| `card` | cards and panels |
| `popover` | menus, popovers, dialogs, the popover window; glass (below) |
| `secondary`, `muted` | recessed fills: inputs, segmented tracks, skeletons, hover on quiet rows |
| `accent` | hover surface |
| `selected` | selected row, active tab, active sidebar item (primary mixed in at 16 %) |
| `overlay` | the scrim behind dialogs |

### Text and lines

`foreground`, `soft-foreground`, `muted-foreground` for text, strongest to weakest.
`muted-foreground` still passes 4.5:1 on `card` and `background`; use it for labels and
notes, not for disabled text. Lines: `border` (hairlines between sections), `card-border`
(the 1 px ring on a card), `popover-border`, `input` (the ring on a field), `ring` (focus),
`track` (the unfilled part of a meter).

### Roles

- `primary`: the accent fill (buttons, switches on, the active rule). `primary-ink` is
  the same hue tuned for text and icons on a neutral surface (counts in an active tab,
  "New", links). `primary-foreground` is dark text on a `primary` fill.
- `destructive`, `destructive-ink`, `destructive-foreground`: Stop, Force, delete-like
  actions and failures.
- `success`, `success-ink`; `warning`, `warning-ink`; `info`. State only. The `-ink`
  variants are for text.
- `bar`, `bar-2`: the two fills of small inline bars.

### Accent presets

`data-accent` on the root: `amber` (default), `blue`, `green`, `violet`, `rose`, `teal`,
`graphite` (chroma 0, no tint in the neutrals). A preset sets the hue and chroma of
`primary` and of the chart's first series, and names a partner hue for the second series.
Adding a preset means passing the contrast rules above in both schemes first.

### Appearance attributes

Set by `hooks/useAppearance.ts` only:

- `data-theme`: `light` or `dark`.
- `data-text`: `small` 0.92, `medium` 1, `large` 1.1, as `--text-scale`.
- `data-weight`: `light`, `regular`, `bold`, setting `--w-regular`, `--w-medium`,
  `--w-strong`, `--w-figure` (default 400 / 550 / 650 / 650).
- `--panel-alpha`: the user's 70 to 100 % panel opacity (default 0.95). The tray panel
  window uses it as is; glass inside a window goes through the floor below.
- `data-agent-icons="mono"`: agent tiles lose their vendor colour.

## Glass and elevation

Floating surfaces inside a window (popovers, menus, dialogs, sheets) are frosted: `.glass`
is the `popover` background at `--glass-alpha`, a 1 px inset `--popover-border`,
`--elev-lg`, and `backdrop-filter: blur(24px) saturate(1.6)`. `.glass-sm` is the same at
`--elev-md`.

The tray panel window is `.glass-window`: `popover-window`, the same colour at exactly
`--panel-alpha`, with the same border and shadow and no backdrop filter. In a transparent
macOS window WebKit's blur samples the desktop and starts a moment after the window
shows, so a blurred panel opens at one density and settles at another; and the opacity
is the user's choice, so it gets no floor.

`--glass-alpha` is `clamp(0.9, 0.9 + (panel-alpha - 0.7) / 3, 1)`: whatever the user sets,
glass inside a window stays 90 to 100 % opaque. That floor is not cosmetic. With it, text keeps 4.5:1
and marks 3:1 over white, black, and saturated wallpapers, in both schemes, on all seven
presets (checked). Do not lower it, and do not put text on a glass surface that is not
`popover`.

Elevation is three steps, `--elev-sm`, `--elev-md`, `--elev-lg`. Light: soft shadows tinted
by the neutrals (sm adds a 1 px ring). Dark: a top inset highlight plus black shadows. Use
them through the utilities below, not by hand.

## Type

- **Hubot Sans Variable** (`--font-sans`, `--font-display`) for all UI text and headings.
- **Geist Mono Variable** (`--font-mono`) for ports, paths, commands, tables of numbers.
- The `numeral` utility is for big figures: Hubot Sans at width 105 %, tracking -0.02em,
  weight `--w-figure`, tabular digits. `tnum` alone turns on tabular digits.

Sizes are tokens, all multiplied by `--text-scale`:

| Token | px | Use |
| --- | --- | --- |
| `text-hero` | 36 | the single biggest number on a screen |
| `text-figure` | 24 | stat card and tile figures |
| `text-view` | 20 | view titles |
| `text-heading` | 17 | section headings |
| `text-port` | 15 | a port number in a row |
| `text-title` | 14 | row titles, dialog titles, group titles |
| `text-body` | 13 | running text |
| `text-ui` | 12.5 | controls |
| `text-meta` | 12 | labels, notes, column heads |
| `text-fine` | 11.5 | hints, legends, secondary notes |
| `text-badge` | 11 | tags |

Weights are tokens too: `font-regular`, `font-medium`, `font-strong`, `font-figure`
(`font-semibold` and `font-bold` alias `font-strong`). Hierarchy comes from size, weight,
and the three text tones, not from extra colours. Sentence case everywhere, including
buttons and tabs. No letter-spaced uppercase.

## Spacing, layout, radius

- Layout variables: `--row-h` 46 px, `--pad` 16 px, `--gap` 14 px, `--sidebar-w` 220 px,
  `--rail-w` 56 px (collapsed sidebar), `--view-header-h` 64 px, `--view-pad` 22 px,
  `--dur` 200 ms. Spacing steps are the Tailwind 4 px scale; 6, 8, 12, 16, 24 do most of
  the work.
- Radii: `xs` 6, `sm` 8, `md` 10, `lg` 14, `xl` 18, `full` for pill controls. Cards are
  `lg`; controls are `md`; list rows are `md` when they carry a hover or selected wash.
- Wide views use container queries (`@container`, `@3xl:`), not viewport breakpoints, so
  the same view lays out correctly beside an inspector or in a narrow window.

## Cards

- `.card`: `card` background, radius `lg`, `--elev-md` with a 1 px `--card-border` ring.
  `Card` in `ui.tsx` wraps it (`padding` prop; `none` when the content brings its own).
- `.card-flat`: same at `--elev-sm`, for a card inside a card-level container. A card never
  nests inside a card; use a hairline or a recessed `muted` area inside one.
- `.lift`: hover raises 1 px and goes to `--elev-lg`; only for a whole card that is a link
  or button.
- `.card-chosen`: the chosen card of a set (a full ring and halo, see the rule above).
- `CardHeader` is a title, an optional muted line, and trailing actions on one row.
- A figure not known yet is `—`, never `0`.

## Tabs and segmented controls

Tabs and segmented switches are pill-shaped in Studio. This is deliberate and is the one
place a pill is the standard shape.

- **`Segmented`** (`components/Segmented.tsx`, re-exported from `ui.tsx`): a `.seg-track`
  pill on `muted` with a raised `.seg-thumb` that slides (`.seg-slide`, 200 ms). The thumb
  is `card` with `--elev-sm` in light and white at 12 % in dark. Arrow keys move, Home and
  End jump. Sizes `md` and `sm`. Lists longer than `MENU_AFTER` (7) become `.seg-menu`: a
  button over a native `select`, so a long list stays one control. `overflow="scroll"`
  keeps a short track scrollable instead. Use it to choose one of a few modes or filters
  that change what a list shows (All / Agents / Ports / Left behind, range 7 d / 30 d).
  Variant `tabs` is the same shape for switching a chart or panel.
- **`TabBar`** (`ui.tsx`): `variant="underline"` (default) is text tabs on a hairline with
  a 2.5 px `primary` rule that slides under the active one; used for view sections (Config,
  History, Usage). `variant="pills"` is `h-7 rounded-full px-2.5` tabs, the active one on
  `bg-selected` with its count in `text-primary-ink`; used in the popover and Settings.
- Counts sit beside the tab label in `tnum`; ⌘1 to ⌘6 switch popover tabs.
- Sidebar items are not tabs: icon, label, active = `bg-selected`.

## Buttons and controls

- **`Button`** variants: `ghost`, `secondary` (default for toolbar actions), `soft`,
  `primary`, `destructive` (soft red), `destructive-solid`. Sizes `xs`, `sm`, `md`.
  `.btn-primary` has an inset top highlight and a coloured shadow, and goes 10 % toward
  foreground on hover. One primary button per surface. `busy` shows a spinner and keeps
  the width. `icon` and `trailing` take an icon from `icons.tsx`.
- **`IconButton`**: square, ghost, always with an `aria-label` and a title.
- **`Field`** / `.field`: a recessed `muted` fill with an inset 1 px `--input` ring; focus
  is a `primary` ring plus a 3 px 22 % halo; `[data-invalid]` is a `destructive-ink` ring.
  `TextInput` and `Select` use it. Labels sit above, hints below in `text-fine`.
- **`Switch`**: 34 by 20 px, 16 px knob, 14 px travel, `primary` when on. `SwitchButton`
  is the compact one for a card's corner. **`Checkbox`**: 16 px, radius 5, a button with
  `role="checkbox"` (not an `<input>`), so automation selects `[role=checkbox]`.
- **`Slider`** (`.slider`) and **`Stepper`** (`.stepper`) for numbers; `Swatches` for the
  accent; `Kbd` for shortcuts.
- **`Badge`** tones `neutral`, `primary`, `outline`, `destructive`, `success`, `warning`:
  a small rounded tag with a word in it, never a decorative pill. `Chip` is a removable or
  toggling filter.
- **`Notice`** tones `info`, `warning`, `destructive`, `primary`: a washed rectangle with
  a glyph, an optional title, text, and an optional action. Full-width, never a side stripe.
- **`SectionLabel`**: an `h3` in `text-meta font-strong`. `Hairline` separates. `Skeleton`
  and `SkeletonRows` stand in while Rust answers (shimmer, no layout jump).
- Focus: every control shows `:focus-visible` as a 2 px `--ring` outline, offset 1 px. Do
  not remove it.
- Scroll areas use `.scroll` (thin, quiet scrollbar).

## Menus, tooltips, popovers

`components/Floating.tsx`: `Popover`, `Menu`, `MenuButton`, `MenuList`, `Tooltip`. All
render fixed to the window, so a scrolling or clipping parent never cuts them. They are
`.glass` surfaces with `rise` or `pop-in` motion. Menus use `md` row radius, `accent` on
the focused row, a hairline between groups, destructive items last and in
`destructive-ink`. A context menu (`ContextMenu.tsx`) offers the same actions as the
detail panel, from `lib/actions.tsx`. A tooltip is one short line and never the only place
a fact lives.

## Dialogs, sheets, and floating action panels

- **`Dialog`** (`components/Dialog.tsx`): centred, `.glass`, sizes `sm` 380, `md` 440,
  `lg` 600 px (never wider than the window), `sheet-rise` 220 ms. Title (with an optional
  icon, red for `tone="destructive"`), a muted description, body, then a footer: a quiet
  `note` on the left, buttons right-aligned, the primary one last. Escape and the backdrop
  close it, except while `locked` (work running). Focus lands on the first control or
  `initialFocus`. Use `role="alertdialog"` for confirmations that interrupt.
- Every destructive flow is a dry run first: the dialog lists exactly what will happen,
  and a second step confirms. A clean is an accent action, not a danger one; only a stop
  or a force is red. A refusal the user may overrule says every reason in words and asks
  twice.
- **Floating action panel** (`WritePanel`, `WritePreview.tsx`): the sheet that appears at
  the bottom of Config for a change to what agents load. It shows the dry run Rust made,
  Apply for exactly that plan, then what happened, each read back. One change per sheet;
  locked while applying.
- The older Spotlight and Prices sheets still use `sheet-drop`; new work uses `Dialog`.

## Selection and state

- **Selected** list row or card: `bg-selected` and `aria-pressed` or `aria-selected`; a
  chosen card in a set: `.card-chosen`. Never a side bar.
- **Hover**: `bg-accent`. **Pressed**: slightly darker; no scale.
- **New**: the word "New" in `primary-ink` and a tint, not a stripe.
- **Disabled**: 50 % opacity and `cursor-not-allowed`; the reason goes in a title or note.
- **Working**: `working-pulse` on a dot, or a `Skeleton`; a spinner only inside a button.
- **Ghost and stale**: a session or reading that is gone or old is drawn in
  `muted-foreground` with its age in words ("As of 10:42"); it never keeps the live colour.
- **Reclaim classes** are a shape plus a word: safe is a square, review is a circle, "clean
  up elsewhere" is a 135 degree hatch (`.class-hatch`, `.class-hatch-wide`). The class is
  never colour alone.
- **Limit levels** are shown with words from Rust ("Near limit", "At limit", "Over
  limit") and a warning mark.
- **Stop flow**: graceful first; "Force" appears only after the graceful attempt says it is
  still running, and needs a second click. Protected processes have no stop at all, and say
  why.

## Screens

Labels for ports live in `app/src-tauri/src/view.rs` and for sessions in
`app/src-tauri/src/sessions.rs`; the UI never computes port facts.

- **Popover** (the tray window): pill `TabBar` with Now (when `popover_now`), Limits,
  Sessions, Ports, Tokens, Disk, each with a count where it has one; sections inside can
  be ordered, folded, and hidden; Disk shows a stacked bar of what fills the disk.
- **Main window shell** (`components/Shell.tsx`): a collapsible icon rail (56 px) that
  opens to 220 px on hover or when pinned; Now, Reclaim, History, Usage, Config, Hygiene,
  Settings. Each view starts with `ViewHeader` (title, subtitle, actions).
- **Now**: a summary card (four figures and the limit rings), one list card with a
  `Segmented` filter (All, Agents, Ports, Left behind) and section labels, and an
  inspector (`MasterDetail`, `InspectorPane`) for the selected row with a footer of stacked
  actions (Go to terminal, End session, Stop). Below about 780 px the inspector becomes a
  drawer. Port rows open the same actions in a context menu.
- **Reclaim**: a list of places (about 248 px) beside a page: group colour and icon, a
  treemap, the items with checkboxes, a growth card, and `CleanDialog` for the dry run.
  Owner commands (`simctl`, `pnpm store prune`) show the exact command and what it removes
  before a click runs it.
- **Usage**: a hero card (stacked area chart, a count `Segmented`, tabs to switch the
  chart, agent chips), an agent card per vendor, When and Top projects sections, a Limits
  rail (about 300 px), and a Breakdown table.
- **History**: underline tabs (Sessions, Prompts, Commands, Files), a search field, a
  "Risky only" filter, and a transcript view. Transcripts are read-only.
- **Config**: an agent `Select` and an underline `TabBar` (Overview, MCP servers, Skills,
  Rules, Hooks, Permissions, Budget, Connect); changes go through the floating action
  panel. Yardmaster's own MCP entry lives on Connect.
- **Hygiene**: one report: three tiles (credentials, risky actions this week, the scheduled
  scan), a callout for credentials seen for the first time, the credentials table, a risk
  grid by kind and day, and one session's audit. Values are never shown, only a kind, a
  fingerprint, and a masked preview.
- **Settings**: six pill tabs (General, Appearance, Menu bar, Limits, Notifications, Keys),
  each a stack of `Group` cards with an `h3` title.

## Data and charts

Charts follow one method: choose the form, colour by job, validate against the surface in
both schemes, then draw marks. They are hand-made SVG (`components/charts.tsx`,
`components/usage/StackedArea.tsx`, `components/Treemap.tsx`), no chart library.

### Colour by job

- **Series** (identity of a measure, such as input and output tokens): `--chart-1`, then
  `--chart-2`, then `--chart-3` to `--chart-6` (teal, violet, lime, pink). `--chart-1` is
  the accent hue at chart lightness (`--s1-l`: 56 % light, 66 % dark; graphite 46 / 68), so
  the preset still colours the charts. `--chart-2` is a per-preset partner chosen to pass
  the colour-blind check (accent plus 150 degrees failed for rose and teal).
- **Vendor** (identity of an agent): `--vendor-claude`, `-codex`, `-gemini`, `-opencode`,
  `-cursor`, `-antigravity`, `-pi`, `-qwen`, `-kimi`. Only for dots, tile marks, and chart
  series, and always beside the vendor's name: Claude's terracotta and Codex's green are
  too close for a red-green reader without a label. Agents with no colour get
  `muted-foreground`. With `data-agent-icons="mono"` the tiles are neutral.
- **Level** (state of a limit): `--level-ok`, `--level-warn`, `--level-over`, a fixed ramp
  independent of the accent (the default amber equals the warning colour). Under 75 % ok,
  75 to 89 % warn, 90 % and up over. Rust decides the level and its words; the UI shows the
  words with a warning mark.
- **Kind** (token type inside a stack): `--kind-1` to `--kind-4`, steps of `foreground`
  (85 / 58 / 40 / 20 % in light; 3 and 4 are 36 / 18 % in dark), so a stack split by type
  never borrows a vendor's or the accent's hue.
- **Reclaim groups**: `--group-xcode`, `-package-caches`, `-android`, `-projects`,
  `-editors`, `-toolchains`, `-local-ai`, `-containers`, `-other`. Used for the group icon
  tile, the treemap tile (30 % of the colour on `card`, a 2 px top edge at 70 %), and the
  bar segments, never for text.
- **Text never wears a data colour.** Values and labels are `foreground` tones; the coloured
  mark sits beside them.

Every mark is at least 3:1 on its surface, except older bars drawn at reduced strength; the
hover readout, legend, and tooltip carry their numbers.

### Primitives

- **`Ring`**: 52 px, 6 px stroke from 12 o'clock, round cap, a sliver for any value above
  zero; mono value inside; caption and detail line under it; `role="meter"`. With a pace
  from Rust, a short radial tick marks where an even spread would be now.
- **`Meter`**: label and mono value on one line over a 4 px bar whose track is the fill at
  22 %, then the level's words and note; the pace tick overhangs the bar by 2 px.
- **`PaceLine`**: "6% in reserve · Lasts until reset" in `muted-foreground`, or "12% in
  deficit · Runs out in 1d 20h" in `warning-ink`; the words carry it.
- **`LimitGauge`**: one limit window in the user's style: ring, bar, or number.
- **`ThinMeter`** and **`LimitLine`**: a window as words over a 2 px meter; stale or reset
  readings draw in `muted-foreground` and say "As of ...".
- **`StatCard`**: card, label in `muted-foreground`, one `numeral` figure, a detail line,
  optional ring or meter. One row per view, never nested. With `onOpen` the whole card is a
  button.
- **`BarChart`** and **`BarStrip`**: stacked columns with a 2 px surface gap, rounded cap,
  square at the baseline; current bucket full colour, older ones faded; no gridlines, a
  hairline baseline; values only on the current and the tallest bar. A strip is a sparkline
  of thin bars with no axis.
- **`StackedArea`** (Usage hero): series stacked as areas with a crosshair that snaps to a
  bucket, 1-2-5 axis ticks (`niceScale`), `DayStrip` for the range. Hover shows a
  `ChartTip`.
- **`StackedColumns`**, **`Curves`** (monotone cubic, `monotonePath`), **dot heatmap**
  (`UsageHeat`, weekday by hour, square-root ramp), **`ChartTip`** (title, rows of swatch,
  label, mono value; never takes the pointer). Curves adapted from T3 Code (MIT); the
  attribution stays in the code comment.
- **`VendorDot`** / `vendorColor(agent)`: the vendor's 8 px dot and its colour.
- **Pace and levels in the menu bar** are monochrome by design (see Brand mark).

## Motion

200 ms (`--dur`) with `--ease-out-quick: cubic-bezier(0.22, 0.8, 0.24, 1)`. Keyframes:
`rise` 180 ms (menus, popovers), `pop-in` 140 ms, `sheet-rise` 220 ms (Dialog),
`sheet-drop` (legacy sheets), `fade-in` 160 ms, `toast-in` 200 ms, `shimmer` and `skel`
(skeletons), `spin`, `working-pulse`. `prefers-reduced-motion` turns every one of them off.
Motion explains a change (a thumb sliding, a menu appearing); it does not decorate.

## Icons

Hand-drawn 16 px set, 1.5 px strokes, round joins (`components/icons.tsx`); the settings
glyph is a real eight-tooth cog, not a sun. Runtime glyphs come from `simple-icons` and are
matched first by framework label, then by process name; unknown runtimes get a terminal
prompt. Opener icons (`OpenerIcon`) prefer the app's own icon read by Rust, then a
`simple-icons` brand glyph, then the generic editor or terminal mark. Icons are
`currentColor`; they take the colour of the text they sit with.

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
Geist Mono Medium widened by one pixel at 2x (its stems are too thin to survive a 1x
display otherwise). Sizes are cap heights, not font sizes: 8 pt capitals for one-line
text, a 6 pt label over an 8 pt value when stacked (the menu bar's own 13 pt text has
9 pt capitals); 3 pt bars with a 35 % track, a 16 pt ring with a 3 pt stroke; 6 pt
between slots. Every baseline, cap top, glyph advance, bar edge and slot width is a
whole point, so the copy a 1x display gets (macOS halves the 2x image) stays sharp. Monochrome on
purpose: a template image follows the menu bar's light or dark look by itself, and a
coloured item would need its own appearance detection (a separate decision). Expect a redraw when the final
name lands.
