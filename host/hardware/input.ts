// Orders raw input for one frame. Edges (down, up, cancel) keep their arrival order and
// come before the frame's pose samples, so a press and release between frames survive.
import type { Pose, Ray, SpatialEvent } from "../runtime/types.ts";

/** How long a pressed pointer waits for its tracking to come back before it is cancelled. */
export const GRACE_MS = 1500;

export class InputQueue {
  #edges: SpatialEvent[] = [];
  #samples = new Map<number, { ray: Ray; grip?: Pose }>();
  #pressed = new Set<number>();
  #known = new Set<number>();
  /** Pressed pointers whose tracking is lost, with the time it was lost. */
  #lost = new Map<number, number>();

  /** `grip` is where a hand or controller is and how it is turned; a mouse has none. */
  down(pointerId: number, ray?: Ray, grip?: Pose) {
    this.#known.add(pointerId);
    this.#pressed.add(pointerId);
    this.#edges.push({ pointerId, phase: "down", targetRay: ray, grip });
  }

  /** An up with no matching down (after a cancel, say) is stale and dropped. */
  up(pointerId: number, ray?: Ray, grip?: Pose) {
    if (!this.#pressed.delete(pointerId)) return;
    this.#edges.push({ pointerId, phase: "up", targetRay: ray, grip });
    // Nothing left to hold for a pointer that is not tracked: forget it after the release.
    if (this.#lost.has(pointerId)) this.remove(pointerId);
  }

  /** The pointer's pose this frame. Only the latest sample per pointer is kept. */
  sample(pointerId: number, ray: Ray, grip?: Pose) {
    this.#known.add(pointerId);
    this.#lost.delete(pointerId);
    this.#samples.set(pointerId, { ray, grip });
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
    const moves = [...this.#samples].map(([pointerId, { ray, grip }]): SpatialEvent => ({
      pointerId,
      phase: "move",
      targetRay: ray,
      grip,
    }));
    const events = [...this.#edges, ...moves];
    this.#edges = [];
    this.#samples.clear();
    return events;
  }
}
