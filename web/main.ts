/// <reference lib="dom" />
// Page entry: loads the components, picks the compositor named in the URL, and runs the
// desktop backend until the user enters VR. `?compositor=vertical` or `?compositor=mobile`
// picks another compositor at start, and a phone starts with the mobile one; the side
// panel adds and closes apps and swaps it while running.
import * as clock from "./gen/clock/clock.js";
import * as color from "./gen/color/color.js";
import * as compositor from "./gen/compositor/compositor.js";
import * as compositorMobile from "./gen/compositor-mobile/compositor-mobile.js";
import * as compositorVertical from "./gen/compositor-vertical/compositor-vertical.js";
import * as counter from "./gen/counter/counter.js";
import * as cube from "./gen/cube/cube.js";
import * as globe from "./gen/globe/globe.js";
import * as skyWindow from "./gen/sky-window/sky-window.js";
import * as terrarium from "./gen/terrarium/terrarium.js";
import { startDesktop } from "../host/hardware/desktop.ts";
import { InputQueue } from "../host/hardware/input.ts";
import { Renderer } from "../host/hardware/renderer.ts";
import { runXR, xrSupported } from "../host/hardware/xr.ts";
import {
  type AppModule,
  type CompositorModule,
  Host,
  type TimedVolumeAppModule,
  type VolumeAppModule,
  type WeatherVolumeAppModule,
} from "../host/runtime/host.ts";
import {
  type Condition,
  CONDITIONS,
  type Coordinates,
  fetchOpenMeteo,
  sampleSource,
  WeatherService,
  type WeatherSource,
} from "../host/runtime/weather.ts";
import { cachedCoreLoader } from "./cores.ts";
import { type CatalogApp, launchFrom, startLauncher } from "./launcher.ts";

const COMPOSITORS: Record<string, CompositorModule> = {
  "compositor": compositor as unknown as CompositorModule,
  "compositor-vertical": compositorVertical as unknown as CompositorModule,
  "compositor-mobile": compositorMobile as unknown as CompositorModule,
};
/** The apps the page can start, each with the world it is built for. All start with the page. */
const APPS: Record<string, CatalogApp> = {
  "counter": { world: "app", module: counter as unknown as AppModule },
  "color": { world: "app", module: color as unknown as AppModule },
  "clock": { world: "timed-volume-app", module: clock as unknown as TimedVolumeAppModule },
  "cube": { world: "volume-app", module: cube as unknown as VolumeAppModule },
  "terrarium": { world: "weather-volume-app", module: terrarium as unknown as WeatherVolumeAppModule },
  "sky-window": { world: "weather-volume-app", module: skyWindow as unknown as WeatherVolumeAppModule },
  "globe": { world: "weather-volume-app", module: globe as unknown as WeatherVolumeAppModule },
};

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
const params = new URLSearchParams(location.search);
const asked = params.get("compositor");
const name = asked === null
  ? defaultCompositor
  : `compositor-${asked}` in COMPOSITORS
  ? `compositor-${asked}`
  : "compositor";
const loadCore = cachedCoreLoader("gen");

/**
 * Where the weather apps get the weather. `?weather=rain` (or any condition) shows made-up
 * weather of that kind everywhere and asks no one; `?location=35.68,139.69` says where
 * the user is instead of asking the browser. Otherwise the browser is asked for the
 * location once, and Open-Meteo for the weather at rounded places.
 */
function weatherSource(params: URLSearchParams): WeatherSource {
  const [lat, lon] = (params.get("location") ?? "").split(",").map(Number);
  let here: Coordinates | undefined = Number.isFinite(lat) && Number.isFinite(lon) && params.has("location")
    ? { latitude: lat, longitude: lon }
    : undefined;
  const demo = params.get("weather");
  if (demo !== null && (CONDITIONS as readonly string[]).includes(demo)) {
    return sampleSource(demo as Condition, here ?? { latitude: 35.68, longitude: 139.69 });
  }
  if (!here && "geolocation" in navigator) {
    navigator.geolocation.getCurrentPosition(
      (p) => here = { latitude: p.coords.latitude, longitude: p.coords.longitude },
      (e) => console.warn("no location for the weather apps:", e.message),
      { enableHighAccuracy: false, maximumAge: 30 * 60 * 1000, timeout: 60_000 },
    );
  }
  return { here: () => here, fetch: (place) => fetchOpenMeteo(place) };
}

const host = await Host.create(
  name,
  COMPOSITORS[name],
  loadCore,
  {
    onFault: (who, e) => (console.error(who, e), log(`${who} faulted: ${e}`)),
    onChange: () => redrawLauncher(),
  },
  undefined,
  new WeatherService(weatherSource(params)),
);
for (const [app, entry] of Object.entries(APPS)) await launchFrom(host, app, entry);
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
