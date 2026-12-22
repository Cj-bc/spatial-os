# spatial-os
experimental spatial os using wasm for portability and security. project name is not decided yet.

**Status: proof of concept.** WebAssembly components (apps and a replaceable compositor) run on a small trusted host in the browser. The same host runs as a desktop mock and in WebXR, and it has been confirmed on a Quest 3. It is not a security boundary against hostile code yet. See [Threat model and limitations](#threat-model-and-limitations).

## Native Godot / OpenXR prototype

The [Godot host](godot/README.md) runs the four Rust apps on standalone Quest (Wasmi) and PC (Wasmtime) using Godot XR Tools. It has a desktop mouse fallback. The browser host remains available for WebXR, phone layouts and replaceable compositors.

## Development environment

The toolchain runs inside a container so that build tools and npm code never run on the host. On Windows the runtime is `wslc`. On Linux use whichever of `podman` or `docker` you have. The commands below take the same arguments in all three.

| Tool | Version | Pinned in |
| --- | --- | --- |
| Rust | 1.100.1 | `Containerfile`, `rust-toolchain.toml` |
| wasm-tools | 1.264.0 | `Containerfile` |
| wit-bindgen (crate) | 0.64.0 | component `Cargo.toml` files |
| Deno | 2.9.8 | `Containerfile` |
| @bytecodealliance/jco-transpile | 0.25.0 | `Containerfile` (`$JCO_TRANSPILE`) |
| wrangler | 4.171.0 | `deno.json` |

Components target `wasm32-unknown-unknown` and are wrapped with `wasm-tools component new`. That keeps WASI imports out of them, which the host relies on to reject unexpected imports.

The image carries jco's transpile library, not the full `jco` CLI. The CLI also pulls in componentize-js, TypeScript and other tools this project does not use, about 300 MB more.

Build the image. The build runs `container/check.sh`, which compiles a one-function component, checks that it has no imports, transpiles it, and calls it from Deno. A successful build means the toolchain works.

```sh
wslc build -t spatial-os-dev -f Containerfile container
```

Open a shell with the repository mounted at `/work`. The named volumes hold the cargo and Deno caches between runs, and the image itself ships with both caches empty. In PowerShell, write `${PWD}` for the current directory.

```sh
wslc run --rm -it \
  -v "$PWD:/work" \
  -v spatial-os-cargo:/usr/local/cargo/registry \
  -v spatial-os-deno:/home/dev/.cache/deno \
  spatial-os-dev
```

Add `--network none` once dependencies are cached to build fully offline. Rerun the toolchain check with `spatial-os-check`. `scripts/build.ts` shows how to call the transpiler from Deno.

On Linux with rootless Podman, add `--userns=keep-id` so files written to `/work` belong to your user.

## Build, test and run

Run these inside the dev container from `/work`.

```sh
deno task build   # components, import allowlist, jco transpile, bundle into dist/
cargo test --workspace
deno task test    # host + real components with synthetic input
deno task check   # type-check
deno task serve   # serve dist/ on port 8443
```

The first build needs network access to fetch crates, JSR packages and esbuild. Later builds work with `--network none`. The page loads nothing from outside `dist/`. The one request it makes elsewhere is for the weather apps: the host asks [Open-Meteo](https://open-meteo.com/) for the current weather at a place rounded to 0.1° (about 10 km), with no cookies or referrer. `?weather=rain` (or `clear`, `partly-cloudy`, `cloudy`, `fog`, `drizzle`, `snow`, `thunderstorm`) makes the weather up instead and sends nothing; `?location=35.68,139.69` sets where "here" is instead of asking the browser.

To view the desktop mock, publish the port with `-p 8443:8443` on the `run` command and open `http://localhost:8443/`. Add `?compositor=vertical` to start with the replacement compositor, or `?compositor=mobile` for the phone one described below. The host code is the same in every case.

The panel at the top left lists the running apps. On a phone it sits at the bottom, just above the strip for swiping home, and starts folded; tap **Menu** to open it. Press × next to one to close it, or pick an app and press **Add** to start another copy. Only the apps built into the page can be added. The compositor menu swaps the compositor while the apps keep running; the new one starts from its own layout, and a press or drag in progress at that moment is cancelled. The panel is part of the page, so it is not shown in VR.

`tests/browser/click.ts` checks the page in a real browser from the host machine. Start a Chromium-family browser with `--remote-debugging-port=9333` on `http://localhost:8443/`, then run `deno run --no-config --allow-net=127.0.0.1:9333 --allow-write=. tests/browser/click.ts out.png`. It clicks with real mouse events and fails unless the counter reads 2 and the swatch is blue.

### Phone

On a phone (a touch screen under 600 px on its short side) the page starts with the mobile compositor (`components/compositor-mobile`) instead of the spatial one. It works like a phone's home screen and is driven with fingers. Every app is a card that moves between three places:

- **Home screen.** Each app is a tile showing its live content. Tap a tile to open the app. With more apps than fit on one screen, the tiles go onto pages: swipe sideways to turn them, and the dots at the bottom show which page is shown. Swipe up from the bottom edge for the app switcher.
- **An open app** fills the screen and gets every touch, except in the strip along the bottom edge under the home bar, which belongs to the system. A finger put down there moves the app's card:
  - flick up, or drag nearly halfway up, to go home; the card shrinks back into its tile;
  - drag up a little and let go for the app switcher;
  - swipe sideways along the bottom to move between apps. They lie in a row in the switcher's order, older ones to the left: swipe right to go back to the app used before, and keep swiping right to go further back; swipe left to come forward again. While you keep swiping the row stays as it is. Once you rest on an app for 3 seconds, touch it, or leave it for the switcher or home, it becomes the most recent app.
- **App switcher.** One card per app, the most recent in the middle. Swipe sideways to go through them, tap one to open it, and flick one up to close the app. Tap between cards, or swipe up from the bottom edge, to go home.

Cards move on springs. The speed of the finger when it lets go carries into the animation, and a scroll past its end gives a little and springs back. A finger resting on an app is cancelled if the app leaves the screen under it. An app started from the menu opens at once.

Apps are drawn at the size they asked for (256×256 for the apps here) and scaled to fit, so on a tall screen a square app has a band above and below it. Volumes, such as the cube, are cards too: they are placed nearer or further away so that they look the size of their card, and once open they take touches on their collider. With a mouse on a desktop, `?compositor=mobile` gives the same thing, with the mouse as a finger. In VR, where there is no flat screen, the phone floats half a metre ahead.

### Deploy to Cloudflare Workers

`dist/` is a static site, so it deploys as Workers Static Assets. `wrangler.jsonc` names the Worker `spatial-os` and points at `dist/`; there is no Worker script. The sourcemap `dist/main.js.map` is published with the rest. `workers_dev` and `preview_urls` are set to `true` in `wrangler.jsonc` so that the `workers.dev` URL and preview URLs stay on.

#### CI

`.github/workflows/ci.yml` builds the dev image and runs `cargo test --workspace`, `deno task build`, `deno task check` and `deno task test` inside it (the build comes first because it generates `web/gen` and `tests/gen`), so the toolchain stays out of the runner. The image layers and the cargo and Deno caches are cached between runs. That job has no secrets; it hands `dist/` on as an artifact.

The separate `godot-web` job exports the [Godot WebXR preview](godot/README.md#web-preview), boots all seven apps in headless Chrome (with made-up weather) and publishes the `godot-web` artifact for 14 days. Download it from the Actions run summary and serve the extracted directory over HTTP. Use **Actions → CI → Run workflow** for a build without deployment.

CI also packages and tests a compressed copy for Cloudflare. Open **Godot preview (WebXR and mouse)** in the PR comment or visit `/godot/` on the deployed site. The root URL still serves the TypeScript WebXR host. Both deployments wait for both browser builds.

- A push to `main` runs `deno task deploy` in the `deploy` job, which deploys to production.
- A pull request from this repository runs `deno task preview` in the `preview` job, which uploads a Worker version without deploying it, under the alias `pr-<number>`. The workflow posts the alias URL as a comment on the pull request and updates that comment on later pushes. The URL is the same for the life of the pull request.
- A pull request from a fork, or from Dependabot, is built and tested but gets no preview, because GitHub does not give those runs the secrets.
- `.github/workflows/wit-diagram.yml` redraws `docs/wit-interfaces.svg` on every push to `main` and pushes the change as `github-actions[bot]`, which needs `contents: write`. If `main` is protected against direct pushes, let GitHub Actions bypass that rule, or the job fails. On a pull request it only notes whether the merge will change the diagram.

Only the `deploy` and `preview` jobs use the `deploy` environment, and they run nothing but wrangler on the built `dist/`. Set these as secrets of the `deploy` environment, not as repository secrets: `CLOUDFLARE_API_TOKEN`, with the "Workers Scripts: Edit" permission, and `CLOUDFLARE_ACCOUNT_ID`. The environment must let pull request branches deploy as well as `main`, or previews wait or fail. The Worker must exist before the first preview, because `wrangler versions upload` refuses to create it and tells you to run `deploy` first. Merging to `main` once, or running `deno task deploy` by hand, does that.

#### Manual deploy

The commands below publish only the TypeScript host and will remove a previously published Godot preview. To preserve both hosts, pause after `deno task build`, run the [Godot Web export](godot/README.md#web-preview) and `node scripts/package-godot-web.mjs` on the host, and copy `build/godot-site/` to `dist/godot/` before deploying.

Build first, then deploy from the dev container. Pass the credentials as environment variables, since `wrangler login` needs an OAuth callback that does not reach the container. Set `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` in the host shell and name them without values so they are copied through. The token needs the "Workers Scripts: Edit" permission. Do not write it to a file in the repository.

```sh
wslc run --rm -it \
  -v "$PWD:/work" \
  -v spatial-os-cargo:/usr/local/cargo/registry \
  -v spatial-os-deno:/home/dev/.cache/deno \
  -e CLOUDFLARE_API_TOKEN -e CLOUDFLARE_ACCOUNT_ID \
  spatial-os-dev
deno task build
deno task deploy
```

`deno task deploy --dry-run` checks the configuration and the assets without credentials. The first run downloads wrangler from npm, so the container needs network access.

The site is served at `https://spatial-os.<your-subdomain>.workers.dev/`. That URL is HTTPS, so the Quest Browser can open it over Wi-Fi without the TLS setup below.

### Quest 3

WebXR needs a secure context. Two ways to get one:

- **USB, no certificate.** Connect the headset with developer mode on, run `adb reverse tcp:8443 tcp:8443`, and open `http://localhost:8443/` in the Quest Browser. Browsers treat `localhost` as secure.
- **Wi-Fi, with TLS.** Put a certificate and key in the repo (for example from `mkcert`, with the CA installed on the headset, or a self-signed pair you click through), then serve with `-e TLS_CERT=/work/certs/cert.pem -e TLS_KEY=/work/certs/key.pem -p 8443:8443` and open `https://<pc-ip>:8443/`. Windows Firewall may need to allow the port.

Press **Enter VR**. Some browsers, such as Chrome on Android phones, offer the button and then cannot start VR; there the button goes away after the first try, and stays away in that browser version. The status line shows only messages worth reading: "ready" stays out of sight, and the note that VR is unavailable fades after a few seconds. Point with a controller or a pinching hand and select to press buttons.

In passthrough, real things in front of a panel or volume hide it, the user's hands included. If the browser grants `depth-sensing` with GPU depth, every panel, volume and line compares its own depth with the headset's measured depth and fades out where it is behind, rather than being cut off. Quest's depth includes the hands, so they need no separate treatment. Each measured surface is taken to be 3% plus 2 cm further away than measured, so a panel stuck to a wall (1 cm off it) stays visible despite sensor noise. Each pixel checks 13 points within 12 px around it and is drawn by the share it is in front of, so a hand's outline is a soft edge about 24 px wide. Content fades over the 4 cm plus 4% of its distance behind a surface, so depth noise shows as shading instead of flicker. These values come from webxr-fable-demo, where they were tuned on a Quest 3. In the opaque `immersive-vr` fallback it does not apply, since the real world cannot be seen there.

## Architecture

```
XR session / mouse
   │ rays, ordered down/up/cancel
   ▼
host/hardware ──events──▶ host/runtime ──frame(surfaces, events)──▶ compositor.wasm
   ▲                          │  ◀── quads, deliveries, cursors, focus ──┘
   │ validated frame          │ validate, then deliver on-pointer to the owner
   │                          ▼
   └── WebGL2 ◀── host/surfaces registry ◀── window.update(rgba) ── counter.wasm, color.wasm
                                         ◀── volume.update(mesh) ─── cube.wasm, clock.wasm,
                                                                     terrarium.wasm, sky-window.wasm, globe.wasm
```

### Interfaces and permissions

![The worlds in wit/system.wit: the capabilities each one imports from the host, the entry points it exports, and the components built for it](docs/wit-interfaces.svg)

A component can do only what its world imports: those are the capabilities the host grants it, and the build and the host refuse any other. Its exports are the entry points the host calls. The diagram is drawn from `wit/system.wit`, `scripts/components.ts` and the limits in `host/surfaces/registry.ts` by `scripts/wit-diagram.ts`; don't edit the SVG by hand. Run `deno task diagram` to redraw it. CI does that on every merge to `main` and commits the result if it changed (`.github/workflows/wit-diagram.yml`), so a pull request does not need to include it. A new import or export interface needs a line in `INTERFACE_NOTES` saying who serves it or when it is called; without one, `deno task test` fails.

### Components

- **`wit/system.wit`** is the contract. Apps get the `app` world: they import `surfaces` and export `application`. An app that needs the time is built for `timed-app`, which adds the `clock` import and the `ticker` export. Apps that show 3D content get `volume-app`, which adds the `volumes` import and the `volume-application` export. `timed-volume-app` has both. `weather-volume-app` is `timed-volume-app` plus the `weather` import. The compositor gets `compositor-component`: it imports nothing and exports `frame`.
- **Compositor** (`components/compositor`) owns placement, hit testing, pointer capture, focus and draw order. Each frame it receives a surface snapshot and ordered input, plus a monotonic time for animation and, when the backend draws on a flat display, the screen: the rectangle the picture shows in reference space and its size in CSS pixels. It returns quads, per-surface deliveries, cursors, focus and decorations, and can ask the host to close apps. Nothing calls back into it during a frame, so there is no reentrancy. `components/compositor-mobile` is a second compositor for phones, laid out in the screen's pixels.
- **Apps** (`components/apps/*`) draw their own 256×256 RGBA pixels with a shared bitmap-font helper (`components/gfx`). A click is a down and an up inside the same button. A cancel resets it. `clock` is a `timed-volume-app`: it shows the local time and date as glowing dots of the same font in a volume, with no background, and redraws on each tick. Floating or on a wall the text stands upright, on a wall at the back of its box; set down on a floor or a table it leans back 22° and casts its shadow on the bottom of its box. It has no collider, so a pointer passes between its digits; its plate still carries it.
- **Weather apps** (`components/apps/terrarium`, `sky-window`, `globe`) are `weather-volume-app`s that show the weather as things rather than text, drawn to look real rather than blocky. They share `components/scenery`: small vector math, sRGB and light, value noise, the sun's real position from the time and place, sky colors by sun height and weather, and shapes (lumpy clouds, rain streaks and splashes, snowflakes, glows, lightning, shaded boxes and cones, soft shadows, dot text). Every vertex has its light baked into its color and a zero normal, so both renderers draw them as they are. Their meshes are large (15–23 thousand vertices), and every new one costs the host a copy and an upload, which on a headset shows as content that lags the room for a moment. So they check on each tick but redraw only when the picture changes: when weather arrives, every 5 minutes for the sun and the clouds, every minute for the sky window's clock, and on a tap. Rain, snow and clouds stand still in between. The parts that change on a tap or on the minute (the readouts, the buttons) are drawn over a kept copy of the rest of the scene, so those redraws take about a millisecond.
  - **`terrarium`**: a glass case on a walnut plinth holding a small landscape (hills, a pond, spruces, the soil in section), with the weather where you are inside it: clouds as thick as the cloud cover, rain or snow, lightning, fog, and the sun or moon where it really stands. Snow settles on the ground. The temperature glows above the lid; a tap shows the wind, then the rain.
  - **`sky-window`**: a framed window onto another city's sky, its sun or moon, clouds, hills and, at night, stars and city lights, at that city's local time. The city's name is on the frame, the time and temperature below. Two brass buttons on the bottom of the frame go to the previous and the next city, starting with "HERE" when the host knows where that is; a tap anywhere else does nothing, so it is not changed by accident. A held button lights up.
  - **`globe`**: an Earth lit by the real sun, with day and night, land from Natural Earth (`components/apps/globe/land.bin`, a 1° bitmap made by `scripts/land-mask.ts` from [world-atlas](https://github.com/topojson/world-atlas) 50m land, public domain data), clouds, and city pins topped with their weather. Drag sideways to spin it (it is redrawn every 3° of turn, not every frame); tap a pin to see that city's temperature and weather. It stands on a brass meridian when set down.
- **Weather** (`host/runtime/weather.ts`). `here` returns where the user is, if known, and `at` the current conditions at a place: a condition, temperature, cloud cover, precipitation, wind and whether it is day. Both are answered at once from a cache; a missing place is fetched in the background and the app sees it on a later call. The host rounds every place to 0.1° before using it, and a place is refetched after 10 minutes (1 minute after a failure).
- **Volumes** are boxes of 3D content. An app creates one with a size, then gives it a triangle mesh to draw (positions, normals, per-vertex colors, indices) and a separate, coarse collider mesh. The compositor never sees the drawn mesh: it hit-tests pointer rays against the collider, picks the nearest of panels and volumes, and delivers the ray and the collider hit point to the owning app in the volume's own coordinates, so the app can decide what was pressed. A volume without a collider cannot be pointed at. The compositor gives each placement a scale, which the host applies to the box, the mesh and the collider alike, and says what holds the volume up: nothing (`floating`), a level surface it rests on (`resting`) or a wall it hangs on (`mounted`). When that changes, the host calls the app's `on-volume-support` at the end of the frame, so the app can change how it looks; a new volume starts floating and is not told so. A vertex with a zero normal is drawn unlit, in its own color, and a triangle with any vertex under full alpha is see-through: the renderer draws those after everything opaque, blended and without writing depth. Volumes stay upright and turn toward the origin about the vertical only, except on a wall, where they face the room, and a plate under each box is its drag handle. They rest on level surfaces and hang on walls (see below). A volume that appears later goes where no other volume is, the same way as a panel. `components/apps/cube` is the example: clicking a face toggles its color.
- **Clock** (`host/runtime/clock.ts`). `now` returns the time since the Unix epoch, and `utc-offset` returns the local offset in seconds (from the browser's time zone), so an app works out local time itself. The host calls each timed app's `tick` at the start of the first frame of every new second, before the compositor runs, so the new pixels show in that frame. Ticks follow frames, so none happen while the page is hidden.
- **Host runtime** (`host/runtime/host.ts`) instantiates each component with an import object built for that instance and its world (`host.launch(name, module, "timed-app")` adds the clock). It calls the compositor once per frame, rejects bad output, delivers events to the owning app, and applies launches, terminations and compositor replacements at the start of the next frame. When it replaces the compositor, it sends a cancel to every app the old one had delivered a press to, on a panel or a volume, and not yet released.
- **Surface registry** (`host/surfaces/registry.ts`) assigns surface and volume IDs from one counter, so an ID names at most one of them and is never reused, and keeps them away from apps. It checks dimensions, exact byte counts and quotas, and ties every surface and volume to its owner.
- **Hardware backend** (`host/hardware`) turns XR input sources or the mouse into rays and ordered edges, and draws the validated frame in WebGL2. It makes no placement or hit decisions. XR renders both eyes from the same compositor output.

Frames and plates. Every panel is surrounded by a 4 cm frame, and every volume stands on a plate (see Volumes above); both are handles. They are drawn only while a pointer is near them, and then only as a thin outline with rounded corners along the frame's outer edge. A volume's plate is also filled with a faint, see-through mottle so it reads as a surface to set the volume on. A frame shows fully while a ray passes within 5 cm of it and fades out by 15 cm, measured in the room from the ray to the nearest point of the frame. A ray is measured only as far as what it points at, so it does not reveal a frame behind another panel, and a ray aimed at the middle of a panel, away from its edges, leaves the frame hidden. A hand or controller, the start of its ray, shows a frame from 10 cm and fades it out by 30 cm, so a frame appears as a hand reaches toward it, whichever way it points. While a frame or plate is dragged or resized it shows fully. The compositor works this out each frame and returns each frame as one decoration with a `style` (`outline` for a panel's frame, `mottled` for a plate) and an `opacity`; one that shows nothing is left out. A hidden frame can still be grabbed: pointing at it shows it. The host draws decorations blended, so they can fade, and no longer draws a separate outline round the focused panel, which would show the frame all the time.

Design. The look follows the window frames of Meta's Horizon OS on Quest: there, a panel shows no border until a hand or a ray comes near, and then a thin, light outline with rounded corners fades in, with a heavier mark at a corner that resizes. This project takes that idea, not Meta's artwork or code. The mottled plate under a volume is this project's own addition: Horizon OS has no volumes of this kind, and a filled but see-through plate shows where a volume can be grabbed and set down without hiding the room below it. The line widths, corner radius and mottle are constants at the top of the decoration shader in `host/hardware/renderer.ts`, and the reveal distances are `REVEAL_BY_RAY` and `REVEAL_BY_HAND` in `components/compositor`.

Dragging. A press anywhere on a panel's frame, corners included, starts a drag, and the app is told nothing. The grabbed point follows the ray with the movement amplified: turning the ray swings it 1.5 times as far (as an angle, in the plane of the two directions, never past straight behind the hand), and moving the hand along the ray changes its distance 4 times as much, so a panel can be pushed away or pulled in without a long reach. The push is added up frame by frame from the hand's movement along the ray only. A hand ray points from the shoulder through the hand, so swinging an arm sideways moves the hand across the ray and does not push or pull the panel. Push beyond the 6 m limit is dropped, so pulling back takes effect at once. With a still hand the panel stays where it is. The panel keeps the offset between its center and the grabbed point, so it does not jump to the ray, and it stays where it was dropped. The compositor keeps a panel between 0.5 m and 6 m from the origin. A release, a cancel or a closed app ends the drag. Losing hand tracking does not: a pressed hand keeps its last pose for 1.5 s and resumes if tracking comes back, and only then is it cancelled. Panels get their first position from the layout policy and keep it afterwards.

Resizing. The corners of a panel's frame are resize handles, as on Quest: an L that runs 10 cm along both edges from each outer corner (less on a small panel). While a pointer rests on one, or it is being pulled, a thick L is drawn along the outline there. Pressing one and moving the pointer resizes the panel; the rest of the frame still drags. The panel keeps its aspect and its center, and its content corner moves as far as the ray does across the panel's plane, so the grabbed point stays under the ray while the frame stays 4 cm wide. Its longest side stays between 0.2 m and 4 m. A volume is resized the same way by the corners of its plate: the box and its contents grow evenly, up from the middle of the plate, which stays where it is, so a volume resting on a table stays on it. Its longest side stays between 0.1 m and 3 m. The app is told nothing and keeps drawing at its own size and coordinates: a panel's pixels are stretched, and a volume's rays and hit points arrive in its own unscaled coordinates. A release or a cancel keeps the size reached, and the size is kept when the panel or volume is dragged later.

A volume can also be held with two hands. While one pointer drags or resizes it, a second pointer pressing its plate, anywhere on it, takes hold of it with both. Each hand's point rides along its own ray at the distance it held at, without a drag's amplification. The distance between the two points scales the volume within the same limits, and the point halfway between them carries it, so each hand stays on the spot of the plate it took. A volume resting on a surface stays on it while it is over it. When one hand lets go or is cancelled, the other drags on from where it holds. Panels do not take a second hand: a second pointer on a panel's frame drags it on its own. A panel that appears later takes its layout slot if no other panel is there, and otherwise the nearest free spot on a grid a slot apart, along the layout's line first and then on the rows beside it.

Snapping to walls. The host passes the room's planes to the compositor each frame; in XR they come from WebXR plane detection, which on Quest means the surfaces saved in Space Setup. Requesting it is optional, so without Space Setup or consent there are simply no walls. A plane counts as a wall when its semantic label says `wall`, or when it has no label and is vertical. While a panel is dragged with its center within 15 cm of a wall, and across from the wall rather than past its edge, the compositor draws a guide on the wall where the panel's frame would go. Releasing then sticks the panel there, 1 cm off the wall, flat against it and upright, facing the room (the side the viewer started on) instead of the origin. A stuck panel slides along the wall while dragged and comes off as soon as the drag would take it more than 3 cm away, after which it faces the origin again. Within 15 cm the guide still shows, so it has to be taken further than that before release to stay off the wall. It keeps the wall as it was when it stuck, so it stays put if the wall stops being reported. Volumes snap to level surfaces the same way. A plane counts as one when it is a `floor` or unnamed (`other`, which includes Quest's `table`) and its normal is within about 18° of vertical; walls and ceilings do not take volumes. While a volume is dragged with the underside of its plate within 15 cm of such a surface, and over it rather than past its edge, the compositor draws a guide plate where the volume would rest. Releasing sets it down there, its plate 1 cm above the surface; it stays upright and keeps turning toward the origin. A resting volume slides along the surface while dragged and comes off once the drag would take its underside more than 3 cm away; as with panels, it goes back down if released within 15 cm. Like a stuck panel, it keeps the surface as it was when it was set down. Volumes hang on walls too, if the wall stands within about 18° of upright. While a volume is dragged with the back of its plate within 15 cm of such a wall, and across from it, the guide plate shows where it would hang; releasing puts it there with the back of its plate 1 cm off the wall, upright and facing the room. It slides along the wall and comes off the same way as from a surface, and keeps the back of its plate on the wall while it is scaled. With a surface and a wall both in reach, the nearer one takes it. Placing on surfaces found in live depth, rather than in Space Setup, is planned next.

Orientation. Every panel faces the reference origin, which is where the viewer started, and stays upright: its width axis is always horizontal, so it never rolls. The compositor works this out from the panel's position and returns it as a unit quaternion on each quad and decoration. The host rejects anything that is not finite and unit length. Hit testing, pixel mapping and the frame all follow the turned plane. Panels do not follow the viewer's head after that; only the starting position matters. Straight above or below the origin there is no horizontal, and the width axis falls back to +X.

Input semantics. `selectstart` and `selectend` become down and up, carrying the ray from the event's own frame. `select` is ignored. Edges keep their arrival order and come before the frame's pose samples, so a press and release between frames survive. Removing a source, losing tracking, hiding the session or ending it sends a cancel. An up with no matching down afterwards is dropped. Pointer IDs come from the `XRInputSource` object and stay stable for the session. Rays use `targetRaySpace` pointing along local -Z, never the grip or hand joints.

### Future adapter boundary

An unkernel or Wayland adapter would sit beside the hardware backend. It would register client buffers in the same `SurfaceRegistry` under an owner of its own and route deliveries to its clients instead of to an `application` export. The compositor sees only `surface-info` records, so its policy does not change. The open questions are buffer sharing without copies and how a native client's lifecycle maps onto host launch and terminate.

## Threat model and limitations

This PoC supports only components built locally from this repo, plus the trusted JS glue jco generates.

What is enforced:

- **Imports.** Each world has an allowlist: `app` may import `surfaces`, `timed-app` may import `surfaces` and `clock`, `volume-app` `surfaces` and `volumes`, `timed-volume-app` all three, `weather-volume-app` those and `weather`, and the compositor nothing. The build fails on any other import and checks that a fixture with an extra import is caught. At runtime each instance gets only its own bindings, so a component importing anything else fails to instantiate. No WASI is provided.
- **Clock.** Only `timed-app` and `timed-volume-app` launches get `clock`; a component that imports it but is launched without it fails to instantiate. `now` is truncated to whole seconds (`nanoseconds` is always 0), so the clock is no use as a fine timer. A `utc-offset` call with a time outside what a JS `Date` holds is rejected. The offset tells the app the user's time zone.
- **Weather.** Only `weather-volume-app` launches get `weather`. Places are rounded to 0.1° before they are cached, fetched or given to an app, "here" included, so an app learns where the user is only to about 10 km, and the weather service learns only those rounded places. Each app may ask about at most 32 places; a place that is not finite is rejected. Conditions from the service are checked before an app sees them. An app can tell from `here` roughly where the user is, which is why it is a separate world.
- **Surfaces.** Sizes must be 1–1024 per side, with at most 4 surfaces per component and 16 in total. An update must be exactly width × height × 4 bytes. A handle works only in the instance that created it, enforced by per-instance classes and a second ownership check in the registry.
- **Volumes.** Each side must be over 0 and at most 2 m, and at most 4 m as drawn at the compositor's scale, with at most 2 volumes per component and 8 in total. Every vertex of a mesh or collider must be finite and inside the box, so an app cannot draw outside the space it was given; every index must name a vertex. A mesh has at most 65536 vertices and 65536 triangles, with one normal and one color per vertex. A collider has at most 256 triangles, because the compositor tests every collider each frame. Handles are per instance, as for surfaces.
- **Compositor output.** The host checks every surface and volume ID, dismissals included, requires finite coordinates and sizes, rejects duplicate quads, and caps counts per frame. It delivers only for pointers present in that frame's input. A bad frame is dropped and nothing from it is applied.
- **Faults.** An app that traps or makes a rejected host call is terminated and its surfaces are released. Other components keep running.

What is not claimed:

- **This is not isolation from hostile code.** WIT is an interface, not a security boundary. Every component runs on the page's main thread, so a component that loops forever hangs the page. There are no memory limits or execution budgets. The jco glue and the browser are trusted.
- **The compositor is privileged.** It sees all surfaces and all input. It is not a general app.
- **Next steps.** Zero-copy textures is next. Window dragging and panel orientation work on the Quest 3; the drag amplification and the tracking-loss grace period were added after that and have not been tried there yet. The WebGL drawing of turned panels has no automated test; only its geometry does. After those come worker isolation, execution budgets, memory limits and a permissions UI, which are needed before running code that is not built from this repo.

## Verification status

Measured on the dev machine (Windows 11, `wslc`, headless Edge with SwiftShader WebGL2):

| Check | Result |
| --- | --- |
| `cargo test --workspace`: hit testing, nearest hit, pixel mapping, capture outside bounds, cancellation, independent pointers, event order, click rules, collider hits, panel-versus-volume nearest hit, volume holds and plate drags | pass |
| `deno task test`: real components through the host with synthetic input. Covers routing, clicks within and across frames, removal cancel, stale-up suppression, simultaneous pointers, replacement compositor, rogue import, invalid update, teardown, quotas, cross-instance handles, frame validation, volume mesh and collider checks, a click on the cube | pass |
| Build rejects the `rogue` fixture's unauthorized import | pass |
| Browser: all three components instantiate and render, and both compositors render with the same host | pass (screenshots) |
| Launching apps while running, the surface limit, replacing the compositor and the cancel it sends, and placing later panels apart (`deno task test`, `cargo test --workspace`; Linux container) | pass |
| Browser: the side panel adds and closes apps, swaps the compositor both ways, and a real mouse click reaches an app added after the swap (headless Chromium with SwiftShader, Linux container, driven by Playwright) | pass (screenshots) |
| Browser: the cube volume renders, and a real mouse click on it repaints the clicked face (headless Chromium, SwiftShader, by hand with Playwright) | pass |
| Quest 3, volumes | **not tested yet.** |
| Weather: rounding, the cache, refreshing, retrying, the per-app place limit, bad conditions from a source, the WMO mapping and Open-Meteo's units, `weather` granted only to `weather-volume-app`, and each weather app drawing and redrawing when its weather arrives (`deno task test`); the scenery helpers and each app's drawing, bounds, limits, supports and taps (`cargo test --workspace`) | pass |
| Browser: the terrarium, sky window and globe in clear, rain, snow and thunderstorm weather, by day and at night (headless Chromium with SwiftShader, Linux container, by hand with Playwright) | pass (screenshots) |
| Godot desktop: all seven apps start, made-up weather reaches the weather apps through the core ABI, taps change the terrarium and the sky window, and every earlier check still passes (`godot/test.gd`, Godot 4.8, Linux container) | pass |
| Live weather from Open-Meteo, and Quest 3 with the weather apps | **not tested yet.** The container's network does not reach Open-Meteo. |
| Resizing: corner and edge classification, growing about the center, size limits, cancel, pixel mapping on a resized panel, wall snapping at the new size, the corner highlight, volumes growing up from their plate, resting volumes staying on their surface, and the unscaled coordinates a scaled volume's app gets (`cargo test --workspace`); a panel and the cube resized through the real host, then clicked (`deno task test`) | pass |
| Browser: a real mouse hovering a panel's corner lights it, pulling it makes the panel 1.5 times as large about its center, and pulling the cube's plate corner doubles the cube, which still takes a click (headless Chromium with SwiftShader, Linux container, by hand with Playwright) | pass (screenshots) |
| Two hands on a volume: taking hold, scaling by the distance between them, carrying, limits, a resting volume staying on its surface, one hand letting go or being cancelled, and panels not taking a second hand (`cargo test --workspace`); the cube scaled by two pointers through the real host (`deno task test`) | pass |
| Browser: two real touch points on the cube's plate, spread to twice the distance, scale it 2 times without telling the app (headless Chromium with SwiftShader, Linux container, by hand with Playwright) | pass (screenshot) |
| Quest 3, resizing and two-hand scaling | **not tested yet.** |
| Hanging volumes on walls: the guide, hanging facing the room with the plate off the wall, sliding, coming off, staying on while scaled, and what holds each volume up (`cargo test --workspace`); the clock's text staying in its box, leaning and casting a shadow only when resting (`cargo test --workspace`); the host telling an app once per change, and the clock's shadow following it (`deno task test`) | pass |
| Browser: the clock floats upright with no background, and with a floor or a wall injected into the frame, a real mouse drag of its plate sets it down leaning back with its shadow, or hangs it upright on the wall without one (headless Chromium with SwiftShader, Linux container, by hand with Playwright) | pass (screenshots) |
| Frames and plates shown only near a pointer: hidden with no pointer near, shown by a ray on or beside a frame, fading in with distance, not by a ray on the middle of a panel or past what it points at, shown by a hand close by, fully shown while dragged, plates mottled, the corner mark turned to its corner, segment distances (`cargo test --workspace`); hover and grab through the real host (`deno task test`) | pass |
| Browser: no frame shows with the mouse away; with it on the top of a panel's frame the outline shows round that panel only; on a corner the yellow L shows; near the cube the mottled plate shows (headless Chromium with SwiftShader, Linux container, by hand with Playwright) | pass (screenshots) |
| Quest 3, frames revealed by hands and rays | **not tested yet.** The distances were chosen at a desk, not tuned in the headset. |
| Browser: real mouse clicks reach only the target app (`tests/browser/click.ts`) | pass |
| Mobile compositor: tiles, opening, touches inside an app, the bottom-edge gestures, the switcher, paging, closing apps, volumes and a cancel for a finger the app loses (`cargo test --workspace`); opening an app and tapping it, and closing an app from the switcher, through the real host and apps (`deno task test`) | pass |
| Browser, phone: an emulated iPhone 13 starts with the mobile compositor, and real touch events open the counter and count, go to the switcher, close an app by flicking its card, open the cube and turn a face, switch back by swiping along the bottom, and go home (headless Chromium with SwiftShader, Linux container, by hand with Playwright) | pass (screenshots) |
| Real phone | **not tested yet.** iOS Safari and Android Chrome have their own gestures on the screen's bottom edge, which may take a swipe before the page sees it. |
| Quest 3 (Quest Browser, Enter VR) | **works on a real device**, confirmed by the author by hand. The three apps render in the headset and take input. |
| Quest 3, dragging and turned panels | works. Passthrough also works. The drag gains and the tracking-loss grace period are **not tested yet**. |
| Quest 3, snapping to Space Setup walls, floors and tables | **not tested yet.** The conversion from `XRPlane` assumes the plane space's +Y is its normal and its polygon lies in x-z, as the WebXR plane detection spec says; only unit tests cover it. |
| Browser: the desktop still renders and clicks reach apps with the occlusion fade compiled into every content shader (headless Edge, SwiftShader) | pass |
| Quest 3, hands and room fading panels out in passthrough | **not tested yet.** No automated check samples sensed depth. Its sampling (texture layer per eye, no flip, window depth for the synced near and far) follows three.js and is unconfirmed on the device, as is how sharply the depth outlines a hand. |
| Quest 3 details | **not recorded**: which input was tried (controller, hand pinch or both), USB or Wi-Fi, frame rate, and ray alignment. Fill these in the next time the headset is on. |

The automated checks above run without a headset. CI runs the Rust and Deno tests and the build on every push and pull request, but not the browser check in `tests/browser/click.ts`. The Quest 3 result is a manual check, and nothing covers the XR path automatically. The workflow itself has not been run on GitHub yet.
