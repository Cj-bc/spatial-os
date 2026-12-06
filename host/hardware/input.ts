// Orders raw input for one frame. Edges (down, up, cancel) keep their arrival order and
// come before the frame's pose samples, so a press and release between frames survive.
import type { Ray, SpatialEvent } from "../runtime/types.ts";

export class InputQueue {
  #edges: SpatialEvent[] = [];
  #samples = new Map<number, Ray>();
  #pressed = new Set<number>();
  #known = new Set<number>();

  down(pointerId: number, ray?: Ray) {
    this.#known.add(pointerId);
    this.#pressed.add(pointerId);
    this.#edges.push({ pointerId, phase: "down", targetRay: ray });
  }

  /** An up with no matching down (after a cancel, say) is stale and dropped. */
  up(pointerId: number, ray?: Ray) {
    if (!this.#pressed.delete(pointerId)) return;
    this.#edges.push({ pointerId, phase: "up", targetRay: ray });
  }

  /** The pointer's pose this frame. Only the latest sample per pointer is kept. */
  sample(pointerId: number, ray: Ray) {
    this.#known.add(pointerId);
    this.#samples.set(pointerId, ray);
  }

  /** Source removed or tracking lost: cancel any press and forget the pointer. */
  remove(pointerId: number) {
    if (!this.#known.delete(pointerId)) return;
    this.#pressed.delete(pointerId);
    this.#samples.delete(pointerId);
    this.#edges.push({ pointerId, phase: "cancel" });
  }

  removeAll() {
    for (const id of [...this.#known]) this.remove(id);
  }

  drain(): SpatialEvent[] {
    const moves = [...this.#samples].map(([pointerId, ray]): SpatialEvent => ({
      pointerId,
      phase: "move",
      targetRay: ray,
    }));
    const events = [...this.#edges, ...moves];
    this.#edges = [];
    this.#samples.clear();
    return events;
  }
}
