# Spatial OS on Godot

Tested with Godot 4.8 on Windows x86-64. Use the standard editor and a PC OpenXR runtime. The [Godot Wasm](https://github.com/ashtonmeuser/godot-wasm/releases/tag/v0.5.0-godot-4) Wasmtime archive supplies desktop libraries only. A Quest connected to a PC would use the PC runtime. Standalone Android needs an Android build of the extension and separate device testing.

## Run

From the repository root in PowerShell, build the development image as described in the [root README](../README.md) if needed. Close the editor before refreshing the native extension.

```powershell
wslc run --rm -v "${PWD}:/work" -v spatial-os-cargo:/usr/local/cargo/registry spatial-os-dev cargo build --locked --release --target wasm32-unknown-unknown -p counter -p color -p clock -p cube
./godot/setup.ps1
godot_console --headless --xr-mode off --path godot --import
godot_console --path godot
```

Setup verifies both archive hashes, installs [Godot XR Tools 4.5.2](https://github.com/GodotVR/godot-xr-tools/tree/4.5.2) with its OpenXR action map and Godot Wasm, and copies the four compiled guests. Rebuild and rerun setup after editing guests. The generated addons, action map and apps are overwritten on setup. Keep local changes outside those paths.

Aim either controller and press the trigger over **+**, a color button or a cube face. Hold the blue bar above an object and move the pointer to reposition it. The clock follows the current system time and local offset. To run without a headset, use `godot_console --path godot --xr-mode off` and the left mouse button.

## Verification

```powershell
godot_console --headless --xr-mode off --path godot --script res://test.gd
```

Expect five true results and exit code 0. The test sends mouse events through the viewport, the simulated controller and the XR Tools pointer. It checks guest pixel changes, cube mesh replacement and handle motion. Headless tests do not check the GPU output or headset tracking. On hardware, check that the workspace appears at eye height, both controller rays hit the displayed targets, dragging releases cleanly and a second click restores a lit face.

## Host boundary

Cargo emits core Wasm before the web build wraps it as a Component Model binary. Godot Wasm supports core modules. This host binds the specific wit-bindgen 0.64 ABI for [system.wit](../wit/system.wit) directly, including the flattened pointer events and guest memory buffers. Each bundled guest owns one window or volume and has its own Wasmtime instance. Only the clock gets time imports. WASI extensions are disabled. Recheck these bindings after any WIT or generator change.

Only run the trusted bundled guests. The adapter assumes valid guest lengths, indices and resource handles. It has no execution budget or general component loader. The native scene places the four apps and XR Tools handles ray picking and pointer capture. It does not run the Wasm compositor. App management, compositor swapping, hand tracking, passthrough, room snapping and depth occlusion remain web-host features.
