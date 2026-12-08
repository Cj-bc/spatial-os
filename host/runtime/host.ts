// Trusted host runtime. Instantiates components with explicit per-instance imports,
// runs one compositor call per frame, validates what comes back, and delivers events
// to the owning app. It holds no placement or hit-testing policy.
import { bindClock, currentSecond, type HostClock, systemClock } from "./clock.ts";
import { bindSurfaces, type OwnerId, type Surface, SURFACE_LIMITS, SurfaceRegistry } from "../surfaces/registry.ts";
import type {
  Cursor,
  Decoration,
  FrameResult,
  Plane,
  PointerEvent,
  Quad,
  Quat,
  SpatialEvent,
  SurfaceInfo,
} from "./types.ts";

const MAX_POINTERS = 32;

export const FRAME_LIMITS = {
  maxEventsPerFrame: 256,
  maxPointers: MAX_POINTERS,
  maxQuadExtent: 100,
  /** Room surfaces passed to the compositor per frame. A Space Setup room has far fewer. */
  maxPlanes: 64,
  /** A four-strip frame around every surface the registry can hold, and a four-strip snap guide per pointer. */
  maxDecorations: 4 * (SURFACE_LIMITS.maxSurfaces + MAX_POINTERS),
} as const;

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
}
export interface CompositorExports {
  compositor: { frame(surfaces: SurfaceInfo[], events: SpatialEvent[], planes: Plane[]): FrameResult };
}

export interface TimedAppExports extends AppExports {
  ticker: { tick(): void };
}

type SurfacesImport = { "spatial:system/surfaces": ReturnType<typeof bindSurfaces> };
type TimedAppImports = SurfacesImport & { "spatial:system/clock": ReturnType<typeof bindClock> };
export type AppModule = ComponentModule<SurfacesImport, AppExports>;
/** A `timed-app` component: an app that also gets the wall clock and is ticked each second. */
export type TimedAppModule = ComponentModule<TimedAppImports, TimedAppExports>;
// The compositor world imports nothing, so it gets an empty import object.
export type CompositorModule = ComponentModule<Record<never, never>, CompositorExports>;

/** The worlds an app can be built for. Each has its own import allowlist in scripts/build.ts. */
export type AppWorld = "app" | "timed-app";

export interface App {
  readonly name: string;
  readonly owner: OwnerId;
  readonly exports: AppExports & { _util: { stop(): void } };
  /** Present only for `timed-app` components. */
  readonly ticker?: TimedAppExports["ticker"];
}

/** A frame the backend can draw. Every ID in it refers to a live surface. */
export interface Frame {
  quads: { surface: Surface; quad: Quad }[];
  cursors: Cursor[];
  focus?: Surface;
  decorations: Decoration[];
}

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

  let focus: Surface | undefined;
  if (result.focus !== undefined) {
    focus = registry.get(result.focus as Surface["id"]);
    if (!focus) throw new FrameError(`focus on unknown surface ${result.focus}`);
  }
  return {
    frame: { quads, cursors: result.cursors, focus, decorations: result.decorations } satisfies Frame,
    deliveries,
  };
}

export interface HostEvents {
  /** A component misbehaved. The host has already contained it. */
  onFault?(what: string, error: unknown): void;
}

export class Host {
  readonly registry = new SurfaceRegistry();
  readonly #apps = new Map<OwnerId, App>();
  /** Lifecycle changes wait for the next frame so no component sees them mid-frame. */
  #lifecycle: (() => void)[] = [];
  #compositor: CompositorExports["compositor"];
  #loadCore: CoreLoader;
  #events: HostEvents;
  #clock: HostClock;
  /** The wall-clock second of the last tick. Timed apps are ticked when it changes. */
  #lastSecond: number;

  private constructor(
    compositor: CompositorExports["compositor"],
    loadCore: CoreLoader,
    events: HostEvents,
    clock: HostClock,
  ) {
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
    return new Host(exports.compositor, loadCore, events, clock);
  }

  /**
   * Instantiates an app now; it is initialized at the start of the next frame.
   * Only a `timed-app` launch grants `spatial:system/clock`. A component that imports it
   * but is launched as a plain `app` fails to instantiate.
   */
  launch(name: string, module: AppModule, world?: "app"): Promise<OwnerId>;
  launch(name: string, module: TimedAppModule, world: "timed-app"): Promise<OwnerId>;
  async launch(name: string, module: AppModule | TimedAppModule, world: AppWorld = "app"): Promise<OwnerId> {
    const owner = this.registry.newOwner();
    const loader = (p: string) => this.#loadCore(name, p);
    const surfaces = bindSurfaces(this.registry, owner);
    let exports: App["exports"];
    let ticker: App["ticker"];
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
    } else {
      exports = await (module as AppModule).instantiate(loader, { "spatial:system/surfaces": surfaces });
    }
    this.#lifecycle.push(() => {
      const app: App = { name, owner, exports, ticker };
      this.#apps.set(owner, app);
      this.#guard(app, () => exports.application.init());
    });
    return owner;
  }

  /** Stops an app at the start of the next frame and releases everything it owns. */
  terminate(owner: OwnerId) {
    this.#lifecycle.push(() => {
      const app = this.#apps.get(owner);
      this.#apps.delete(owner);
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
   * `planes` are the room's surfaces as the backend knows them, if any.
   */
  frame(input: SpatialEvent[], planes: Plane[] = []): Frame {
    for (const change of this.#lifecycle.splice(0)) change();
    this.#tick();

    const events = input.slice(0, FRAME_LIMITS.maxEventsPerFrame);
    const surfaces = this.registry.all().map(({ id, width, height }) => ({ id, width, height }));
    let checked: ReturnType<typeof validateFrame>;
    try {
      checked = validateFrame(this.#compositor.frame(surfaces, events, planes.slice(0, FRAME_LIMITS.maxPlanes)), this.registry, events);
    } catch (e) {
      this.#events.onFault?.("compositor", e);
      return { quads: [], cursors: [], decorations: [] };
    }

    for (const { owner, event } of checked.deliveries) {
      const app = this.#apps.get(owner);
      if (app) this.#guard(app, () => app.exports.application.onPointer(event));
    }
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
