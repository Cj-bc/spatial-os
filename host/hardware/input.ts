// Orders raw input for one frame. Edges (down, up, cancel) keep their arrival order and
// come before the frame's pose samples, so a press and release between frames survive.
import type { Ray, SpatialEvent, Vec3 } from "../runtime/types.ts";

/**
 * A pointer's pose: its ray, and where its hand grabs if the backend tracks a hand. A pointer
 * for grabbing with the whole hand has a hand and no ray.
 */
export interface PointerPose {
  ray?: Ray;
  hand?: Vec3;
}

/** How long a pressed pointer waits for its tracking to come back before it is cancelled. */
export const GRACE_MS = 1500;

export class InputQueue {
  #edges: SpatialEvent[] = [];
  #samples = new Map<number, PointerPose>();
  #pressed = new Set<number>();
  #known = new Set<number>();
  /** Pressed pointers whose tracking is lost, with the time it was lost. */
  #lost = new Map<number, number>();

  down(pointerId: number, ray?: Ray, hand?: Vec3) {
    this.#known.add(pointerId);
    this.#pressed.add(pointerId);
    this.#edges.push({ pointerId, phase: "down", targetRay: ray, hand });
  }

  /** An up with no matching down (after a cancel, say) is stale and dropped. */
  up(pointerId: number, ray?: Ray, hand?: Vec3) {
    if (!this.#pressed.delete(pointerId)) return;
    this.#edges.push({ pointerId, phase: "up", targetRay: ray, hand });
    // Nothing left to hold for a pointer that is not tracked: forget it after the release.
    if (this.#lost.has(pointerId)) this.remove(pointerId);
  }

  /** The pointer's pose this frame. Only the latest sample per pointer is kept. */
  sample(pointerId: number, ray: Ray | undefined, hand?: Vec3) {
    this.#known.add(pointerId);
    this.#lost.delete(pointerId);
    this.#samples.set(pointerId, { ray, hand });
  }

  /**
   * Tracking lost (a hand left the cameras' view, say). A pressed pointer is held at its last
   * pose until tracking returns or `GRACE_MS` passes; an unpressed one has nothing to hold.
   */
  lose(pointerId: number, now: number) {
    if (this.#pressed.has(pointerId)) this.#lost.set(pointerId, this.#lost.get(pointerId) ?? now);
    else this.remove(pointerId);
  }

  /** Cancels the pointers that have been lost for the whole grace period. */
  expire(now: number) {
    for (const [id, since] of this.#lost) {
      if (now - since >= GRACE_MS) this.remove(id);
    }
  }

  /** Source removed for good: cancel any press and forget the pointer. */
  remove(pointerId: number) {
    if (!this.#known.delete(pointerId)) return;
    this.#pressed.delete(pointerId);
    this.#lost.delete(pointerId);
    this.#samples.delete(pointerId);
    this.#edges.push({ pointerId, phase: "cancel" });
  }

  removeAll() {
    for (const id of [...this.#known]) this.remove(id);
  }

  drain(): SpatialEvent[] {
    const moves = [...this.#samples].map(([pointerId, { ray, hand }]): SpatialEvent => ({
      pointerId,
      phase: "move",
      targetRay: ray,
      hand,
    }));
    const events = [...this.#edges, ...moves];
    this.#edges = [];
    this.#samples.clear();
    return events;
  }
}
