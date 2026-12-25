// Trusted host runtime. Instantiates components with explicit per-instance imports,
// runs one compositor call per frame, validates what comes back, and delivers events
// to the owning app. It holds no placement or hit-testing policy.
import { bindClock, currentSecond, type HostClock, systemClock } from "./clock.ts";
import { bindRoom, Room, type RoomPlane } from "./room.ts";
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
import {
  type Cursor,
  type Decoration,
  type FrameContext,
  type FrameResult,
  type Plane,
  type PointerEvent,
  type Quad,
  type Quat,
  type Screen,
  type SpatialEvent,
  type SurfaceInfo,
  VOLUME_SUPPORTS,
  type VolumeInfo,
  type VolumePlacement,
  type VolumePointerEvent,
  type VolumeSupport,
} from "./types.ts";

const MAX_POINTERS = 32;

export const FRAME_LIMITS = {
  maxEventsPerFrame: 256,
  maxPointers: MAX_POINTERS,
  maxQuadExtent: 100,
  /** Room surfaces passed to the compositor per frame. A Space Setup room has far fewer. */
  maxPlanes: 64,
  /** The longest an app is told has passed between two frames, in seconds. */
  maxElapsed: 0.1,
  /**
   * A four-strip frame around every surface the registry can hold, a four-strip snap guide
   * and a two-strip resize corner per pointer, and a plate under every volume.
   */
  maxDecorations: 4 * SURFACE_LIMITS.maxSurfaces + (4 + 2) * MAX_POINTERS + VOLUME_LIMITS.maxVolumes,
} as const;

export type CoreLoader = (component: string, path: string) => Promise<WebAssembly.Module>;

/** The shape jco's `instantiation: "async"` output exports. */
export interface ComponentModule<Imports, Exports> {
  instantiate(
    getCoreModule: (path: string) => Promise<WebAssembly.Module>,
    imports: Imports,
  ): Promise<Exports & { _util: { stop(): void } }>;
}

/** The `volume-application` export of apps that show volumes. */
export interface VolumeApplication {
  onVolumePointer(event: VolumePointerEvent): void;
  onVolumeSupport(support: VolumeSupport): void;
}
export interface AppExports {
  application: { init(): void; onPointer(event: PointerEvent): void };
  /** Only apps of the `volume-app` and `timed-volume-app` worlds have it. */
  volumeApplication?: VolumeApplication;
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
  volumeApplication: VolumeApplication;
}
export type TimedVolumeAppExports = TimedAppExports & VolumeAppExports;
export interface RoomAppExports extends VolumeAppExports {
  animation: { onFrame(elapsed: number): void };
}
type CompositorInstance = { name: string; exports: CompositorExports & { _util: { stop(): void } } };

type SurfacesImport = { "spatial:system/surfaces": ReturnType<typeof bindSurfaces> };
type TimedAppImports = SurfacesImport & { "spatial:system/clock": ReturnType<typeof bindClock> };
type VolumeAppImports = SurfacesImport & { "spatial:system/volumes": ReturnType<typeof bindVolumes> };
type RoomAppImports = VolumeAppImports & { "spatial:system/room": ReturnType<typeof bindRoom> };
export type AppModule = ComponentModule<SurfacesImport, AppExports>;
/** A `timed-app` component: an app that also gets the wall clock and is ticked each second. */
export type TimedAppModule = ComponentModule<TimedAppImports, TimedAppExports>;
/** A `volume-app` component: an app that also shows 3D volumes. */
export type VolumeAppModule = ComponentModule<VolumeAppImports, VolumeAppExports>;
/** A `timed-volume-app` component: a volume app that also gets the wall clock and ticks. */
export type TimedVolumeAppModule = ComponentModule<TimedAppImports & VolumeAppImports, TimedVolumeAppExports>;
/** A `room-app` component: a volume app that sees the surfaces around it and moves every frame. */
export type RoomAppModule = ComponentModule<RoomAppImports, RoomAppExports>;
// The compositor world imports nothing, so it gets an empty import object.
export type CompositorModule = ComponentModule<Record<never, never>, CompositorExports>;

/** The worlds an app can be built for. Each has its own import allowlist in scripts/build.ts. */
export type AppWorld = "app" | "timed-app" | "volume-app" | "timed-volume-app" | "room-app";
const TIMED: readonly AppWorld[] = ["timed-app", "timed-volume-app"];
const WITH_VOLUMES: readonly AppWorld[] = ["volume-app", "timed-volume-app", "room-app"];
const IN_ROOM: readonly AppWorld[] = ["room-app"];

export interface App {
  readonly name: string;
  readonly owner: OwnerId;
  readonly exports: AppExports & { _util: { stop(): void } };
  /** Present only for `timed-app` and `timed-volume-app` components. */
  readonly ticker?: TimedAppExports["ticker"];
  /** Present only for `room-app` components. */
  readonly animation?: RoomAppExports["animation"];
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
    if (!VOLUME_SUPPORTS.includes(placement.support)) throw new FrameError("unknown volume support");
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
    if (!(d.opacity >= 0 && d.opacity <= 1)) throw new FrameError("decoration opacity out of range");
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
  /** What each volume's app was last told holds it up. A volume missing here is floating. */
  readonly #supports = new Map<Volume["id"], VolumeSupport>();
  /** The room's surfaces and where the volumes are among them, for `room-app` components. */
  readonly #room = new Room();
  /** Apps that misbehaved and stop at the start of the next frame. Nothing calls them again. */
  readonly #failed = new WeakSet<App>();
  /** The time of the last frame, as `frame` was given it. */
  #lastFrame?: number;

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
   * Only a `timed-app` or `timed-volume-app` launch grants `spatial:system/clock`. A
   * component that imports it but is launched as a plain `app` fails to instantiate.
   * Likewise only a `volume-app`, `timed-volume-app` or `room-app` launch grants
   * `spatial:system/volumes`, and only a `room-app` launch `spatial:system/room`.
   */
  launch(name: string, module: AppModule, world?: "app"): Promise<OwnerId>;
  launch(name: string, module: TimedAppModule, world: "timed-app"): Promise<OwnerId>;
  launch(name: string, module: VolumeAppModule, world: "volume-app"): Promise<OwnerId>;
  launch(name: string, module: TimedVolumeAppModule, world: "timed-volume-app"): Promise<OwnerId>;
  launch(name: string, module: RoomAppModule, world: "room-app"): Promise<OwnerId>;
  async launch(
    name: string,
    module: AppModule | TimedAppModule | VolumeAppModule | TimedVolumeAppModule | RoomAppModule,
    world: AppWorld = "app",
  ): Promise<OwnerId> {
    const owner = this.registry.newOwner();
    const loader = (p: string) => this.#loadCore(name, p);
    const timed = TIMED.includes(world);
    const withVolumes = WITH_VOLUMES.includes(world);
    const inRoom = IN_ROOM.includes(world);
    const volumes = bindVolumes(this.registry, owner);
    // Each capability goes in only if the world grants it, so a component that imports
    // one its launch did not grant fails to instantiate.
    const imports = {
      "spatial:system/surfaces": bindSurfaces(this.registry, owner),
      ...(timed ? { "spatial:system/clock": bindClock(this.#clock) } : {}),
      ...(withVolumes ? { "spatial:system/volumes": volumes } : {}),
      ...(inRoom ? { "spatial:system/room": bindRoom(this.#room, this.registry, owner, volumes.Volume) } : {}),
    };
    const exports = await (module as ComponentModule<
      typeof imports,
      AppExports & Partial<TimedAppExports> & Partial<RoomAppExports>
    >).instantiate(loader, imports);
    const missing = timed && typeof exports.ticker?.tick !== "function"
      ? "spatial:system/ticker"
      : withVolumes && (typeof exports.volumeApplication?.onVolumePointer !== "function" ||
          typeof exports.volumeApplication?.onVolumeSupport !== "function")
      ? "spatial:system/volume-application"
      : inRoom && typeof exports.animation?.onFrame !== "function"
      ? "spatial:system/animation"
      : undefined;
    if (missing) {
      exports._util.stop();
      throw new TypeError(`${name} does not export ${missing}`);
    }
    const ticker = timed ? exports.ticker : undefined;
    const animation = inRoom ? exports.animation : undefined;
    this.#lifecycle.push(() => {
      const app: App = { name, owner, exports, ticker, animation };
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
   * One frame: lifecycle, ticks, compositor, validation, delivery, animation. Returns what
   * to draw. `planes` are the room's surfaces as the backend knows them, if any. `screen` is
   * the flat display the frame is drawn on, if there is one, and `time` a monotonic clock in
   * milliseconds for animations, the compositor's and the apps'.
   */
  frame(
    input: SpatialEvent[],
    planes: readonly RoomPlane[] = [],
    { screen, time = performance.now() }: { screen?: Screen; time?: number } = {},
  ): Frame {
    const changes = this.#lifecycle.splice(0);
    for (const change of changes) change();
    if (changes.length) this.#events.onChange?.();
    this.#tick();
    const elapsed = Math.min(Math.max((time - (this.#lastFrame ?? time)) / 1000, 0), FRAME_LIMITS.maxElapsed);
    this.#lastFrame = time;

    const events = input.slice(0, FRAME_LIMITS.maxEventsPerFrame);
    const surfaces = this.registry.all().map(({ id, width, height }) => ({ id, width, height }));
    // The compositor sees each volume's box and collider, never what it draws.
    const volumes = this.registry.volumes().map(({ id, size, collider }) => ({ id, size, collider }));
    const seen = planes.slice(0, FRAME_LIMITS.maxPlanes);
    let checked: ReturnType<typeof validateFrame>;
    try {
      const result = this.#compositor.exports.compositor.frame(
        surfaces,
        volumes,
        events,
        seen satisfies Plane[],
        { time, screen },
      );
      checked = validateFrame(result, this.registry, events);
    } catch (e) {
      this.#events.onFault?.(this.#compositor.name, e);
      return EMPTY_FRAME;
    }
    this.#room.update(seen, checked.frame.volumes.map((v) => v.placement));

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
    this.#tellSupports(checked.frame.volumes);
    for (const owner of checked.dismissed) this.terminate(owner);
    // Last, so an app draws for where its volumes are in this very frame.
    for (const app of this.#apps.values()) {
      const animation = app.animation;
      if (animation) this.#guard(app, () => animation.onFrame(elapsed));
    }
    return checked.frame;
  }

  /**
   * Tells each volume's app when what holds its volume up has changed since it was last
   * told. A volume starts floating, so one that is never set down is never told.
   */
  #tellSupports(placed: Frame["volumes"]) {
    for (const id of this.#supports.keys()) {
      if (!this.registry.hasVolume(id)) this.#supports.delete(id);
    }
    for (const { volume, placement } of placed) {
      if ((this.#supports.get(volume.id) ?? "floating") === placement.support) continue;
      this.#supports.set(volume.id, placement.support);
      const app = this.#apps.get(volume.owner);
      const handler = app?.exports.volumeApplication;
      if (app && handler) this.#guard(app, () => handler.onVolumeSupport(placement.support));
    }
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
    if (this.#failed.has(app)) return;
    try {
      call();
    } catch (e) {
      this.#failed.add(app);
      this.#events.onFault?.(app.name, e);
      this.terminate(app.owner);
    }
  }
}
