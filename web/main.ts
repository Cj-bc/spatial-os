/// <reference lib="dom" />
// Page entry: loads the components, picks the compositor named in the URL, and runs the
// desktop backend until the user enters VR. `?compositor=vertical` or `?compositor=mobile`
// picks another compositor at start, and a phone starts with the mobile one; the side
// panel adds and closes apps and swaps it while running. `?apps=todo-board,cube` starts
// those apps instead of the usual set.
import * as clock from "./gen/clock/clock.js";
import * as color from "./gen/color/color.js";
import * as compositor from "./gen/compositor/compositor.js";
import * as compositorMobile from "./gen/compositor-mobile/compositor-mobile.js";
import * as compositorVertical from "./gen/compositor-vertical/compositor-vertical.js";
import * as counter from "./gen/counter/counter.js";
import * as cube from "./gen/cube/cube.js";
import * as todoBoard from "./gen/todo-board/todo-board.js";
import * as todoOrbit from "./gen/todo-orbit/todo-orbit.js";
import { startDesktop } from "../host/hardware/desktop.ts";
import { InputQueue } from "../host/hardware/input.ts";
import { Renderer } from "../host/hardware/renderer.ts";
import { runXR, xrSupported } from "../host/hardware/xr.ts";
import { systemClock } from "../host/runtime/clock.ts";
import { MemoryStorage, type StorageBackend, WebStorageBackend } from "../host/runtime/storage.ts";
import {
  type AppModule,
  type CompositorModule,
  Host,
  type StoredTimedVolumeAppModule,
  type TimedVolumeAppModule,
  type VolumeAppModule,
} from "../host/runtime/host.ts";
import { cachedCoreLoader } from "./cores.ts";
import { type CatalogApp, launchFrom, startLauncher } from "./launcher.ts";

const COMPOSITORS: Record<string, CompositorModule> = {
  "compositor": compositor as unknown as CompositorModule,
  "compositor-vertical": compositorVertical as unknown as CompositorModule,
  "compositor-mobile": compositorMobile as unknown as CompositorModule,
};
/**
 * The apps the page can start, each with the world it is built for. All but the todo apps
 * start with the page; those take a lot of room, so they are added from the side panel or
 * named in `?apps=`.
 */
const APPS: Record<string, CatalogApp> = {
  "counter": { world: "app", module: counter as unknown as AppModule },
  "color": { world: "app", module: color as unknown as AppModule },
  "clock": { world: "timed-volume-app", module: clock as unknown as TimedVolumeAppModule },
  "cube": { world: "volume-app", module: cube as unknown as VolumeAppModule },
  "todo-board": { world: "stored-timed-volume-app", module: todoBoard as unknown as StoredTimedVolumeAppModule },
  "todo-orbit": { world: "stored-timed-volume-app", module: todoOrbit as unknown as StoredTimedVolumeAppModule },
};

/** Apps' saved data goes to the browser's localStorage, or stays in memory where that is off. */
function appStorage(): StorageBackend {
  try {
    return new WebStorageBackend(localStorage);
  } catch {
    return new MemoryStorage();
  }
}

const status = document.getElementById("status")!;
let calm: ReturnType<typeof setTimeout> | undefined;
/** Shows a message in the status line. "ready" stays in the text, for scripts that wait on it,
 * but is not shown: only messages worth reading take up the screen. A message given a
 * lifetime in milliseconds goes back to "ready" after it. */
const log = (msg: string, lifetime?: number) => {
  clearTimeout(calm);
  status.textContent = msg;
  status.hidden = msg === "ready";
  if (lifetime !== undefined) calm = setTimeout(() => log("ready"), lifetime);
};

/** A touch screen too small for floating panels. */
const phone = matchMedia("(pointer: coarse)").matches && Math.min(screen.width, screen.height) < 600;
const defaultCompositor = phone ? "compositor-mobile" : "compositor";
const asked = new URLSearchParams(location.search).get("compositor");
const name = asked === null
  ? defaultCompositor
  : `compositor-${asked}` in COMPOSITORS
  ? `compositor-${asked}`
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
  systemClock,
  appStorage(),
);
const STARTED_BY_DEFAULT = ["counter", "color", "clock", "cube"];
const named = new URLSearchParams(location.search).get("apps");
const starting = named === null ? STARTED_BY_DEFAULT : named.split(",").filter((app) => app in APPS);
for (const app of starting) await launchFrom(host, app, APPS[app]);
const redrawLauncher = startLauncher(host, { apps: APPS, compositors: COMPOSITORS, defaultCompositor }, {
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
// The panel would cover a phone's screen, so there it starts folded away.
(document.getElementById("panel") as HTMLDetailsElement).open = !phone;
log("ready");

// Some browsers, such as Chrome on Android phones, say they support XR and then refuse to
// start a session. Once one has refused this way, the button goes away for good in this
// browser version; a refusal for another reason, such as the user saying no, keeps it.
const XR_REFUSED = `spatial-os:xr-refused:${navigator.userAgent}`;
const stored = (write?: string) => {
  try {
    if (write) localStorage.setItem(XR_REFUSED, write);
    return localStorage.getItem(XR_REFUSED);
  } catch {
    return null; // Storage can be off; then the button is only hidden until the page reloads.
  }
};
const enter = document.getElementById("enter-vr") as HTMLButtonElement;
if (stored() === null && await xrSupported()) {
  enter.hidden = false;
  enter.onclick = async () => {
    stopDesktop();
    enter.disabled = true;
    try {
      await runXR(gl, host, renderer, input);
    } catch (e) {
      if (e instanceof DOMException && e.name === "NotSupportedError") {
        console.warn("XR is not available here", e);
        enter.hidden = true;
        stored("1");
        log("VR is not available on this device", 4000);
      } else {
        log(`XR failed: ${e}`);
      }
    }
    enter.disabled = false;
    stopDesktop = startDesktop(canvas, host, renderer, input);
  };
}

// Handle for browser automation and manual poking from devtools.
Object.assign(globalThis, { spatial: { host, input, renderer } });
