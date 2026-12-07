import { assert, assertEquals } from "@std/assert";
import { axes, corners, LOOP, STRIP } from "../host/hardware/math.ts";
import type { Vec3 } from "../host/runtime/types.ts";

const IDENTITY = { x: 0, y: 0, z: 0, w: 1 };
const QUARTER_TURN_ABOUT_Y = { x: 0, y: Math.SQRT1_2, z: 0, w: Math.SQRT1_2 };

function assertNear(actual: Vec3, expected: Vec3, message = "") {
  const ok = Math.abs(actual.x - expected.x) < 1e-6 && Math.abs(actual.y - expected.y) < 1e-6 &&
    Math.abs(actual.z - expected.z) < 1e-6;
  assert(ok, `${message} expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
}

const point = (flat: number[], i: number): Vec3 => ({ x: flat[i * 3], y: flat[i * 3 + 1], z: flat[i * 3 + 2] });

Deno.test("no rotation leaves width along +X and height along +Y", () => {
  const { right, up } = axes(IDENTITY);
  assertNear(right, { x: 1, y: 0, z: 0 });
  assertNear(up, { x: 0, y: 1, z: 0 });
});

Deno.test("a quarter turn about Y swings the width axis to -Z and keeps height up", () => {
  const { right, up } = axes(QUARTER_TURN_ABOUT_Y);
  assertNear(right, { x: 0, y: 0, z: -1 });
  assertNear(up, { x: 0, y: 1, z: 0 });
});

Deno.test("corners of an unturned panel sit at its four corners, in strip order", () => {
  const c = corners({ x: 1, y: 2, z: -3 }, IDENTITY, 4, 2);
  assertEquals(c.length, 12);
  assertNear(point(c, 0), { x: -1, y: 1, z: -3 }, "bottom-left");
  assertNear(point(c, 1), { x: 3, y: 1, z: -3 }, "bottom-right");
  assertNear(point(c, 2), { x: -1, y: 3, z: -3 }, "top-left");
  assertNear(point(c, 3), { x: 3, y: 3, z: -3 }, "top-right");
});

Deno.test("corners of a turned panel are turned about its center, not the origin", () => {
  const c = corners({ x: 1, y: 2, z: -3 }, QUARTER_TURN_ABOUT_Y, 4, 2);
  // Width now runs along -Z: bottom-left is at +Z of the center, bottom-right at -Z.
  assertNear(point(c, 0), { x: 1, y: 1, z: -1 }, "bottom-left");
  assertNear(point(c, 1), { x: 1, y: 1, z: -5 }, "bottom-right");
  assertNear(point(c, 3), { x: 1, y: 3, z: -5 }, "top-right");
});

Deno.test("grow pushes every edge out in the panel's own plane", () => {
  const c = corners({ x: 0, y: 0, z: -2 }, QUARTER_TURN_ABOUT_Y, 2, 2, LOOP, 0.5);
  assertEquals(c.length, 12);
  assertNear(point(c, 0), { x: 0, y: -1.5, z: -0.5 }, "bottom-left");
  assertNear(point(c, 2), { x: 0, y: 1.5, z: -3.5 }, "top-right");
});

Deno.test("strip and loop orders cover the same four corners", () => {
  const key = (o: readonly (readonly [number, number])[]) => o.map((p) => p.join(",")).sort();
  assertEquals(key(STRIP), key(LOOP));
});
