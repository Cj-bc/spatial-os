// What is saved for each room, and where it is kept. The interface is async so that
// IndexedDB can sit behind it later (#23); `MemoryRoomStore` is the first implementation
// and keeps everything until the page is closed.
import type { AppWorld } from "../runtime/host.ts";
import type { Quat, Vec3 } from "../runtime/types.ts";

/** Names a saved room. Chosen by whoever saves the room first; never reused for another. */
export type RoomId = string;

/**
 * What a room is recognised by. Only the walls, floor and ceiling, in the room's own
 * coordinates; furniture is left out because it moves. Matching (#11) derives what it
 * needs from these planes, so a change to the matching does not change what is saved.
 */
export interface RoomFeatures {
  planes: RoomPlane[];
}

/**
 * A wall, floor or ceiling as saved. Unlike `Plane` it has no `id`, because plane IDs
 * are numbered afresh in each session and mean nothing once the page is closed.
 */
export interface RoomPlane {
  kind: "wall" | "floor" | "ceiling";
  center: Vec3;
  orientation: Quat;
  width: number;
  height: number;
}

/** An app that was running in the room, to be launched again when the room comes back. */
export interface SavedApp {
  /** The app instance's ID that stays the same across sessions (#15), not its `OwnerId`. */
  appId: string;
  /** The built-in app to launch, as passed to `Host.launch`. */
  name: string;
  world: AppWorld;
  /** What the app handed over when it was saved (#18), or null if it keeps no state. */
  state: Uint8Array | null;
}

export interface SavedRoom {
  id: RoomId;
  /** Shown when choosing a room by hand (#22). */
  name: string;
  /** Milliseconds since the Unix epoch, when the room was last saved. */
  savedAt: number;
  features: RoomFeatures;
  /** The persistent anchor's handle (#12), or null where the browser cannot keep one. */
  anchorHandle: string | null;
  /**
   * Panel and volume placement, by compositor name (#16). Each compositor writes its own
   * format, which the host does not read, and gets back only what it wrote itself.
   */
  layouts: Record<string, Uint8Array>;
  apps: SavedApp[];
}

/** Enough to list the saved rooms without reading every one in full. */
export interface RoomSummary {
  id: RoomId;
  name: string;
  savedAt: number;
}

export interface RoomStore {
  /** The room saved under `id`, or undefined if there is none. */
  get(id: RoomId): Promise<SavedRoom | undefined>;
  /** Saves the room under its `id`, replacing whatever was there. */
  put(room: SavedRoom): Promise<void>;
  /** Every saved room, most recently saved first. */
  list(): Promise<RoomSummary[]>;
  /** Removes the room. Resolves to false if there was none. */
  delete(id: RoomId): Promise<boolean>;
}

export class RoomStoreError extends Error {}

/**
 * Keeps rooms in memory. Rooms are copied on the way in and out, as a real store would,
 * so changing a room after `put` or after `get` does not change what is saved.
 */
export class MemoryRoomStore implements RoomStore {
  #rooms = new Map<RoomId, SavedRoom>();

  get(id: RoomId): Promise<SavedRoom | undefined> {
    const room = this.#rooms.get(id);
    return Promise.resolve(room && structuredClone(room));
  }

  put(room: SavedRoom): Promise<void> {
    try {
      checkRoom(room);
    } catch (e) {
      return Promise.reject(e);
    }
    this.#rooms.set(room.id, structuredClone(room));
    return Promise.resolve();
  }

  list(): Promise<RoomSummary[]> {
    const rooms = [...this.#rooms.values()]
      .map(({ id, name, savedAt }) => ({ id, name, savedAt }))
      .sort((a, b) => b.savedAt - a.savedAt);
    return Promise.resolve(rooms);
  }

  delete(id: RoomId): Promise<boolean> {
    return Promise.resolve(this.#rooms.delete(id));
  }
}

/** Rejects a room that could not be read back sensibly. Shared by every store. */
export function checkRoom(room: SavedRoom): void {
  if (typeof room.id !== "string" || room.id === "") throw new RoomStoreError("room id must be a non-empty string");
  if (!Number.isFinite(room.savedAt)) throw new RoomStoreError(`room ${room.id}: savedAt must be finite`);
  for (const plane of room.features.planes) {
    if (!(["wall", "floor", "ceiling"] as unknown[]).includes(plane.kind)) {
      throw new RoomStoreError(`room ${room.id}: only walls, floors and ceilings are saved, not ${plane.kind}`);
    }
  }
  const ids = new Set<string>();
  for (const app of room.apps) {
    if (app.appId === "") throw new RoomStoreError(`room ${room.id}: app id must be non-empty`);
    if (ids.has(app.appId)) throw new RoomStoreError(`room ${room.id}: app id ${app.appId} appears twice`);
    ids.add(app.appId);
  }
}
