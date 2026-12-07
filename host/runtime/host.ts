// Trusted host runtime. Instantiates components with explicit per-instance imports,
// runs one compositor call per frame, validates what comes back, and delivers events
// to the owning app. It holds no placement or hit-testing policy.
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
type CompositorInstance = { name: string; exports: CompositorExports & { _util: { stop(): void } } };

type SurfacesImport = { "spatial:system/surfaces": ReturnType<typeof bindSurfaces> };
export type AppModule = ComponentModule<SurfacesImport, AppExports>;
// The compositor world imports nothing, so it gets an empty import object.
export type CompositorModule = ComponentModule<Record<never, never>, CompositorExports>;

export interface App {
  readonly name: string;
  readonly owner: OwnerId;
  readonly exports: AppExports & { _util: { stop(): void } };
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
  /** Apps started or stopped, or the compositor was replaced, at the start of this frame. */
  onChange?(): void;
}

export class Host {
  readonly registry = new SurfaceRegistry();
  readonly #apps = new Map<OwnerId, App>();
  /** Lifecycle changes wait for the next frame so no component sees them mid-frame. */
  #lifecycle: (() => void)[] = [];
  #compositor: CompositorInstance;
  /**
   * Presses the compositor has started and not yet ended, by pointer and then by app,
   * with where the last event put them. Kept so the host can cancel them when the
   * compositor that knows about them goes away.
   */
  readonly #pressed = new Map<number, Map<OwnerId, PointerEvent>>();
  #loadCore: CoreLoader;
  #events: HostEvents;

  private constructor(compositor: CompositorInstance, loadCore: CoreLoader, events: HostEvents) {
    this.#compositor = compositor;
    this.#loadCore = loadCore;
    this.#events = events;
  }

  static async create(name: string, compositor: CompositorModule, loadCore: CoreLoader, events: HostEvents = {}) {
    const exports = await compositor.instantiate((p) => loadCore(name, p), {});
    return new Host({ name, exports }, loadCore, events);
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

  /** Instantiates an app now; it is initialized at the start of the next frame. */
  async launch(name: string, module: AppModule): Promise<OwnerId> {
    const owner = this.registry.newOwner();
    const imports = { "spatial:system/surfaces": bindSurfaces(this.registry, owner) };
    const exports = await module.instantiate((p) => this.#loadCore(name, p), imports);
    this.#lifecycle.push(() => {
      const app = { name, owner, exports };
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
      for (const owners of this.#pressed.values()) owners.delete(owner);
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
   * One frame: lifecycle, compositor, validation, delivery. Returns what to draw.
   * `planes` are the room's surfaces as the backend knows them, if any.
   */
  frame(input: SpatialEvent[], planes: Plane[] = []): Frame {
    const changes = this.#lifecycle.splice(0);
    for (const change of changes) change();
    if (changes.length) this.#events.onChange?.();

    const events = input.slice(0, FRAME_LIMITS.maxEventsPerFrame);
    const surfaces = this.registry.all().map(({ id, width, height }) => ({ id, width, height }));
    let checked: ReturnType<typeof validateFrame>;
    try {
      checked = validateFrame(
        this.#compositor.exports.compositor.frame(surfaces, events, planes.slice(0, FRAME_LIMITS.maxPlanes)),
        this.registry,
        events,
      );
    } catch (e) {
      this.#events.onFault?.(this.#compositor.name, e);
      return { quads: [], cursors: [], decorations: [] };
    }

    for (const { owner, event } of checked.deliveries) {
      this.#trackPress(owner, event);
      const app = this.#apps.get(owner);
      if (app) this.#guard(app, () => app.exports.application.onPointer(event));
    }
    return checked.frame;
  }

  #trackPress(owner: OwnerId, event: PointerEvent) {
    const owners = this.#pressed.get(event.pointerId);
    if (event.phase === "down") {
      if (owners) owners.set(owner, event);
      else this.#pressed.set(event.pointerId, new Map([[owner, event]]));
    } else if (event.phase === "move") {
      if (owners?.has(owner)) owners.set(owner, event);
    } else {
      owners?.delete(owner);
    }
    if (owners?.size === 0) this.#pressed.delete(event.pointerId);
  }

  /** Ends every open press with a cancel where it was last seen. */
  #cancelPresses() {
    const open = [...this.#pressed.values()].flatMap((owners) => [...owners]);
    this.#pressed.clear();
    for (const [owner, last] of open) {
      const app = this.#apps.get(owner);
      const event: PointerEvent = { ...last, phase: "cancel" };
      if (app) this.#guard(app, () => app.exports.application.onPointer(event));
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
