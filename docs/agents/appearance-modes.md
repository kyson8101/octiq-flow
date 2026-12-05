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
- `vite.config.ts` keeps `test: { css: true }`; otherwise Vitest stubs raw CSS
  imports to an empty string and Light silently uses fallback colours.
