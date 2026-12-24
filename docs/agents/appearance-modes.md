# Appearance modes

Moved verbatim from AGENTS.md on 2026-11-24. Cut to Light and Dark on 2026-12-05.

### Appearance modes (browser client)

The client offers exactly two modes in Settings: **Light** and **Dark**. Their
persisted ids are `light` and `dark`. Fun, Manga, 中国风, Windows XP and
Cyberpunk were removed on 2026-12-05, with their sheets, palettes, fonts and
ink art. `themeStore.ts` sends a retired id to the mode with the brightness it
had: `manga`, `comic`, `xp` and `one-light` open in Light, and every other id
(`fun`, `candyland`, `guofeng`, `cyberpunk`, `octiq`, anything unknown) opens
in Dark.

- Dark is the default palette in `design-system.css`. Light is the one palette
  file under `web/src/lib/themes/`.
- `web/src/lib/theme.ts` translates its shadcn-shaped tokens (`--primary`,
  `--card`, `--muted-foreground`) into the app's semantic variables
  (`--accent`, `--bg-1`, `--fg-2`). A palette sets colours and corner radii
  only, never fonts or shadows. It may name its radius rungs outright
  (`--radius-sm/md/lg/pill`).
- The terminal cannot read a `var()`, because xterm hands its palette to WebGL. So
  `web/src/lib/xtermTheme.ts` resolves variables through hidden elements and a
  1×1 canvas: one element per colour, never one element given each colour in
  turn, which Chrome 155 read back stale (every colour after the first was the
  first, so the terminal's text was its background colour). Magenta and cyan
  are fixed values with a deeper pair for a light mode.
- Text on a fill uses `--accent-fg` / `--danger-fg`, not hardcoded white.
- Both modes are neumorphic: see **Depth** below.
- `vite.config.ts` keeps `test: { css: true }`; otherwise Vitest stubs raw CSS
  imports to an empty string and Light silently uses fallback colours.

### Depth

One light, above and to the left (315 degrees), in both modes. The page, the
sidebar and the chat are one surface; everything else is told apart by whether
it stands out of it or is pressed into it. It is not a mode or a setting.

- The tokens live in `design-system.css`: `--raised`, `--raised-sm`,
  `--raised-knob`, `--raised-solid`, `--sunken`, `--sunken-sm`, `--track`,
  `--pressed`, `--floating`, `--overlay`, `--control-edge`, `--rim`,
  `--press-in`, `--press-out`, built from `--shade-hi` / `--shade-lo` /
  `--shade-cast`. Light changes only the
  shade and rim colours. A component takes a token and writes no light recipe
  of its own; a palette sets no shadows.
- `styles/25-depth.css` says which surface takes which. It sets depth, the few
  edges depth cannot carry and the fill of a field, and nothing that changes a
  box. The question block's marks are in `components/InlineQuestions.css`.

| Role | What takes it |
| --- | --- |
| Raised | decision and question cards, grouped panels, secondary buttons, the selected segment, switch and slider knobs |
| Raised solid | primary buttons (they keep their fill) |
| Sunken | composer, inputs and textareas, search, the selected sidebar row, segmented and switch tracks, unchecked checkboxes and radios |
| Track | progress and usage bars |
| Pressed | a raised button on `:active` |
| Floating | a menu, popover, tooltip or toast that sits on the page |
| Overlay | what sits over a scrim, an image, a video or darkened content: dialogs, sheets, drawers, side panels |
| Flat | message text, prose, code, diffs, terminal, tool rows, list rows, a settled card |

- Floating or overlay is chosen by what is behind the thing, not by what it is
  called. The page's light side turns into a white glow over a scrim.
- When a component gets a depth role, check each of its lifecycle states
  (waiting, working, settled, dismissed, folded, departed): clearing
  background and border does not clear an inherited `box-shadow`. A state that
  drops the surface goes in the Flat rule of `25-depth.css`.
- Pressed and disabled are not lists. A `button`, `a` or `summary` that is
  held or disabled gets new values for its own `--raised*` tokens, so a
  component that takes a token needs nothing more. A knob takes
  `--raised-knob`, which does not change with the control around it.

- Repeated rows get no blurred shadow and no `box-shadow` transition: a long
  chat scrolls through thousands of them.
- A control on a tinted card takes `--raised-sm-tinted`, whose light side is
  dimmer: the full one reads as a glow on a tint.
- The composer's model accents are pastels. As text they are read through
  `--accent`, which in Light is the inked form; `--composer-accent` is for
  fills and edges only.
- A shadow is never the only sign of a state. Selected, checked, disabled,
  focused and invalid each keep a second cue, and `:focus-visible` keeps its
  outline.
- Depth alone does not show every edge, least of all in Dark: keep the
  hairline, `--rim` or `--control-edge` where a control would disappear.
- `forced-colors` drops shadows, so anything that had only depth gets an
  outline there; `prefers-contrast: more` strengthens the edges.
- An unchecked checkbox or radio is drawn by us and a checked one by the
  browser, so their sizes must match per engine (13px, 12px in WebKit).
