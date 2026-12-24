# Drag panels

Every panel has a 4 cm frame around it. Pressing the frame and moving the pointer drags the panel; the panel keeps turning to face the origin and stays where it is dropped. The app under the frame is told nothing.

## Sub-features

- `drag-move` the panel follows the pointer while the frame is held and stays after release.
- `drag-no-app-input` pressing the frame does not press the app's content.
- `drag-limits` the panel stays between 0.5 m and 6 m from the origin.

## How to get to it (user POV)

- Press on the grey frame strip of any panel (top strip is easiest), move the mouse, release.

## Driving it with drive.ts

Preconditions: baseline.

- **Drag color down.** Run `D state` and note `color`'s centre (`0.5, 0, -2`). Run `D drag-panel color 0 120`. Output `to` has a lower `y` with `|center|` still about 2 m. `D state` shows the same new centre after release. Screenshots before and after.
- **No app input.** Run `D count counter 240,240,240`, then `D drag-panel counter 0 60`, then count again: the number is unchanged.
- **Limits.** Drag a panel by a large amount (e.g. `D drag-panel color 0 -2000`): its distance from the origin in `state` stays within 0.5–6 m.
- **Proof.** `state` before/after, the `drag-panel` output, screenshots, in `.verify/evidence/drag-panels-<ts>/`.

## Gotchas

- The grab point is 2 cm above the panel's top edge, which is inside the frame. If the side panel (HTML, top-left) covers that point, the press hits the HTML and nothing drags: the counter's top strip is partly under it in the default layout, so drag the counter by a larger move from a visible strip or close the overlap by testing on another panel.
- Desktop mouse rays all start at the origin, so a hand moving while it drags (which carries the panel with it) is never exercised here; that is Quest-only.
- `drag-panel` moves in 10 steps with a frame between each. A single big jump also works but is less like a user.
