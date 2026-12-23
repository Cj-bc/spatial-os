# Spatial OS on Godot

Tested with Godot 4.8 on Windows x86-64. Use the standard editor and a PC OpenXR runtime. Windows and Quest run the Wasm files in the same [Wasmi GDExtension](../native/src/lib.rs), declared in `spatial_runtime.gdextension`. No PC or network connection is needed at runtime.

## Web preview

The native Quest host gets its hand mesh from the OpenXR runtime. WebXR exposes joints, so the Web export bundles Meta's [generic-hand models](https://developers.meta.com/vr/documentation/web/webxr-hands/) from `@webxr-input-profiles/assets` 1.0.20 and includes the package license as `webxr-hands-license.txt`. Both hosts use `hand.gdshader`.

Open the HTTPS `/godot/` preview in Quest Browser. Choose **Enter VR** for a virtual background or **Enter AR** for passthrough. Each button appears only if the browser reports support for that session. Allow the browser's XR permission request. Aim with either controller or a tracked hand and use the trigger or pinch to select, drag or resize. Hand input requires browser support for tracked hand rays. Exit via the headset's browser controls to return to the flat view. The status beside the entry buttons reports the last WebXR wall and level surface counts. Enter AR requires both plane and mesh detection. For comparison, AR (planes only) uses the TypeScript host’s local reference space and optional hand tracking, plane detection and depth sensing, without requesting mesh detection. Peak counts show the largest raw plane and mesh sets seen during the session, even if the last frame is empty. The status shows which features the browser enabled, with the mesh count in parentheses. A question mark means the browser did not report that value. Snapping uses planes. Mesh counts help diagnose a room that supplies meshes alone.

For desktop mouse input, download and extract the `godot-web` artifact from GitHub Actions. From the directory containing `index.html`, run `python -m http.server 8000 --bind 127.0.0.1` and open <http://127.0.0.1:8000/> in a WebGL 2 browser. This build uses the browser's WebAssembly runtime.

To reproduce the export locally, install Godot 4.8 with its matching Web export templates and PowerShell 7. Run `deno task build` in the development container to compile the guests, then run the following from the repository root on the host.

```powershell
./godot/export-web.ps1
node tests/browser/godot-web.mjs
```

Pass `-Editor <path>` to select the Godot executable. The smoke test uses `google-chrome` or the executable in `CHROME_BIN`. Serve the resulting `build/godot-web/` directory as above.

## Standalone Quest 3

Use PowerShell 7 on Windows, the repository's spatial-os-dev image, Godot 4.8 with Android export tools configured (JDK 17, Android SDK 36, build tools 36.1.0, debug keystore), and an Android NDK (tested with r27c). Close the editor. From the repository root run the following with ANDROID_NDK_HOME set, or pass `-Ndk <path>`.

```powershell
./godot/quest.ps1
```

This builds the Rust guests and the ARM64 static library in the container, links it with NDK Clang, installs [OpenXR Vendors 5.2.1](https://github.com/GodotVR/godot_openxr_vendors/releases/tag/5.2.1-stable), and exports a signed debug APK. It uses the installed Android source template if available, otherwise downloads the official 4.8 template archive (1.35 GB). Use this script again after desktop setup, which refreshes the extension descriptor. The generated Gradle project and binaries are ignored by git.

To build and install in one step, connect one Quest over USB, authorize USB debugging and run `./godot/quest.ps1 -Install` with `adb` on PATH. This updates the app in place and checks the installed package.

For manual installation, verify the target with `adb devices`. Substitute its serial below. Use `install -r` only to update your existing debug build.

```powershell
adb -s <serial> install build/spatial-os.apk
adb -s <serial> shell am start -a android.intent.action.MAIN -c com.oculus.intent.category.VR -n jp.cjbc.spatialos/com.godot.game.GodotAppLauncher
adb -s <serial> logcat -d -s godot
```

Look for four app-ready lines, `OpenXR=true, apps=4` and `workspace placed`. Disconnect USB and use either Touch controllers or tracked hands. A or X recenters the workspace without restarting guests. The action map binds Touch. On Quest the OpenXR Vendors hand aim extension supplies a separate pose and index pinch for each hand. Both feed the same XR Tools pointer behavior.

On Quest, the room appears behind the workspace automatically when the Meta passthrough layer starts. Look for `Spatial OS: passthrough visible=true` in the log. The headset compositor supplies the background. Guests receive no camera frames. If the layer is unavailable or interrupted the VR sky remains visible until it starts again.

## Real-world depth occlusion

On standalone Quest, allow the spatial data permission (`com.oculus.permission.USE_SCENE`) when prompted. The shaders sample Meta Environment Depth using the depth sensor's projection for each eye. Look for `Spatial OS: environment depth=true`. Denying access keeps passthrough available.

In Quest Browser, choose **Enter AR**. The Web export requests optional GPU depth sensing and binds the current frame's stereo texture directly to the materials. VR and desktop modes do not request depth.

Both paths use `occlusion.gdshaderinc` to soften silhouettes. The shader averages 14 visibility tests across an 18-pixel radius, allows 2 cm plus 3% of measured distance for noise, and fades over 6 cm plus 6% of virtual distance. The fade has six intermediate levels. Godot Mobile's two-bit alpha channel uses a fixed 4×4 dither pattern to approximate these levels. Missing samples count as visible. Occlusion only changes rendering, so a ray may still select an obscured panel.

On device, move a real object between your eyes and a panel. Check each eye separately, move the object behind the panel, then repeat after sleep and resume. The CI browser check uses synthetic near and far layers, swaps them between the eyes, then drops the depth feed and samples the resulting panel pixels.

After PC setup, verify the six intermediate levels on a GPU with `godot_console --xr-mode off --path godot --rendering-method mobile --resolution 800x600 --script "$PWD/tests/godot/mobile_occlusion.gd"` from the repository root in PowerShell.

With headset hand tracking enabled, set the controllers down and hold your hands in view. Aim the ray and pinch thumb to index finger for a click. Keep pinching to drag. The frame or plate appears as the ray approaches and turns gold during a drag. Tracking loss cancels a press. Release the pinch before selecting again. Pick the controllers back up to return to trigger input.

## Run on PC

From the repository root in PowerShell, build the development image as described in the [root README](../README.md) if needed. Setup also builds the native extension for Windows, so it needs Rust with the MSVC toolchain on the PC. Close the editor first, because Windows keeps a loaded extension locked.

```powershell
wslc run --rm -v "${PWD}:/work" -v spatial-os-cargo:/usr/local/cargo/registry spatial-os-dev sh -ec "cargo build --locked --release --target wasm32-unknown-unknown -p counter -p color -p clock -p cube -p compositor -p compositor-mobile && cargo build --locked --release --target wasm32-unknown-unknown -p compositor --features vertical --target-dir target/vertical && cp target/vertical/wasm32-unknown-unknown/release/compositor.wasm target/wasm32-unknown-unknown/release/compositor_vertical.wasm"
./godot/setup.ps1
godot_console --headless --xr-mode off --path godot --import
godot_console --path godot
```

Setup verifies the archive hash, installs [Godot XR Tools 4.5.2](https://github.com/GodotVR/godot-xr-tools/tree/4.5.2) with its OpenXR action map, builds the extension into `bin/windows/` and copies the four compiled guests and the three compositors (`compositor`, `compositor-vertical` and `compositor-mobile`). It also removes the Godot Wasm addon that earlier setups installed. Rebuild and rerun setup after editing guests or `native/`. The generated addons, binaries, action map and apps are overwritten on setup. Keep local changes outside those paths.

Aim either controller and press the trigger over **+**, a color button or a cube face. Drag a straight edge of a panel frame or the middle of a plate to move it. Grab an L-shaped corner with a pinch or trigger and move outward or inward to resize around the panel or plate center. The clock follows the current system time and local offset. To run without a headset, use `godot_console --path godot --xr-mode off` and the left mouse button.

## Verification

```powershell
godot_console --headless --xr-mode off --path godot --script res://test.gd
```

Expect fourteen true results and exit code 0. The scene launches the bundled apps through the GDScript host (`host.gd`), as the TypeScript host does. The test sends mouse events through the viewport, the simulated controller and the XR Tools pointer. It checks pointer alignment near both outer edges, panel pixel changes, cube mesh replacement, handle motion, resizing from all four corners and clicks on a scaled cube. It simulates passthrough startup, interruption, recovery and shutdown. It also checks that the clock mesh ticks, separates the translucent glow and reacts to support changes. A simulated XR tracker checks wall boundaries and the top face of a 3D table with depth disabled. Synthetic table and wall polygons exercise snap previews, placement, sliding, detachment and volume support changes.

Headless tests do not check the GPU output or headset tracking. On hardware, check that the workspace appears at eye height, both controller rays hit the displayed targets, dragging releases cleanly and a second click restores a lit face. The clock has no collider. Drag it by its plate.

The input test uses a synthetic XRControllerTracker to exercise press, tracking loss, reacquisition, click, hover, plate dragging, system gesture cancellation and switching to Touch while hand aim is still valid, controller aim movement and switching back to hands when Touch unbinds. On Quest, look for `active pointer left_hand` or `right_hand` followed by `controller aim moved` after turning the controller by about 10 degrees.

```powershell
godot_console --headless --xr-mode off --path godot --script res://test_input.gd
```

The host test drives the registry, the per-world imports and the app lifecycle without a scene. It needs the two misbehaving fixtures from `tests/fixtures` in `godot/test_apps/`. The PC can build them with its own Rust once the `wasm32-unknown-unknown` target is added:

```powershell
foreach ($f in 'rogue', 'liar') {
    cargo build --locked --release --target wasm32-unknown-unknown -p fixtures --features $f --target-dir build/fixtures-target
    New-Item -Type Directory -Force godot/test_apps | Out-Null
    Copy-Item build/fixtures-target/wasm32-unknown-unknown/release/fixtures.wasm godot/test_apps/$f.wasm
}
godot_console --headless --xr-mode off --path godot --script res://test_host.gd
```

It ports the tests of `tests/host.test.ts` for the registry, worlds, clock, faults, lifecycle, compositor output checks and the clicks, drags, resizing, wall snapping and compositor replacement that go through `frame()`, and reports how many ran and how many failed. The phone compositor's tests come with its support.

## Host boundary

Cargo emits core Wasm before the web build wraps it as a Component Model binary. Wasmi and the browser load core modules. This host binds the specific wit-bindgen 0.64 ABI for [system.wit](../wit/system.wit) directly, including the flattened pointer events and guest memory buffers. WASI extensions are disabled. Recheck these bindings after any WIT or generator change.

`host.gd` follows `host/runtime/host.ts`. Each app is launched for a world (`app`, `timed-app`, `volume-app` or `timed-volume-app`). The runtime links only that world's interfaces, so a module that imports anything else fails to instantiate, and the world's required exports are checked at launch. `guest.gd` gives each instance its own resource handles. `registry.gd` enforces the same sizes, quotas, mesh checks and ownership as `host/surfaces/registry.ts`. A refused import call traps the guest. A trap stops that app alone at the start of the next frame and releases what it owns. Apps start and stop only at the start of a frame, and timed apps tick when the wall-clock second changes. The host has no execution budget.

The scene shows one view per surface and volume in the registry. XR Tools still handles ray picking and pointer capture, and the views keep a fixed layout. `compositor.gd` passes `frame()` its arguments and reads its result through the canonical ABI in guest memory, and checks the result as `validateFrame` does, but the scene does not use it yet. App management and compositor swapping are still TypeScript host features.

On standalone Quest (OpenXR) and in Godot WebXR (AR or VR), complete Space Setup and grant spatial data access. Include the desk in the room setup. Native Quest uses Meta Scene API anchors for walls, tables and floors, independently of Environment Depth. Drag a panel near a wall or a volume near a desk, floor or wall. Release when the guide appears (within 15 cm) to place it with 1 cm clearance. Drag along the surface to slide, or pull beyond 3 cm to detach. Release outside the 15 cm range to keep it floating. Items move freely on desktop and when no room surfaces are available. To verify on Quest, try sliding the clock across the desk, pulling it free, then mounting it on a wall. Check that the clock changes appearance with each placement and that a panel only snaps to the wall.
