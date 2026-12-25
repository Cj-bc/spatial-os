# App launcher

The side panel at the top left lists the running apps as `<name> #<owner>` with a × to close each, and has an "App to add" menu with an **Add** button that starts another copy of a built-in app. A new panel goes to its layout slot or the nearest free spot.

## Sub-features

- `launcher-add` Add starts a new instance; it appears in the list and on screen.
- `launcher-close` × removes the app from the list and its panel or volume from the scene.
- `launcher-click-new` a newly added app takes real clicks.
- `launcher-limit` adding past the surface limit (16 total, 4 per component) fails with a message in the status line.

## How to get to it (user POV)

- Pick an app in the "App to add" menu (`counter`, `color`, `clock`, `cube`, `water`) and press **Add**.
- Press × next to an app in the list.

## Driving it with drive.ts

Preconditions: baseline.

- **Add a counter.** Run `D add counter`. Output `apps` ends with `counter#5`. `D state` shows a second counter panel at a free spot (not overlapping another panel's centre). Screenshot.
- **Click the new one.** Run `D click-panel counter 128 192 --nth 1`, then `D count counter 240,240,240 --nth 1` goes from `1728` (digit `0`) to `1152` (digit `1`, 8 cells); the first counter (`--nth 0`) is unchanged.
- **Close color.** Run `D close color`. Output `closed` names `color#2`; `apps` no longer has it; `D state` has no color panel. Screenshot shows the panel gone and the list updated.
- **Limit.** Add volumes past 2 per component (`D add cube` twice) and check the status line in `state` for a failure message and that the app count stopped growing. Record what happens; the exact message is the app's choice.
- **Proof.** `state` before/after each action and screenshots in `.verify/evidence/app-launcher-<ts>/`.

## Gotchas

- Owner ids keep counting up after a close; do not hard-code `#5` in assertions beyond a fresh baseline.
- The launcher list redraws only when the host applies a change at the next frame; `drive.ts` waits for frames, but a hand-written check right after clicking may see the old list.
- The list is HTML and does not exist in VR.
