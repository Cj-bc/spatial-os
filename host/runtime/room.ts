// Host side of the `spatial:system/room` interface. Only `room-app` instances get it. An app
// sees the real surfaces near its own volume, cut off at the edge of the space it scanned, in
// coordinates of their own, and never where in the room its volume is.
import type { OwnerId, SurfaceRegistry, VolumeId } from "../surfaces/registry.ts";
import type { Plane, PlaneKind, Quat, Vec3, VolumePlacement } from "./types.ts";

export const ROOM_LIMITS = {
  /** Metres past each side of a volume's box that a scan may cover. */
  maxReach: 2,
  /** Scans an app may hold at once. It needs two while it replaces one. */
  maxScansPerOwner: 4,
} as const;

/** How far a surface may drift before the scans that hold it are out of date. */
const MOVED = 0.02;
/** The same for turning: the cosine of half of 2 degrees, as a dot of two quaternions gives. */
const TURNED = Math.cos(Math.PI / 180);

export class RoomError extends Error {
  override name = "RoomError";
}

/** A room surface as a backend reports it: a WIT plane and, if known, its exact shape. */
export interface RoomPlane extends Plane {
  /**
   * The surface's outline, counter-clockwise as seen from the front, in the plane's own
   * coordinates: x along its width and y along its height, from its center. Without it the
   * surface is the whole rectangle.
   */
  outline?: readonly Point[];
}
export type Point = { x: number; y: number };

/** The WIT `surface` record as jco lowers it. */
export interface RoomSurface {
  kind: PlaneKind;
  positions: Float32Array;
  indices: Uint32Array;
}
/** The WIT `standing` record. */
export interface Standing {
  position: Vec3;
  orientation: Quat;
  scale: number;
}

const add = (a: Vec3, b: Vec3): Vec3 => ({ x: a.x + b.x, y: a.y + b.y, z: a.z + b.z });
const sub = (a: Vec3, b: Vec3): Vec3 => ({ x: a.x - b.x, y: a.y - b.y, z: a.z - b.z });
/** `v` turned by `q`: v + 2 * cross(q.xyz, cross(q.xyz, v) + w * v). */
function rotate(q: Quat, v: Vec3): Vec3 {
  const cx = q.y * v.z - q.z * v.y + q.w * v.x;
  const cy = q.z * v.x - q.x * v.z + q.w * v.y;
  const cz = q.x * v.y - q.y * v.x + q.w * v.z;
  return {
    x: v.x + 2 * (q.y * cz - q.z * cy),
    y: v.y + 2 * (q.z * cx - q.x * cz),
    z: v.z + 2 * (q.x * cy - q.y * cx),
  };
}
/** The turn `a` after the turn `b`. */
const compose = (a: Quat, b: Quat): Quat => ({
  x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
  y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
  z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
  w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
});
const inverse = (q: Quat): Quat => ({ x: -q.x, y: -q.y, z: -q.z, w: q.w });

/** The turn about the vertical that brings +Z to where `q` points it, seen from above. */
function headingOf(q: Quat): Quat {
  const front = rotate(q, { x: 0, y: 0, z: 1 });
  const angle = Math.hypot(front.x, front.z) < 1e-6 ? 0 : Math.atan2(front.x, front.z);
  return { x: 0, y: Math.sin(angle / 2), z: 0, w: Math.cos(angle / 2) };
}

/** Half the size of the upright box around a volume of `size` that stands turned by `turn`. */
function halfExtent(size: Vec3, { orientation, scale }: Standing): Vec3 {
  const x = rotate(orientation, { x: size.x, y: 0, z: 0 });
  const y = rotate(orientation, { x: 0, y: size.y, z: 0 });
  const z = rotate(orientation, { x: 0, y: 0, z: size.z });
  const along = (k: keyof Vec3) => ((Math.abs(x[k]) + Math.abs(y[k]) + Math.abs(z[k])) * scale) / 2;
  return { x: along("x"), y: along("y"), z: along("z") };
}

const cross2 = (a: Point, b: Point, c: Point) => (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);

/**
 * Splits a simple counter-clockwise polygon into convex pieces: itself if it is convex, else
 * triangles, by cutting off ears.
 */
export function convexPieces(outline: readonly Point[]): Point[][] {
  const n = outline.length;
  if (n < 3) return [];
  if (outline.every((b, i) => cross2(outline[(i + n - 1) % n], b, outline[(i + 1) % n]) >= -1e-9)) {
    return [[...outline]];
  }
  const left = [...outline];
  const pieces: Point[][] = [];
  while (left.length > 3) {
    const ear = left.findIndex((b, i) => {
      const a = left[(i + left.length - 1) % left.length];
      const c = left[(i + 1) % left.length];
      return cross2(a, b, c) > 0 &&
        !left.some((p) =>
          p !== a && p !== b && p !== c && cross2(a, b, p) >= 0 && cross2(b, c, p) >= 0 && cross2(c, a, p) >= 0
        );
    });
    // No ear is left only where corners coincide or line up; one of those can just go.
    const at = ear < 0 ? 0 : ear;
    if (ear >= 0) pieces.push([left[(at + left.length - 1) % left.length], left[at], left[(at + 1) % left.length]]);
    left.splice(at, 1);
  }
  if (cross2(left[0], left[1], left[2]) > 0) pieces.push(left);
  return pieces;
}

/** The part of a convex polygon within `half` of the origin on every axis, in the same order. */
export function clipToBox(polygon: readonly Vec3[], half: Vec3): Vec3[] {
  let points = [...polygon];
  for (const axis of ["x", "y", "z"] as const) {
    for (const side of [1, -1]) {
      const depth = (p: Vec3) => half[axis] - side * p[axis];
      points = points.flatMap((a, i) => {
        const b = points[(i + 1) % points.length];
        const [da, db] = [depth(a), depth(b)];
        const kept = da >= 0 ? [a] : [];
        if (da >= 0 === db >= 0) return kept;
        const t = da / (da - db);
        return [...kept, { x: a.x + (b.x - a.x) * t, y: a.y + (b.y - a.y) * t, z: a.z + (b.z - a.z) * t }];
      });
    }
  }
  return points.length >= 3 ? points : [];
}

/** Where the scan's own coordinates lie in reference space: a point and a turn about the vertical. */
interface Frame {
  origin: Vec3;
  heading: Quat;
}

/** The part of `plane` within `half` of the frame's origin, in the frame's coordinates, if any. */
function cut(plane: RoomPlane, { origin, heading }: Frame, half: Vec3): RoomSurface | undefined {
  const [w, h] = [plane.width / 2, plane.height / 2];
  const outline = plane.outline ?? [{ x: -w, y: -h }, { x: w, y: -h }, { x: w, y: h }, { x: -w, y: h }];
  const back = inverse(heading);
  const positions: number[] = [];
  const indices: number[] = [];
  for (const piece of convexPieces(outline)) {
    const corners = piece.map((p) =>
      rotate(back, sub(add(plane.center, rotate(plane.orientation, { x: p.x, y: p.y, z: 0 })), origin))
    );
    const base = positions.length / 3;
    const kept = clipToBox(corners, half);
    for (const p of kept) positions.push(p.x, p.y, p.z);
    for (let i = 2; i < kept.length; i++) indices.push(base, base + i - 1, base + i);
  }
  if (indices.length === 0) return undefined;
  return { kind: plane.kind, positions: new Float32Array(positions), indices: new Uint32Array(indices) };
}

const near = (a: number, b: number) => Math.abs(a - b) <= MOVED;
const samePlane = (a: RoomPlane, b: RoomPlane) =>
  a.kind === b.kind && near(a.width, b.width) && near(a.height, b.height) &&
  near(a.center.x, b.center.x) && near(a.center.y, b.center.y) && near(a.center.z, b.center.z) &&
  a.outline?.length === b.outline?.length &&
  Math.abs(
      a.orientation.x * b.orientation.x + a.orientation.y * b.orientation.y +
        a.orientation.z * b.orientation.z + a.orientation.w * b.orientation.w,
    ) >= TURNED;

/** The room and the volumes in it as of the current frame. The host updates it, scans read it. */
export class Room {
  #planes: readonly RoomPlane[] = [];
  #placements = new Map<VolumeId, VolumePlacement>();
  /** Counts the changes to the room's surfaces. Tracking noise is not a change. */
  #revision = 0;

  /** Takes in what the backend and the compositor say about this frame. */
  update(planes: readonly RoomPlane[], placements: readonly VolumePlacement[]) {
    this.#placements = new Map(placements.map((p) => [p.volumeId as VolumeId, p]));
    // Compared with the surfaces of the last change, not of the last frame, so that slow
    // drift adds up to a change in the end.
    const before = new Map(this.#planes.map((p) => [p.id, p]));
    const same = planes.length === before.size && planes.every((p) => {
      const old = before.get(p.id);
      return old && samePlane(old, p);
    });
    if (same) return;
    this.#planes = planes.map((p) => ({ ...p }));
    this.#revision++;
  }

  get planes(): readonly RoomPlane[] {
    return this.#planes;
  }
  get revision(): number {
    return this.#revision;
  }
  placementOf(id: VolumeId): VolumePlacement | undefined {
    return this.#placements.get(id);
  }
}

/** What bindRoom needs of the instance's own `Volume` class: the ID behind one of its handles. */
export interface VolumeHandles<V> {
  idOf(volume: V): VolumeId;
}

/**
 * Builds the `spatial:system/room` import for one component instance. `volumes` is the
 * `Volume` class of the same instance, so a scan is only ever taken around its own volume.
 */
export function bindRoom<V>(room: Room, registry: SurfaceRegistry, owner: OwnerId, volumes: VolumeHandles<V>) {
  let held = 0;

  class Scan {
    readonly #volume: VolumeId;
    readonly #size: Vec3;
    readonly #frame: Frame;
    readonly #half: Vec3;
    readonly #surfaces: RoomSurface[];
    readonly #revision = room.revision;
    #standing: Standing;
    #open = true;

    private constructor(volume: VolumeId, size: Vec3, placement: VolumePlacement, reach: number) {
      this.#volume = volume;
      this.#size = size;
      this.#frame = { origin: placement.center, heading: headingOf(placement.orientation) };
      this.#standing = this.#from(placement);
      const box = halfExtent(size, this.#standing);
      this.#half = { x: box.x + reach, y: box.y + reach, z: box.z + reach };
      this.#surfaces = room.planes.map((p) => cut(p, this.#frame, this.#half)).filter((s) => s !== undefined);
      held++;
    }

    static take(around: V, reach: number): Scan | undefined {
      const id = volumes.idOf(around);
      const volume = registry.getVolume(id);
      if (volume?.owner !== owner) throw new RoomError("volume not owned by this component");
      const max = ROOM_LIMITS.maxReach;
      // NaN fails this comparison too.
      if (!(reach >= 0 && reach <= max)) throw new RoomError(`reach must be within 0..${max} m`);
      if (held >= ROOM_LIMITS.maxScansPerOwner) throw new RoomError("too many scans for this component");
      const placement = room.placementOf(id);
      return placement && new Scan(id, volume.size, placement, reach);
    }

    surfaces(): RoomSurface[] {
      return this.#surfaces;
    }

    standing(): Standing {
      const placement = room.placementOf(this.#volume);
      if (placement) this.#standing = this.#from(placement);
      return this.#standing;
    }

    stale(): boolean {
      if (this.#revision !== room.revision) return true;
      const now = this.standing();
      const box = halfExtent(this.#size, now);
      return (["x", "y", "z"] as const).some((k) => Math.abs(now.position[k]) + box[k] > this.#half[k] + 1e-4);
    }

    [Symbol.dispose]() {
      if (this.#open) held--;
      this.#open = false;
    }

    #from({ center, orientation, scale }: VolumePlacement): Standing {
      const back = inverse(this.#frame.heading);
      return {
        position: rotate(back, sub(center, this.#frame.origin)),
        orientation: compose(back, orientation),
        scale,
      };
    }
  }
  return { Scan };
}
