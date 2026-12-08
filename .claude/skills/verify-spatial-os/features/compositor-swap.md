# Compositor swap

The Compositor menu in the side panel replaces the compositor while the apps keep running. The new compositor starts from its own layout (`compositor` lays panels out in a row, `compositor-vertical` stacks them), the URL query follows (`?compositor=vertical`), and any press or drag in progress is cancelled.

## Sub-features

- `swap-layout` choosing the other compositor re-lays-out every panel and volume.
- `swap-apps-survive` app state (counter value, picked colour) survives the swap.
- `swap-url` the URL query reflects the current compositor; loading it starts with that compositor.
- `swap-back` swapping back restores the row layout.

## How to get to it (user POV)

- Choose `compositor-vertical` or `compositor` in the Compositor menu at the top of the side panel.
- Open `http://localhost:<port>/?compositor=vertical` directly.

## Driving it with drive.ts

Preconditions: baseline (counter at 0, color red).

- **Make state.** Run `D click-panel counter 128 192` and `D click-panel color 157 212` so there is app state to keep.
- **Swap.** Run `D compositor compositor-vertical`. Output `compositor` is `compositor-vertical` and `url` ends in `?compositor=vertical`. `D state` shows panels at x = 0 stacked in y on z = −1.6, cube moved to x ≈ 0.9. Screenshot.
- **State survived.** `D count counter 240,240,240` still reads `1152` (digit `1`), as before the swap, and `D pixel color 128 80` is still `[70,120,240,255]`.
- **Clicks still route.** Run `D click-panel counter 128 192` again; the count changes accordingly.
- **Swap back.** Run `D compositor compositor`. Output `url` has no `compositor` query; panels return to the row.
- **URL entry.** `cleanup.ps1`, then `launch.ps1 -Query "?compositor=vertical"`; `D state` reports `compositor-vertical` from the start.
- **Proof.** `state` before/after, screenshots, URL outputs, in `.verify/evidence/compositor-swap-<ts>/`.

## Gotchas

- The menu is a native `<select>`; `drive.ts` clicks it, then uses arrow keys and Enter. Setting `.value` from script would skip the `change` path the user takes.
- Under `compositor-vertical` the stacked panels reach y = ±1 at z = −1.6, near the top and bottom of the 60° view; a click near a panel's outer edge may land off screen. Aim at content centres.
- The cancel-on-swap for an in-progress press can't be driven by `drive.ts` (each command releases before returning); report it as not verified here, or rely on `deno task test`, which covers it.
