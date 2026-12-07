// Trusted surface registry. Owns every surface's pixels, enforces quotas, and hands each
// component instance its own `surfaces` import so it can reach only the surfaces it created.

export type SurfaceId = number & { readonly __brand: "SurfaceId" };
export type OwnerId = number & { readonly __brand: "OwnerId" };

export const SURFACE_LIMITS = {
  maxDimension: 1024,
  maxSurfacesPerOwner: 4,
  maxSurfaces: 16,
} as const;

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
    // Surface IDs are never reused within a session.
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
