// Pure geometry for hiding virtual content behind the user's hands. No DOM or WebGL here.
import type { Vec3 } from "../runtime/types.ts";

/** One tracked hand joint: where it is and how thick the hand is there. */
export interface Joint {
  position: Vec3;
  radius: number;
}

export interface Sphere {
  center: Vec3;
  radius: number;
}

/**
 * Joint pairs joined by flesh, as indices in WebXR joint order: wrist 0, thumb 1-4, then
 * index 5-9, middle 10-14, ring 15-19 and pinky 20-24, each from metacarpal to tip.
 */
// deno-fmt-ignore
export const BONES: readonly (readonly [number, number])[] = [
  // Each finger, wrist to tip.
  [0, 1], [1, 2], [2, 3], [3, 4],
  [0, 5], [5, 6], [6, 7], [7, 8], [8, 9],
  [0, 10], [10, 11], [11, 12], [12, 13], [13, 14],
  [0, 15], [15, 16], [16, 17], [17, 18], [18, 19],
  [0, 20], [20, 21], [21, 22], [22, 23], [23, 24],
  // The palm: thumb base to index base, then neighbouring fingers at the metacarpals and the knuckles.
  [1, 5],
  [5, 10], [10, 15], [15, 20],
  [6, 11], [11, 16], [16, 21],
];

/** Every sphere is this much bigger than the joint it stands for, so no sliver of panel shows at a hand's edge. */
export const MARGIN = 1.15;

/**
 * Spheres that together cover a hand. `input` has 25 entries in WebXR order; untracked ones
 * are undefined. A joint without a positive radius counts as untracked, since it has no size
 * to cover and a bone ending in it could not be filled with a finite number of spheres.
 */
export function handSpheres(input: readonly (Joint | undefined)[]): Sphere[] {
  const joints = input.map((j) => j && j.radius > 0 ? j : undefined);
  const spheres: Sphere[] = [];
  for (const j of joints) if (j) spheres.push({ center: j.position, radius: j.radius * MARGIN });
  for (const [i, k] of BONES) {
    const a = joints[i], b = joints[k];
    if (!a || !b) continue;
    const length = Math.hypot(b.position.x - a.position.x, b.position.y - a.position.y, b.position.z - a.position.z);
    // Neighbours no further apart than the thinner end's radius overlap enough to leave no gap at the skin.
    const steps = Math.ceil(length / Math.min(a.radius, b.radius));
    for (let s = 1; s < steps; s++) {
      const t = s / steps;
      spheres.push({
        center: {
          x: a.position.x + (b.position.x - a.position.x) * t,
          y: a.position.y + (b.position.y - a.position.y) * t,
          z: a.position.z + (b.position.z - a.position.z) * t,
        },
        radius: (a.radius + (b.radius - a.radius) * t) * MARGIN,
      });
    }
  }
  return spheres;
}
