/// <reference lib="dom" />
// Page entry: loads the components, picks the compositor named in the URL, and runs the
// desktop backend until the user enters VR. `?compositor=vertical` picks the other
// compositor at start; the side panel adds and closes apps and swaps it while running.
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
import {
  type AppModule,
  type CompositorModule,
  Host,
  type TimedAppModule,
  type VolumeAppModule,
} from "../host/runtime/host.ts";
import { cachedCoreLoader } from "./cores.ts";
import { type CatalogApp, launchFrom, startLauncher } from "./launcher.ts";

const COMPOSITORS: Record<string, CompositorModule> = {
  "compositor": compositor as unknown as CompositorModule,
  "compositor-vertical": compositorVertical as unknown as CompositorModule,
};
/** The apps the page can start, each with the world it is built for. All start with the page. */
const APPS: Record<string, CatalogApp> = {
  "counter": { world: "app", module: counter as unknown as AppModule },
  "color": { world: "app", module: color as unknown as AppModule },
  "clock": { world: "timed-app", module: clock as unknown as TimedAppModule },
  "cube": { world: "volume-app", module: cube as unknown as VolumeAppModule },
};

const status = document.getElementById("status")!;
const log = (msg: string) => (status.textContent = msg);

const name = new URLSearchParams(location.search).get("compositor") === "vertical"
  ? "compositor-vertical"
  : "compositor";
const loadCore = cachedCoreLoader("gen");
const host = await Host.create(
  name,
  COMPOSITORS[name],
  loadCore,
  {
    onFault: (who, e) => (console.error(who, e), log(`${who} faulted: ${e}`)),
    onChange: () => redrawLauncher(),
  },
);
for (const [app, entry] of Object.entries(APPS)) await launchFrom(host, app, entry);
const redrawLauncher = startLauncher(host, { apps: APPS, compositors: COMPOSITORS }, {
  compositor: document.getElementById("compositor") as HTMLSelectElement,
  apps: document.getElementById("apps") as HTMLUListElement,
  catalog: document.getElementById("catalog") as HTMLSelectElement,
  add: document.getElementById("add") as HTMLButtonElement,
}, log);

const canvas = document.querySelector("canvas")!;
const gl = canvas.getContext("webgl2", { xrCompatible: true, antialias: true })!;
const renderer = new Renderer(gl);
const input = new InputQueue();
let stopDesktop = startDesktop(canvas, host, renderer, input);
log("ready");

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
Object.assign(globalThis, { spatial: { host, input, renderer } });
