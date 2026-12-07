// Pure geometry for drawing panels. No DOM or WebGL here, so it can be tested on its own.
import type { Quat, Vec3 } from "../runtime/types.ts";

/** A panel's width and height directions in reference space, from its orientation. */
export function axes(q: Quat): { right: Vec3; up: Vec3 } {
  const rotate = (v: Vec3): Vec3 => {
    // v + 2 * cross(q.xyz, cross(q.xyz, v) + w * v)
    const cx = q.y * v.z - q.z * v.y + q.w * v.x;
    const cy = q.z * v.x - q.x * v.z + q.w * v.y;
    const cz = q.x * v.y - q.y * v.x + q.w * v.z;
    return {
      x: v.x + 2 * (q.y * cz - q.z * cy),
      y: v.y + 2 * (q.z * cx - q.x * cz),
      z: v.z + 2 * (q.x * cy - q.y * cx),
    };
  };
  return { right: rotate({ x: 1, y: 0, z: 0 }), up: rotate({ x: 0, y: 1, z: 0 }) };
}

export type Corner = readonly [number, number];
/** Triangle-strip order: bottom-left, bottom-right, top-left, top-right. */
export const STRIP: readonly Corner[] = [[-1, -1], [1, -1], [-1, 1], [1, 1]];
/** Outline order, going around the edge. */
export const LOOP: readonly Corner[] = [[-1, -1], [1, -1], [1, 1], [-1, 1]];

/**
 * The corners of a `w` by `h` panel at `center`, turned by `q`, as flat x y z triples.
 * `grow` pushes every edge out by that many metres.
 */
export function corners(center: Vec3, q: Quat, w: number, h: number, order: readonly Corner[] = STRIP, grow = 0) {
  const { right: r, up: u } = axes(q);
  return order.flatMap(([x, y]) => {
    const a = x * (w / 2 + grow);
    const b = y * (h / 2 + grow);
    return [center.x + r.x * a + u.x * b, center.y + r.y * a + u.y * b, center.z + r.z * a + u.z * b];
  });
}
