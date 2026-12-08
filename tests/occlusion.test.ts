import { assert, assertAlmostEquals, assertEquals } from "@std/assert";
import { handSpheres, type Joint, MARGIN, type Sphere } from "../host/hardware/occlusion.ts";
import type { Vec3 } from "../host/runtime/types.ts";

const JOINTS = 25;

/** A hand with only the given joints tracked. */
function hand(present: Record<number, Joint>): (Joint | undefined)[] {
  return Array.from({ length: JOINTS }, (_, i) => present[i]);
}

const distance = (a: Vec3, b: Vec3) => Math.hypot(a.x - b.x, a.y - b.y, a.z - b.z);
const covered = (spheres: Sphere[], p: Vec3) => spheres.some((s) => distance(s.center, p) <= s.radius + 1e-9);
const lerp = (a: number, b: number, t: number) => a + (b - a) * t;

/**
 * Points on the axis between two joints and on the skin around it, the skin's distance from
 * the axis going from one joint's radius to the other's. The joints must share a z.
 */
function flesh(a: Joint, b: Joint): Vec3[] {
  const dx = b.position.x - a.position.x, dy = b.position.y - a.position.y;
  const length = Math.hypot(dx, dy);
  // Across the bone within its z plane, and along Z.
  const sides: Vec3[] = [{ x: -dy / length, y: dx / length, z: 0 }, { x: 0, y: 0, z: 1 }];
  const points: Vec3[] = [];
  for (let i = 0; i <= 100; i++) {
    const t = i / 100;
    const r = lerp(a.radius, b.radius, t);
    const c = {
      x: lerp(a.position.x, b.position.x, t),
      y: lerp(a.position.y, b.position.y, t),
      z: lerp(a.position.z, b.position.z, t),
    };
    points.push(c);
    for (const n of sides) {
      for (const k of [r, -r]) points.push({ x: c.x + n.x * k, y: c.y + n.y * k, z: c.z + n.z * k });
    }
  }
  return points;
}

function assertCovered(spheres: Sphere[], joints: (Joint | undefined)[], pairs: readonly [number, number][]) {
  for (const [i, k] of pairs) {
    for (const p of flesh(joints[i]!, joints[k]!)) {
      assert(covered(spheres, p), `${i}-${k} uncovered at ${JSON.stringify(p)}`);
    }
  }
}

/**
 * A flat open hand in the z = -0.4 plane: each finger a column of joints 3 cm apart going up
 * from above the wrist, the columns 3 cm apart. Finger 0 is the thumb.
 */
function openHand(): Joint[] {
  const joints: Joint[] = [{ position: { x: 0.06, y: 1, z: -0.4 }, radius: 0.02 }];
  for (let finger = 0; finger < 5; finger++) {
    for (let j = 0; j < (finger === 0 ? 4 : 5); j++) {
      joints.push({ position: { x: finger * 0.03, y: 1.03 + j * 0.03, z: -0.4 }, radius: 0.012 - j * 0.001 });
    }
  }
  return joints;
}

Deno.test("a lone joint yields one sphere at it, of its radius times the margin", () => {
  const spheres = handSpheres(hand({ 7: { position: { x: 0.1, y: 1.2, z: -0.3 }, radius: 0.01 } }));
  assertEquals(spheres.length, 1);
  assertEquals(spheres[0].center, { x: 0.1, y: 1.2, z: -0.3 });
  assertAlmostEquals(spheres[0].radius, 0.01 * MARGIN);
});

Deno.test("every point of the flesh along a bone between two tracked joints is inside some sphere", () => {
  const joints = hand({
    0: { position: { x: 0, y: 1, z: -0.4 }, radius: 0.02 },
    1: { position: { x: 0.1, y: 1, z: -0.4 }, radius: 0.008 },
  });
  assertCovered(handSpheres(joints), joints, [[0, 1]]);
});

Deno.test("a tracked hand is covered along every finger from the wrist to the tip", () => {
  const joints = openHand();
  // deno-fmt-ignore
  assertCovered(handSpheres(joints), joints, [
    [0, 1], [1, 2], [2, 3], [3, 4],
    [0, 5], [5, 6], [6, 7], [7, 8], [8, 9],
    [0, 10], [10, 11], [11, 12], [12, 13], [13, 14],
    [0, 15], [15, 16], [16, 17], [17, 18], [18, 19],
    [0, 20], [20, 21], [21, 22], [22, 23], [23, 24],
  ]);
});

Deno.test("a tracked hand's palm is covered between the thumb and index bases and between neighbouring fingers' metacarpals and knuckles", () => {
  const joints = openHand();
  // deno-fmt-ignore
  assertCovered(handSpheres(joints), joints, [
    [1, 5],
    [5, 10], [10, 15], [15, 20],
    [6, 11], [11, 16], [16, 21],
  ]);
});

Deno.test("a bone with an untracked end yields no spheres between its joints", () => {
  const wrist = { position: { x: 0, y: 1, z: -0.4 }, radius: 0.02 };
  const thumbProximal = { position: { x: 0.1, y: 1, z: -0.4 }, radius: 0.008 };
  // Joint 1, the thumb metacarpal that joins these two, is not tracked.
  const spheres = handSpheres(hand({ 0: wrist, 2: thumbProximal }));
  for (const s of spheres) {
    assert(s.center === wrist.position || s.center === thumbProximal.position, `fill at ${JSON.stringify(s.center)}`);
  }
});

Deno.test("a joint of zero radius is treated as untracked", () => {
  const wrist = { position: { x: 0, y: 1, z: -0.4 }, radius: 0.02 };
  const spheres = handSpheres(hand({ 0: wrist, 1: { position: { x: 0.1, y: 1, z: -0.4 }, radius: 0 } }));
  assertEquals(spheres, [{ center: wrist.position, radius: 0.02 * MARGIN }]);
});
