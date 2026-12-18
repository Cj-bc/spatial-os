# Panel apps

The counter and color apps each draw a 256×256 panel, and the clock shows its digits as glowing dots in a volume, with no panel or background. A user clicks the counter's blue + to count up, clicks one of four swatches on the color panel to fill its big rectangle, and watches the clock show local time and date, updating every second.

## Sub-features

- `counter-plus` a press and release inside + increments the number shown.
- `counter-cancel` a press on + that is released outside it does not count.
- `color-pick` clicking a swatch fills the big rectangle with that colour and outlines the swatch.
- `clock-tick` the time text changes once a second.

## How to get to it (user POV)

- Click the + button on the left panel (under `compositor`) or the top panel (under `compositor-vertical`).
- Click one of the four swatches along the bottom of the middle panel.
- Look at the clock, the floating digits below the panels and left of the cube.

## Driving it with drive.ts

Preconditions: baseline, counter at 0 (fresh launch), color showing red.

- **Counter baseline.** Run `D count counter 240,240,240`. A `0` lights 12 font cells of 144 px each: expect `1728`. Save a screenshot.
- **Click + twice.** Run `D click-panel counter 128 192` (+ is the rect x 64–192, y 160–224); the count reads `1152` (digit `1`, 8 cells). Click again: `1584` (digit `2`, 11 cells). Screenshot shows `2`.
- **Cancelled press.** Not drivable with `drive.ts` yet (it has no press-move-release on a panel's content). Report as not verified, or extend `drive.ts` with a press/move/release command first.
- **Pick blue.** Run `D click-panel color 157 212` (third swatch). `D pixel color 128 80` reads `[70,120,240,255]`; before it was `[230,70,70,255]`. Other swatches: green at px 99, yellow at 215 (same py), colours `70,200,110` and `240,200,60`.
- **Clock ticks.** Save two screenshots 2 s apart and compare the seconds. `count` and `pixel` read panel pixels, and the clock is a volume, so they cannot read it. Also check the date text against today with the screenshot. The desktop has no floor or walls, so the clock always floats here; leaning and its shadow on a floor are covered by `cargo test` and `deno task test`.
- **Proof.** Screenshots before/after and the readbacks above, in `.verify/evidence/panel-apps-<ts>/`.

## Gotchas

- The side panel (HTML, top-left, about 245×280 CSS px) overlaps the counter panel's top-left corner under the default layout. A click aimed there hits the HTML panel, not the app. The + button is clear of it.
- `count` with `240,240,240` on the counter assumes the default font scale 12; a font or layout change in `components/gfx` or the counter changes the expected numbers. Recompute from a fresh baseline, do not copy them blindly.
- PowerShell turns unquoted `240,240,240` into three args; `drive.ts` accepts both forms.
- The counter state persists for the launch; a second run of this recipe on the same instance starts at the old count.
