# spatial-os verification map

This directory is the maintained source for verifying the user-facing behaviour of the spatial-os desktop page. Read this index before driving the page, then use the matching feature file as the recipe.

## Baseline preconditions

- Launch with `launch.ps1 -Build` (port 18443, DevTools 19333) from a fresh build of the code under test.
- `doctor.ps1` passes: status `ready`, WebGL2 present, four apps running (`counter#1`, `color#2`, `clock#3`, `cube#4`) under `compositor`.
- Baseline layout under `compositor`: counter and color panels at x = −0.5, +0.5 on z = −2; the clock and cube volumes below and in front at (−0.3, −0.55, −1.4) and (0.35, −0.55, −1.4). Under `compositor-vertical` the panels stack on x = 0, z = −1.6 and the volumes move right, to x = 0.9.
- The desktop has no room unless the page is launched with `-Query "?room=demo"`.
- Never drive an instance this run did not launch. Never drive the user's own `deno task serve` on 8443.

## Driving conventions

- `D` below means `deno run --no-config --allow-net=127.0.0.1 --allow-write=.verify .claude/skills/verify-spatial-os/scripts/drive.ts`.
- Start each recipe from the baseline unless its preconditions say otherwise. State carries over between `D` calls within one launch (counts, open apps, positions); relaunch for a clean baseline.
- Address apps by name and `--nth`, never by owner id: ids are never reused, so they differ after any add/close.
- Every action goes through real mouse/keyboard input; readbacks (`count`, `pixel`, `volume-colors`, `state`) only observe.

## Proof and skip reporting

- Save to `.verify/evidence/<feature>-<timestamp>/`: `state` before and after, screenshots before and after, and the readback named in the recipe.
- Report the feature ID and entry point with each artifact.
- An entry point that needs a headset (anything in XR) is reported as not verified here, with the reason, never as verified through the desktop path.

## Feature entry contract

Each feature file starts with an H1 title and one paragraph describing the user-visible behaviour, then exactly four H2 sections in this order: `Sub-features`, `How to get to it (user POV)`, `Driving it with drive.ts`, `Gotchas`.

## Features

- [Panel apps](./panel-apps.md) covers clicking the counter's +, picking a colour, and the clock ticking.
- [Cube volume](./cube-volume.md) covers clicking a face of the 3D cube to toggle its colour.
- [Water](./water.md) covers water running over the made-up room of `?room=demo`, and the tap it comes from.
- [Drag panels](./drag-panels.md) covers moving a panel by its frame.
- [App launcher](./app-launcher.md) covers adding and closing apps from the side panel.
- [Compositor swap](./compositor-swap.md) covers switching compositors while apps keep running.

Not covered on the desktop (Quest 3 only, by hand): Enter VR, controller and hand-pinch input, passthrough, snapping to Space Setup walls, moving the hand while dragging, tracking-loss grace.
