---
name: verify-spatial-os
description: Launch the spatial-os desktop page (WebAssembly apps + compositor rendered in WebGL2) in a headless Edge on Windows and drive it with real mouse and keyboard events over CDP, to prove a change works the way a user sees it — clicking app panels, the cube volume, dragging panels by their frame, adding/closing apps and swapping the compositor from the side panel. Use after changing components/, host/, web/ or wit/, or whenever a claim about the running page needs evidence. Does not cover the WebXR/Quest path.
---

# Verify spatial-os in a real browser

The app is a static page in `dist/` (built in the `spatial-os-dev` container) that runs WebAssembly
components on a TypeScript host. On the desktop it is a fixed camera at the origin looking down −Z;
mouse clicks become rays. Everything below runs from the repo root in PowerShell on the Windows dev
machine. Scripts live in `.claude/skills/verify-spatial-os/scripts/`.

Prerequisites (check once): `wslc images` lists `spatial-os-dev` (build it per README if not),
`deno` is on the host PATH, and Edge (or Chrome) is installed. The browser path is the only thing
that runs on the host besides `deno`; the build and the server run in the container, as the README
requires.

## Launch

```powershell
pwsh -NoProfile -File .claude/skills/verify-spatial-os/scripts/launch.ps1 -Build
```

- `-Build` runs `deno task build` in the container first. Omit it only when `dist/` is already newer
  than every change you want to verify (doctor tells you). Without `dist/main.js` it builds anyway.
- Serves `dist/` from a container named `spatial-os-verify-<Port>` on `-Port` (default **18443**)
  and starts headless Edge with SwiftShader WebGL2, a throwaway profile, window 1280×800, and
  DevTools on `-CdpPort` (default **19333**). `-Query "?compositor=vertical"` starts with the
  other compositor.
- Ready when it prints `launched: ...`. The page itself is ready when doctor passes (the host has
  loaded every component and the status line says `ready`).
- Isolation: a second instance needs both a different `-Port` and `-CdpPort`, and every `drive.ts`
  call then needs `--port`/`--cdp`. Launch refuses if either port is taken or `.verify/run-<Port>.json`
  exists. The defaults stay off the user's own `deno task serve` (8443) and `tests/browser/click.ts`
  (9333), so never drive those.
- Teardown: see Cleanup.

## Doctor

```powershell
pwsh -NoProfile -File .claude/skills/verify-spatial-os/scripts/doctor.ps1 [-Port 18443]
```

Read-only. Fails if the recorded browser PID or container is gone, if `dist/main.js` is older than
the last commit touching `components host web wit scripts/build.ts` (relaunch with `-Build`), or if
the page is not ready (`status` not `ready`, no WebGL2, no apps or nothing placed). It also notes
uncommitted source changes, since the timestamp check cannot see them: if you edited sources, you
must have launched with `-Build` after the edit. Run it first, and again whenever anything looks off.

## Drive

```powershell
function D { deno run --no-config --allow-net=127.0.0.1 --allow-write=.verify .claude/skills/verify-spatial-os/scripts/drive.ts @args }
D help
```

Each call connects to the page, waits for it, prints one JSON object, and exits 1 on failure
(`"ok": false` with the reason). Add `--port N --cdp M` for a non-default instance, `--nth K` to pick
the K-th instance of an app (by owner id, 0-based).

| Command | What it does |
| --- | --- |
| `state` | compositor, running apps (`name`, `owner`), each panel/volume's centre and size, status line |
| `click-panel <app> <px> <py>` | real mouse press+release at that pixel of the app's 256×256 surface (origin top-left) |
| `click-volume <app> <x> <y> <z>` | real click at a volume-local point in metres (box centre 0,0,0; cube faces at ±0.15) |
| `drag-panel <app> <dx> <dy>` | press the panel's top frame strip, move by dx,dy CSS px in 10 steps, release; prints old/new centre |
| `pixel <app> <px> <py>` / `count <app> <r,g,b>` | read the app's surface: one RGBA, or how many pixels have that colour |
| `volume-colors <app>` | per-vertex colour histogram of the app's volume mesh |
| `add <app>` / `close <app>` | use the side panel: pick in "App to add" + press **Add**; press the × labelled `Close <app> #<owner>` |
| `compositor <name>` | pick `compositor` or `compositor-vertical` in the Compositor menu with the keyboard |
| `screenshot <file>` | PNG of the page; the path must be under `.verify/` |
| `occlusion-flicker [frames] [seed]` | draws the current scene through the real renderer over a synthetic 256×192 sensed depth (hand at 1 m left, wall at 6 m right, the edge texels reassigned at random each frame) and reports per-pixel alpha change between frames. Compare runs with the same seed; the first frame has no history, so use 30+ frames |

How it finds things: on connect it shadows `spatial.host.frame` on the instance (the handle
`web/main.ts` exposes for automation) to remember the last frame the host drew. Panel and volume
positions come from that frame and are projected through the desktop camera (60° vertical FOV,
`host/hardware/desktop.ts`), so clicks follow whatever layout the compositor chose. Side-panel
controls are found by their ids and ARIA labels (`#catalog`, `#add`, `#compositor`,
`button[aria-label="Close <app> #<owner>"]`). Readbacks go through `spatial.host.registry`, which is
exactly what the renderer draws from.

The input is real (CDP `Input.dispatchMouseEvent`/`dispatchKeyEvent` → pointer events on the
canvas → host input queue → compositor hit test → app). Never call `host.launch`, `terminate`,
`replaceCompositor`, `input.down` or app exports directly as "proof": that skips the path you are
verifying. Readbacks through the registry are fine; they observe.

In PowerShell, quote comma lists only if you like: `count` accepts `240,240,240` or `240 240 240`.

## Evidence

Put each run's proof in `.verify/evidence/<feature>-<yyyyMMdd-HHmmss>/` (gitignored, survives
cleanup). A proof has:

1. the `state` JSON before (save with `D state > $ev/state-before.json`),
2. a screenshot before and after the action,
3. the readback that shows the effect (`count`, `pixel`, `volume-colors`, `state` after),
4. for lifecycle features, the panel list and the compositor name/URL after.

Standards: drive the real user path above; capture the action and the resulting state, not only the
final screen; check the side effect in host state (surface pixels, mesh colours, app list, compositor
name, URL query) alongside the screenshot. A journey whose precondition is missing fails and says
why; do not weaken it to pass.

## Cleanup

```powershell
pwsh -NoProfile -File .claude/skills/verify-spatial-os/scripts/cleanup.ps1 [-Port 18443]
```

Kills only the browser process tree whose PID launch recorded, removes only the container it named,
deletes the throwaway profile and `.verify/run-<Port>.json`. `.verify/evidence/` is never touched.
Run it after every run, including failed ones. Never kill `msedge.exe` by name: the user's own Edge
is the same executable.

## Out of scope

WebXR (Enter VR, controllers, hand pinch, passthrough, wall snapping from Space Setup planes, moving
the hand while dragging) needs a Quest 3 and is checked by hand; see the README's verification table.
Headless Edge reports no XR, so the Enter VR button stays hidden here. Rendering uses SwiftShader, so
colour and geometry are right but frame rate means nothing.

## Feature map

`features/README.md` indexes one file per user-facing feature, each with how to reach it, how to
drive it with `drive.ts`, and the observable end state that proves it. A change touching a feature
is verified against every entry point its file lists.
