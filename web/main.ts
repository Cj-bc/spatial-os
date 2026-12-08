/// <reference lib="dom" />
// Page entry: loads the components, picks the compositor named in the URL, and runs the
// desktop backend until the user enters VR. `?compositor=vertical` swaps the compositor.
import * as clock from "./gen/clock/clock.js";
import * as color from "./gen/color/color.js";
import * as compositor from "./gen/compositor/compositor.js";
import * as compositorVertical from "./gen/compositor-vertical/compositor-vertical.js";
import * as counter from "./gen/counter/counter.js";
import * as cube from "./gen/cube/cube.js";
import { startDesktop } from "../host/hardware/desktop.ts";
import { InputQueue } from "../host/hardware/input.ts";
import { Renderer } from "../host/hardware/renderer.ts";
import { runXR, xrSupported } from "../host/hardware/xr.ts";
import { type AppModule, type CompositorModule, Host, type TimedAppModule, type VolumeAppModule } from "../host/runtime/host.ts";

const COMPOSITORS: Record<string, CompositorModule> = {
  "compositor": compositor as unknown as CompositorModule,
  "compositor-vertical": compositorVertical as unknown as CompositorModule,
};
const APPS: [string, AppModule][] = [
  ["counter", counter as unknown as AppModule],
  ["color", color as unknown as AppModule],
];

const status = document.getElementById("status")!;
const log = (msg: string) => (status.textContent = msg);

const name = new URLSearchParams(location.search).get("compositor") === "vertical"
  ? "compositor-vertical"
  : "compositor";
const host = await Host.create(
  name,
  COMPOSITORS[name],
  (component, path) => WebAssembly.compileStreaming(fetch(`gen/${component}/${path}`)),
  { onFault: (who, e) => (console.error(who, e), log(`${who} faulted: ${e}`)) },
);
for (const [app, module] of APPS) await host.launch(app, module);
await host.launch("clock", clock as unknown as TimedAppModule, "timed-app");
await host.launch("cube", cube as unknown as VolumeAppModule, "volume-app");

const canvas = document.querySelector("canvas")!;
const gl = canvas.getContext("webgl2", { xrCompatible: true, antialias: true })!;
const renderer = new Renderer(gl);
const input = new InputQueue();
let stopDesktop = startDesktop(canvas, host, renderer, input);
log(`${name} with ${[...APPS.map(([a]) => a), "clock", "cube"].join(", ")}`);

const enter = document.getElementById("enter-vr") as HTMLButtonElement;
if (await xrSupported()) {
  enter.hidden = false;
  enter.onclick = async () => {
    stopDesktop();
    enter.disabled = true;
    try {
      await runXR(gl, host, renderer, input);
    } catch (e) {
      log(`XR failed: ${e}`);
    }
    enter.disabled = false;
    stopDesktop = startDesktop(canvas, host, renderer, input);
  };
}

// Handle for browser automation and manual poking from devtools.
Object.assign(globalThis, { spatial: { host, input } });
