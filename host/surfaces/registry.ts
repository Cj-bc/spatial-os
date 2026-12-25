// Trusted surface registry. Owns every surface's pixels and every volume's meshes, enforces
// quotas, and hands each component instance its own `surfaces` and `volumes` imports so it
// can reach only what it created.
import type { Collider, Mesh, Vec3 } from "../runtime/types.ts";

export type SurfaceId = number & { readonly __brand: "SurfaceId" };
export type VolumeId = number & { readonly __brand: "VolumeId" };
export type OwnerId = number & { readonly __brand: "OwnerId" };

export const SURFACE_LIMITS = {
  maxDimension: 1024,
  maxSurfacesPerOwner: 4,
  maxSurfaces: 16,
} as const;

export const VOLUME_LIMITS = {
  /** Metres along each side of a volume's box. */
  maxSize: 2,
  /** Metres along each side of a volume's box as the compositor draws it, scale included. */
  maxPlacedSize: 4,
  maxVolumesPerOwner: 2,
  maxVolumes: 8,
  maxVertices: 65536,
  maxTriangles: 65536,
  /** The compositor hit-tests every collider each frame, so colliders stay coarse. */
  maxColliderTriangles: 256,
} as const;

/** A volume's meshes may reach this far past its box, to forgive rounding. */
const BOX_SLACK = 1e-4;

export interface Volume {
  readonly id: VolumeId;
  readonly owner: OwnerId;
  /** Full extent of the box along x, y and z, centered on the volume's origin. */
  readonly size: Vec3;
  mesh: Mesh;
  collider: Collider;
  /** Bumped on every accepted mesh update so a renderer can tell what to upload. */
  version: number;
}

const emptyMesh = (): Mesh => ({
  positions: new Float32Array(),
  normals: new Float32Array(),
  colors: new Uint8Array(),
  indices: new Uint32Array(),
});

export interface Surface {
  readonly id: SurfaceId;
  readonly owner: OwnerId;
  readonly width: number;
  readonly height: number;
  pixels: Uint8Array;
  /** Bumped on every accepted update so a renderer can tell what to upload. */
  version: number;
}

export class SurfaceError extends Error {
  override name = "SurfaceError";
}

export class SurfaceRegistry {
  #surfaces = new Map<SurfaceId, Surface>();
  #volumes = new Map<VolumeId, Volume>();
  /** One counter for surfaces and volumes, so an ID names at most one of them. */
  #nextId = 1;
  #nextOwner = 1;

  /** Owner IDs are never reused within a session. */
  newOwner(): OwnerId {
    return this.#nextOwner++ as OwnerId;
  }

  create(owner: OwnerId, width: number, height: number): SurfaceId {
    const max = SURFACE_LIMITS.maxDimension;
    if (
      !Number.isInteger(width) || !Number.isInteger(height) || width < 1 || height < 1 || width > max || height > max
    ) {
      throw new SurfaceError(`surface size ${width}x${height} is outside 1..${max}`);
    }
    if (this.#surfaces.size >= SURFACE_LIMITS.maxSurfaces) throw new SurfaceError("too many surfaces");
    if (this.ownedBy(owner).length >= SURFACE_LIMITS.maxSurfacesPerOwner) {
      throw new SurfaceError("too many surfaces for this component");
    }
    // IDs are never reused within a session.
    const id = this.#nextId++ as SurfaceId;
    this.#surfaces.set(id, { id, owner, width, height, pixels: new Uint8Array(width * height * 4), version: 0 });
    return id;
  }

  update(owner: OwnerId, id: SurfaceId, rgba: Uint8Array) {
    const s = this.#owned(owner, id);
    const expected = s.width * s.height * 4;
    if (!(rgba instanceof Uint8Array) || rgba.byteLength !== expected) {
      throw new SurfaceError(`update must be exactly ${expected} bytes, got ${rgba?.byteLength}`);
    }
    // Copy: the guest's view aliases its linear memory, which it may reuse.
    s.pixels = rgba.slice();
    s.version++;
  }

  release(owner: OwnerId, id: SurfaceId) {
    this.#owned(owner, id);
    this.#surfaces.delete(id);
  }

  releaseOwner(owner: OwnerId) {
    for (const s of this.ownedBy(owner)) this.#surfaces.delete(s.id);
    for (const v of this.volumesOwnedBy(owner)) this.#volumes.delete(v.id);
  }

  get(id: SurfaceId): Surface | undefined {
    return this.#surfaces.get(id);
  }

  has(id: number): id is SurfaceId {
    return this.#surfaces.has(id as SurfaceId);
  }

  all(): Surface[] {
    return [...this.#surfaces.values()];
  }

  ownedBy(owner: OwnerId): Surface[] {
    return this.all().filter((s) => s.owner === owner);
  }

  #owned(owner: OwnerId, id: SurfaceId): Surface {
    const s = this.#surfaces.get(id);
    if (!s || s.owner !== owner) throw new SurfaceError("surface not owned by this component");
    return s;
  }

  createVolume(owner: OwnerId, size: Vec3): VolumeId {
    const max = VOLUME_LIMITS.maxSize;
    const sides = [size?.x, size?.y, size?.z];
    if (!sides.every((n) => typeof n === "number" && Number.isFinite(n) && n > 0 && n <= max)) {
      throw new SurfaceError(`volume size must be within 0..${max} m on every side`);
    }
    if (this.#volumes.size >= VOLUME_LIMITS.maxVolumes) throw new SurfaceError("too many volumes");
    if (this.volumesOwnedBy(owner).length >= VOLUME_LIMITS.maxVolumesPerOwner) {
      throw new SurfaceError("too many volumes for this component");
    }
    const id = this.#nextId++ as VolumeId;
    this.#volumes.set(id, {
      id,
      owner,
      size: { x: size.x, y: size.y, z: size.z },
      mesh: emptyMesh(),
      collider: { positions: new Float32Array(), indices: new Uint32Array() },
      version: 0,
    });
    return id;
  }

  updateVolume(owner: OwnerId, id: VolumeId, mesh: Mesh) {
    const v = this.#ownedVolume(owner, id);
    const vertices = checkTriangles(v.size, mesh?.positions, mesh?.indices, VOLUME_LIMITS.maxTriangles);
    if (!(mesh.normals instanceof Float32Array) || mesh.normals.length !== vertices * 3) {
      throw new SurfaceError("a mesh needs one normal per vertex");
    }
    if (!mesh.normals.every(Number.isFinite)) throw new SurfaceError("non-finite normal");
    if (!(mesh.colors instanceof Uint8Array) || mesh.colors.length !== vertices * 4) {
      throw new SurfaceError("a mesh needs one rgba color per vertex");
    }
    // Copy: the guest's views alias its linear memory, which it may reuse.
    v.mesh = {
      positions: mesh.positions.slice(),
      normals: mesh.normals.slice(),
      colors: mesh.colors.slice(),
      indices: mesh.indices.slice(),
    };
    v.version++;
  }

  setCollider(owner: OwnerId, id: VolumeId, collider: Collider) {
    const v = this.#ownedVolume(owner, id);
    checkTriangles(v.size, collider?.positions, collider?.indices, VOLUME_LIMITS.maxColliderTriangles);
    v.collider = { positions: collider.positions.slice(), indices: collider.indices.slice() };
  }

  releaseVolume(owner: OwnerId, id: VolumeId) {
    this.#ownedVolume(owner, id);
    this.#volumes.delete(id);
  }

  getVolume(id: VolumeId): Volume | undefined {
    return this.#volumes.get(id);
  }

  hasVolume(id: number): id is VolumeId {
    return this.#volumes.has(id as VolumeId);
  }

  volumes(): Volume[] {
    return [...this.#volumes.values()];
  }

  volumesOwnedBy(owner: OwnerId): Volume[] {
    return this.volumes().filter((v) => v.owner === owner);
  }

  #ownedVolume(owner: OwnerId, id: VolumeId): Volume {
    const v = this.#volumes.get(id);
    if (!v || v.owner !== owner) throw new SurfaceError("volume not owned by this component");
    return v;
  }
}

/**
 * Checks a triangle mesh against a volume's box: whole vertices and triangles, every
 * vertex finite and inside the box, every index naming a vertex. Returns the vertex count.
 */
function checkTriangles(size: Vec3, positions: unknown, indices: unknown, maxTriangles: number): number {
  if (!(positions instanceof Float32Array) || positions.length % 3 !== 0) {
    throw new SurfaceError("positions must be x, y, z per vertex");
  }
  if (!(indices instanceof Uint32Array) || indices.length % 3 !== 0) {
    throw new SurfaceError("indices must be three per triangle");
  }
  const vertices = positions.length / 3;
  if (vertices > VOLUME_LIMITS.maxVertices) throw new SurfaceError("too many vertices");
  if (indices.length / 3 > maxTriangles) throw new SurfaceError("too many triangles");
  const half = [size.x / 2 + BOX_SLACK, size.y / 2 + BOX_SLACK, size.z / 2 + BOX_SLACK];
  for (let i = 0; i < positions.length; i++) {
    // NaN fails this comparison too.
    if (!(Math.abs(positions[i]) <= half[i % 3])) throw new SurfaceError("vertex outside the volume's box");
  }
  for (const i of indices) if (i >= vertices) throw new SurfaceError("index past the last vertex");
  return vertices;
}

/**
 * Builds the `spatial:system/surfaces` import for one component instance. Each call
 * makes a fresh `Window` class, so a handle from one instance is not a valid
 * receiver for another instance's methods, and the registry checks ownership again.
 */
export function bindSurfaces(registry: SurfaceRegistry, owner: OwnerId) {
  class Window {
    #id: SurfaceId;
    constructor(width: number, height: number) {
      this.#id = registry.create(owner, width, height);
    }
    update(rgba: Uint8Array) {
      registry.update(owner, this.#id, rgba);
    }
    [Symbol.dispose]() {
      if (registry.has(this.#id)) registry.release(owner, this.#id);
    }
  }
  return { Window };
}

/**
 * Builds the `spatial:system/volumes` import for one component instance, with the same
 * per-instance class and second ownership check as `bindSurfaces`.
 */
export function bindVolumes(registry: SurfaceRegistry, owner: OwnerId) {
  class Volume {
    #id: VolumeId;
    constructor(size: Vec3) {
      this.#id = registry.createVolume(owner, size);
    }
    /** For the host's other bindings of this instance. Another instance's handle throws. */
    static idOf(volume: Volume): VolumeId {
      return volume.#id;
    }
    update(mesh: Mesh) {
      registry.updateVolume(owner, this.#id, mesh);
    }
    setCollider(collider: Collider) {
      registry.setCollider(owner, this.#id, collider);
    }
    [Symbol.dispose]() {
      if (registry.hasVolume(this.#id)) registry.releaseVolume(owner, this.#id);
    }
  }
  return { Volume };
}
