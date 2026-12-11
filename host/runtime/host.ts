// Trusted host runtime. Instantiates components with explicit per-instance imports,
// runs one compositor call per frame, validates what comes back, and delivers events
// to the owning app. It holds no placement or hit-testing policy.
import { bindClock, currentSecond, type HostClock, systemClock } from "./clock.ts";
import {
  bindSurfaces,
  bindVolumes,
  type OwnerId,
  type Surface,
  SURFACE_LIMITS,
  SurfaceRegistry,
  type Volume,
  VOLUME_LIMITS,
} from "../surfaces/registry.ts";
import type {
  Cursor,
  Decoration,
  FrameContext,
  FrameResult,
  Plane,
  PointerEvent,
  Quad,
  Quat,
  Screen,
  SpatialEvent,
  SurfaceInfo,
  VolumeInfo,
  VolumePlacement,
  VolumePointerEvent,
} from "./types.ts";

const MAX_POINTERS = 32;

export const FRAME_LIMITS = {
  maxEventsPerFrame: 256,
  maxPointers: MAX_POINTERS,
  maxQuadExtent: 100,
  /** Room surfaces passed to the compositor per frame. A Space Setup room has far fewer. */
  maxPlanes: 64,
  /**
   * A four-strip frame around every surface the registry can hold, a four-strip snap guide
   * and a two-strip resize corner per pointer, and a plate under every volume.
   */
  maxDecorations: 4 * SURFACE_LIMITS.maxSurfaces + (4 + 2) * MAX_POINTERS + VOLUME_LIMITS.maxVolumes,
} as const;

/** What the host passes to an app that opens files. */
export const OPEN_LIMITS = {
  /** Bytes in one file. */
  maxBytes: 64 * 1024 * 1024,
  /** Characters kept of a file's name. */
  maxName: 255,
  /** Extensions an app may say it opens, and characters in each. */
  maxExtensions: 32,
  maxExtension: 16,
} as const;

/** A file the host would not pass on, or one the app could not open. `message` is for the user. */
export class OpenError extends Error {
  override name = "OpenError";
}

export type CoreLoader = (component: string, path: string) => Promise<WebAssembly.Module>;

/** The shape jco's `instantiation: "async"` output exports. */
export interface ComponentModule<Imports, Exports> {
  instantiate(
    getCoreModule: (path: string) => Promise<WebAssembly.Module>,
    imports: Imports,
  ): Promise<Exports & { _util: { stop(): void } }>;
}

export interface AppExports {
  application: { init(): void; onPointer(event: PointerEvent): void };
  /** Only apps of the `volume-app` world have it. */
  volumeApplication?: { onVolumePointer(event: VolumePointerEvent): void };
}
export interface CompositorExports {
  compositor: {
    frame(
      surfaces: SurfaceInfo[],
      volumes: VolumeInfo[],
      events: SpatialEvent[],
      planes: Plane[],
      context: FrameContext,
    ): FrameResult;
  };
}

export interface TimedAppExports extends AppExports {
  ticker: { tick(): void };
}
export interface VolumeAppExports extends AppExports {
  volumeApplication: { onVolumePointer(event: VolumePointerEvent): void };
}
export interface OpenerExports extends VolumeAppExports {
  opener: {
    accepts(): string[];
    /** Throws the app's message as a string when the file cannot be opened. */
    open(name: string, contents: Uint8Array): void;
  };
}
type CompositorInstance = { name: string; exports: CompositorExports & { _util: { stop(): void } } };

type SurfacesImport = { "spatial:system/surfaces": ReturnType<typeof bindSurfaces> };
type TimedAppImports = SurfacesImport & { "spatial:system/clock": ReturnType<typeof bindClock> };
type VolumeAppImports = SurfacesImport & { "spatial:system/volumes": ReturnType<typeof bindVolumes> };
export type AppModule = ComponentModule<SurfacesImport, AppExports>;
/** A `timed-app` component: an app that also gets the wall clock and is ticked each second. */
export type TimedAppModule = ComponentModule<TimedAppImports, TimedAppExports>;
/** A `volume-app` component: an app that also shows 3D volumes. */
export type VolumeAppModule = ComponentModule<VolumeAppImports, VolumeAppExports>;
/** A `volume-opener-app` component: a volume app that also opens files the user hands it. */
export type VolumeOpenerAppModule = ComponentModule<VolumeAppImports, OpenerExports>;
// The compositor world imports nothing, so it gets an empty import object.
export type CompositorModule = ComponentModule<Record<never, never>, CompositorExports>;

/** The worlds an app can be built for. Each has its own import allowlist in scripts/build.ts. */
export type AppWorld = "app" | "timed-app" | "volume-app" | "volume-opener-app";

export interface App {
  readonly name: string;
  readonly owner: OwnerId;
  readonly exports: AppExports & { _util: { stop(): void } };
  /** Present only for `timed-app` components. */
  readonly ticker?: TimedAppExports["ticker"];
  /** Present only for `volume-opener-app` components. */
  readonly opener?: OpenerExports["opener"];
  /** The extensions the app opens, lower case and without the dot. Empty if it opens none. */
  readonly accepts: readonly string[];
}

/** `name` without any folder, cut to the length the host passes on. */
function baseName(name: string): string {
  return [...(name.split(/[\\/]/).pop() ?? "")].slice(0, OPEN_LIMITS.maxName).join("");
}

/** The lower-case extension of `name`, without the dot, or "" if it has none. */
export function extensionOf(name: string): string {
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
}

/** A frame the backend can draw. Every ID in it refers to a live surface. */
export interface Frame {
  quads: { surface: Surface; quad: Quad }[];
  volumes: { volume: Volume; placement: VolumePlacement }[];
  cursors: Cursor[];
  focus?: Surface | Volume;
  decorations: Decoration[];
}

const EMPTY_FRAME: Frame = { quads: [], volumes: [], cursors: [], decorations: [] };

export class FrameError extends Error {
  override name = "FrameError";
}

const finite = (...n: number[]) => n.every(Number.isFinite);
const finiteVec = (v: { x: number; y: number; z: number }) => finite(v.x, v.y, v.z);
/** A finite quaternion that is a rotation, not a scale. */
const unitQuat = (q: Quat) => finite(q.x, q.y, q.z, q.w) && Math.abs(Math.hypot(q.x, q.y, q.z, q.w) - 1) <= 0.01;

/** Checks compositor output against the registry and this frame's input. Throws FrameError. */
export function validateFrame(result: FrameResult, registry: SurfaceRegistry, events: SpatialEvent[]) {
  const pointers = new Set(events.map((e) => e.pointerId));
  if (result.quads.length > SURFACE_LIMITS.maxSurfaces) throw new FrameError("too many quads");
  if (result.deliveries.length > 2 * events.length) throw new FrameError("too many deliveries");
  if (result.cursors.length > FRAME_LIMITS.maxPointers) throw new FrameError("too many cursors");
  if (result.decorations.length > FRAME_LIMITS.maxDecorations) throw new FrameError("too many decorations");
  if (result.volumes.length > VOLUME_LIMITS.maxVolumes) throw new FrameError("too many volumes");
  if (result.volumeDeliveries.length > 2 * events.length) throw new FrameError("too many volume deliveries");
  if (result.dismissals.length > SURFACE_LIMITS.maxSurfaces + VOLUME_LIMITS.maxVolumes) {
    throw new FrameError("too many dismissals");
  }

  const seen = new Set<number>();
  const quads = result.quads.map((quad) => {
    const surface = registry.get(quad.surfaceId as Surface["id"]);
    if (!surface) throw new FrameError(`quad for unknown surface ${quad.surfaceId}`);
    if (seen.has(quad.surfaceId)) throw new FrameError(`surface ${quad.surfaceId} drawn twice`);
    seen.add(quad.surfaceId);
    const max = FRAME_LIMITS.maxQuadExtent;
    if (!finiteVec(quad.center) || !finite(quad.width, quad.height)) throw new FrameError("non-finite quad");
    if (!unitQuat(quad.orientation)) throw new FrameError("quad orientation is not a unit quaternion");
    if (!(quad.width > 0 && quad.height > 0 && quad.width <= max && quad.height <= max)) {
      throw new FrameError("quad size out of range");
    }
    return { surface, quad };
  });

  const deliveries = result.deliveries.map((d) => {
    const surface = registry.get(d.surfaceId as Surface["id"]);
    if (!surface) throw new FrameError(`delivery to unknown surface ${d.surfaceId}`);
    if (!pointers.has(d.event.pointerId)) {
      throw new FrameError(`delivery for pointer ${d.event.pointerId} not in input`);
    }
    if (!finite(d.event.x, d.event.y)) throw new FrameError("non-finite delivery coordinates");
    return { owner: surface.owner, event: d.event };
  });

  const placed = new Set<number>();
  const volumes = result.volumes.map((placement) => {
    const volume = registry.getVolume(placement.volumeId as Volume["id"]);
    if (!volume) throw new FrameError(`placement for unknown volume ${placement.volumeId}`);
    if (placed.has(placement.volumeId)) throw new FrameError(`volume ${placement.volumeId} drawn twice`);
    placed.add(placement.volumeId);
    if (!finiteVec(placement.center)) throw new FrameError("non-finite volume placement");
    if (!unitQuat(placement.orientation)) throw new FrameError("volume orientation is not a unit quaternion");
    const { x, y, z } = volume.size;
    const longest = Math.max(x, y, z) * placement.scale;
    if (!(placement.scale > 0 && longest <= VOLUME_LIMITS.maxPlacedSize)) {
      throw new FrameError("volume scale out of range");
    }
    return { volume, placement };
  });

  const volumeDeliveries = result.volumeDeliveries.map((d) => {
    const volume = registry.getVolume(d.volumeId as Volume["id"]);
    if (!volume) throw new FrameError(`delivery to unknown volume ${d.volumeId}`);
    if (!pointers.has(d.event.pointerId)) {
      throw new FrameError(`delivery for pointer ${d.event.pointerId} not in input`);
    }
    const { ray, point } = d.event;
    if (!finiteVec(ray.origin) || !finiteVec(ray.direction) || (point && !finiteVec(point))) {
      throw new FrameError("non-finite volume delivery");
    }
    return { owner: volume.owner, event: d.event };
  });

  for (const d of result.decorations) {
    const max = FRAME_LIMITS.maxQuadExtent;
    if (!finiteVec(d.center) || !finite(d.width, d.height)) throw new FrameError("non-finite decoration");
    if (!unitQuat(d.orientation)) throw new FrameError("decoration orientation is not a unit quaternion");
    if (!(d.width > 0 && d.height > 0 && d.width <= max && d.height <= max)) {
      throw new FrameError("decoration size out of range");
    }
  }

  for (const c of result.cursors) {
    if (!finiteVec(c.end) || !finiteVec(c.ray.origin) || !finiteVec(c.ray.direction)) {
      throw new FrameError("non-finite cursor");
    }
  }

  // Each names the app to stop by one of its surfaces or volumes; an app is stopped once.
  const dismissed = new Set<OwnerId>();
  for (const id of Array.from(result.dismissals)) {
    const owned = registry.get(id as Surface["id"]) ?? registry.getVolume(id as Volume["id"]);
    if (!owned) throw new FrameError(`dismissal of unknown surface or volume ${id}`);
    dismissed.add(owned.owner);
  }

  let focus: Surface | Volume | undefined;
  if (result.focus !== undefined) {
    focus = registry.get(result.focus as Surface["id"]) ?? registry.getVolume(result.focus as Volume["id"]);
    if (!focus) throw new FrameError(`focus on unknown surface or volume ${result.focus}`);
  }
  return {
    frame: { quads, volumes, cursors: result.cursors, focus, decorations: result.decorations } satisfies Frame,
    deliveries,
    volumeDeliveries,
    dismissed: [...dismissed],
  };
}

export interface HostEvents {
  /** A component misbehaved. The host has already contained it. */
  onFault?(what: string, error: unknown): void;
  /** Apps started or stopped, or the compositor was replaced, at the start of this frame. */
  onChange?(): void;
}

/**
 * Presses delivered and not yet ended, by pointer and then by app, with the last event
 * each app got for it.
 */
class Presses<E extends { pointerId: number; phase: PointerEvent["phase"] }> {
  readonly #open = new Map<number, Map<OwnerId, E>>();

  track(owner: OwnerId, event: E) {
    const owners = this.#open.get(event.pointerId);
    if (event.phase === "down") {
      if (owners) owners.set(owner, event);
      else this.#open.set(event.pointerId, new Map([[owner, event]]));
    } else if (event.phase === "move") {
      if (owners?.has(owner)) owners.set(owner, event);
    } else {
      owners?.delete(owner);
    }
    if (owners?.size === 0) this.#open.delete(event.pointerId);
  }

  forget(owner: OwnerId) {
    for (const [pointer, owners] of this.#open) {
      owners.delete(owner);
      if (owners.size === 0) this.#open.delete(pointer);
    }
  }

  /** Every open press, which are then forgotten. */
  drain(): [OwnerId, E][] {
    const open = [...this.#open.values()].flatMap((owners) => [...owners]);
    this.#open.clear();
    return open;
  }
}

export class Host {
  readonly registry = new SurfaceRegistry();
  readonly #apps = new Map<OwnerId, App>();
  /** Lifecycle changes wait for the next frame so no component sees them mid-frame. */
  #lifecycle: (() => void)[] = [];
  #compositor: CompositorInstance;
  /**
   * Presses the compositor has started and not yet ended, on panels and on volumes. Kept
   * so the host can cancel them when the compositor that knows about them goes away.
   */
  readonly #pressed = new Presses<PointerEvent>();
  readonly #pressedVolumes = new Presses<VolumePointerEvent>();
  #loadCore: CoreLoader;
  #events: HostEvents;
  #clock: HostClock;
  /** The wall-clock second of the last tick. Timed apps are ticked when it changes. */
  #lastSecond: number;

  private constructor(compositor: CompositorInstance, loadCore: CoreLoader, events: HostEvents, clock: HostClock) {
    this.#compositor = compositor;
    this.#loadCore = loadCore;
    this.#events = events;
    this.#clock = clock;
    this.#lastSecond = currentSecond(clock);
  }

  /** `clock` is where `timed-app` components read the time; tests pass a fake one. */
  static async create(
    name: string,
    compositor: CompositorModule,
    loadCore: CoreLoader,
    events: HostEvents = {},
    clock: HostClock = systemClock,
  ) {
    const exports = await compositor.instantiate((p) => loadCore(name, p), {});
    return new Host({ name, exports }, loadCore, events, clock);
  }

  /** Name of the compositor in use. A replacement shows here once it has taken over. */
  get compositorName(): string {
    return this.#compositor.name;
  }

  /**
   * Instantiates another compositor now; it takes over at the start of the next frame.
   * It starts with none of the old one's state, so panels go back to its initial
   * layout, and presses and drags in progress end. Apps get a cancel for every press
   * the old compositor had delivered and not ended.
   */
  async replaceCompositor(name: string, module: CompositorModule): Promise<void> {
    const exports = await module.instantiate((p) => this.#loadCore(name, p), {});
    this.#lifecycle.push(() => {
      const old = this.#compositor;
      this.#compositor = { name, exports };
      this.#cancelPresses();
      try {
        old.exports._util.stop();
      } catch (e) {
        this.#events.onFault?.(old.name, e);
      }
    });
  }

  /**
   * Instantiates an app now; it is initialized at the start of the next frame.
   * Only a `timed-app` launch grants `spatial:system/clock`. A component that imports it
   * but is launched as a plain `app` fails to instantiate. Likewise only a `volume-app`
   * launch grants `spatial:system/volumes`, and so does `volume-opener-app`, which also
   * lets the user hand the app files with `open`.
   */
  launch(name: string, module: AppModule, world?: "app"): Promise<OwnerId>;
  launch(name: string, module: TimedAppModule, world: "timed-app"): Promise<OwnerId>;
  launch(name: string, module: VolumeAppModule, world: "volume-app"): Promise<OwnerId>;
  launch(name: string, module: VolumeOpenerAppModule, world: "volume-opener-app"): Promise<OwnerId>;
  async launch(
    name: string,
    module: AppModule | TimedAppModule | VolumeAppModule | VolumeOpenerAppModule,
    world: AppWorld = "app",
  ): Promise<OwnerId> {
    const owner = this.registry.newOwner();
    const loader = (p: string) => this.#loadCore(name, p);
    const surfaces = bindSurfaces(this.registry, owner);
    let exports: App["exports"];
    let ticker: App["ticker"];
    let opener: App["opener"];
    let accepts: string[] = [];
    if (world === "timed-app") {
      const timed = await (module as TimedAppModule).instantiate(loader, {
        "spatial:system/surfaces": surfaces,
        "spatial:system/clock": bindClock(this.#clock),
      });
      if (typeof timed.ticker?.tick !== "function") {
        timed._util.stop();
        throw new TypeError(`${name} does not export spatial:system/ticker`);
      }
      exports = timed;
      ticker = timed.ticker;
    } else if (world === "volume-app" || world === "volume-opener-app") {
      const volume = await (module as VolumeOpenerAppModule).instantiate(loader, {
        "spatial:system/surfaces": surfaces,
        "spatial:system/volumes": bindVolumes(this.registry, owner),
      });
      if (typeof volume.volumeApplication?.onVolumePointer !== "function") {
        volume._util.stop();
        throw new TypeError(`${name} does not export spatial:system/volume-application`);
      }
      if (world === "volume-opener-app") {
        if (typeof volume.opener?.open !== "function" || typeof volume.opener?.accepts !== "function") {
          volume._util.stop();
          throw new TypeError(`${name} does not export spatial:system/opener`);
        }
        opener = volume.opener;
        try {
          accepts = opener.accepts()
            .slice(0, OPEN_LIMITS.maxExtensions)
            .map((e) => e.replace(/^\./, "").toLowerCase())
            .filter((e) => e.length > 0 && e.length <= OPEN_LIMITS.maxExtension);
        } catch (e) {
          volume._util.stop();
          throw e;
        }
      }
      exports = volume;
    } else {
      exports = await (module as AppModule).instantiate(loader, { "spatial:system/surfaces": surfaces });
    }
    this.#lifecycle.push(() => {
      const app: App = { name, owner, exports, ticker, opener, accepts };
      this.#apps.set(owner, app);
      this.#guard(app, () => exports.application.init());
    });
    return owner;
  }

  /**
   * Hands an app a file the user picked. The host checks it now and passes it at the start
   * of the next frame, with its name cut to the base name and its bytes copied, so the
   * caller may reuse them. Resolves once the app has opened it. Rejects with an
   * `OpenError` if the app does not open files of that kind, the file is too large, the
   * app is gone, or the app could not open it; the message says which. An app that traps
   * while opening is stopped, like any app that traps.
   */
  open(owner: OwnerId, name: string, contents: Uint8Array): Promise<void> {
    const app = this.#apps.get(owner);
    const file = baseName(name);
    if (!app?.opener) return Promise.reject(new OpenError(`${app?.name ?? "that app"} does not open files`));
    if (!app.accepts.includes(extensionOf(file))) {
      return Promise.reject(new OpenError(`${app.name} does not open ${file || "files without a name"}`));
    }
    if (contents.length > OPEN_LIMITS.maxBytes) {
      return Promise.reject(new OpenError(`${file} is larger than ${OPEN_LIMITS.maxBytes / 1024 / 1024} MiB`));
    }
    const bytes = contents.slice();
    return new Promise((resolve, reject) => {
      this.#lifecycle.push(() => {
        const now = this.#apps.get(owner);
        if (now !== app || !app.opener) return reject(new OpenError(`${app.name} closed before ${file} was opened`));
        try {
          app.opener.open(file, bytes);
          resolve();
        } catch (e) {
          // An error the app returns arrives as its message. Anything else is a trap.
          if (typeof e === "string") return reject(new OpenError(e));
          this.#events.onFault?.(app.name, e);
          this.terminate(app.owner);
          reject(new OpenError(`${app.name} stopped while opening ${file}`));
        }
      });
    });
  }

  /** Stops an app at the start of the next frame and releases everything it owns. */
  terminate(owner: OwnerId) {
    this.#lifecycle.push(() => {
      const app = this.#apps.get(owner);
      this.#apps.delete(owner);
      this.#pressed.forget(owner);
      this.#pressedVolumes.forget(owner);
      try {
        app?.exports._util.stop();
      } finally {
        this.registry.releaseOwner(owner);
      }
    });
  }

  apps(): App[] {
    return [...this.#apps.values()];
  }

  /**
   * One frame: lifecycle, ticks, compositor, validation, delivery. Returns what to draw.
   * `planes` are the room's surfaces as the backend knows them, if any. `screen` is the
   * flat display the frame is drawn on, if there is one, and `time` a monotonic clock in
   * milliseconds for the compositor's animations.
   */
  frame(
    input: SpatialEvent[],
    planes: Plane[] = [],
    { screen, time = performance.now() }: { screen?: Screen; time?: number } = {},
  ): Frame {
    const changes = this.#lifecycle.splice(0);
    for (const change of changes) change();
    if (changes.length) this.#events.onChange?.();
    this.#tick();

    const events = input.slice(0, FRAME_LIMITS.maxEventsPerFrame);
    const surfaces = this.registry.all().map(({ id, width, height }) => ({ id, width, height }));
    // The compositor sees each volume's box and collider, never what it draws.
    const volumes = this.registry.volumes().map(({ id, size, collider }) => ({ id, size, collider }));
    let checked: ReturnType<typeof validateFrame>;
    try {
      const result = this.#compositor.exports.compositor.frame(
        surfaces,
        volumes,
        events,
        planes.slice(0, FRAME_LIMITS.maxPlanes),
        { time, screen },
      );
      checked = validateFrame(result, this.registry, events);
    } catch (e) {
      this.#events.onFault?.(this.#compositor.name, e);
      return EMPTY_FRAME;
    }

    for (const { owner, event } of checked.deliveries) {
      this.#pressed.track(owner, event);
      const app = this.#apps.get(owner);
      if (app) this.#guard(app, () => app.exports.application.onPointer(event));
    }
    for (const { owner, event } of checked.volumeDeliveries) {
      this.#pressedVolumes.track(owner, event);
      const app = this.#apps.get(owner);
      const handler = app?.exports.volumeApplication;
      if (app && handler) this.#guard(app, () => handler.onVolumePointer(event));
    }
    for (const owner of checked.dismissed) this.terminate(owner);
    return checked.frame;
  }

  /** Ticks every timed app once if the wall-clock second has changed since the last tick. */
  #tick() {
    const second = currentSecond(this.#clock);
    if (second === this.#lastSecond) return;
    this.#lastSecond = second;
    for (const app of this.#apps.values()) {
      const ticker = app.ticker;
      if (ticker) this.#guard(app, () => ticker.tick());
    }
  }

  /** Ends every open press, on a panel or a volume, with a cancel where it was last seen. */
  #cancelPresses() {
    const panels = this.#pressed.drain();
    const volumes = this.#pressedVolumes.drain();
    for (const [owner, last] of panels) {
      const app = this.#apps.get(owner);
      const event: PointerEvent = { ...last, phase: "cancel" };
      if (app) this.#guard(app, () => app.exports.application.onPointer(event));
    }
    for (const [owner, last] of volumes) {
      const app = this.#apps.get(owner);
      const handler = app?.exports.volumeApplication;
      const event: VolumePointerEvent = { ...last, phase: "cancel" };
      if (app && handler) this.#guard(app, () => handler.onVolumePointer(event));
    }
  }

  /** Runs a call into an app; a trap or rejected host call terminates that app only. */
  #guard(app: App, call: () => void) {
    try {
      call();
    } catch (e) {
      this.#events.onFault?.(app.name, e);
      this.terminate(app.owner);
    }
  }
}
