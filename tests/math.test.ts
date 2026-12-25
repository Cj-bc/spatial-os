import { assert, assertAlmostEquals, assertEquals } from "@std/assert";
import {
  axes,
  canvasScreen,
  corners,
  LOOP,
  opaqueFirst,
  pixelRay,
  planeFromXR,
  quatFromAxes,
  STRIP,
} from "../host/hardware/math.ts";
import type { Quat, Vec3 } from "../host/runtime/types.ts";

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

// XR planes: the plane's own space has its normal along +Y and its polygon in the x-z plane.

/** Column-major pose with the given axes as columns and `at` as the translation. */
const pose = (x: Vec3, y: Vec3, z: Vec3, at: Vec3) =>
  new Float32Array([x.x, x.y, x.z, 0, y.x, y.y, y.z, 0, z.x, z.y, z.z, 0, at.x, at.y, at.z, 1]);
const rect = (x0: number, x1: number, z0: number, z1: number) => [
  { x: x0, z: z0 },
  { x: x1, z: z0 },
  { x: x1, z: z1 },
  { x: x0, z: z1 },
];
const normalOf = (q: Quat) => {
  const { right: r, up: u } = axes(q);
  return { x: r.y * u.z - r.z * u.y, y: r.z * u.x - r.x * u.z, z: r.x * u.y - r.y * u.x };
};

Deno.test("an XR wall becomes a plane centered on its polygon, facing along its normal", () => {
  // A wall 3 m ahead whose normal (its own +Y) points back at the viewer.
  const matrix = pose({ x: 1, y: 0, z: 0 }, { x: 0, y: 0, z: 1 }, { x: 0, y: -1, z: 0 }, { x: 0, y: 1, z: -3 });
  // Off-center along its own z, which runs downward here.
  const p = planeFromXR(matrix, rect(-2, 2, -1, 2), "vertical", "wall");
  assertEquals(p.kind, "wall");
  assertNear(p.center, { x: 0, y: 0.5, z: -3 }, "center");
  assert(Math.abs(p.width - 4) < 1e-6 && Math.abs(p.height - 3) < 1e-6, `${p.width} x ${p.height}`);
  assertNear(normalOf(p.orientation), { x: 0, y: 0, z: 1 }, "normal");
  assertNear(axes(p.orientation).right, { x: 1, y: 0, z: 0 }, "right");
  assert(Math.abs(Math.hypot(p.orientation.x, p.orientation.y, p.orientation.z, p.orientation.w) - 1) < 1e-6);
});

Deno.test("quatFromAxes gives back the axes it was built from, half turns included", () => {
  const v = (x: number, y: number, z: number) => ({ x, y, z });
  // No turn, then half turns about Y, X and Z: each takes a different branch.
  for (
    const [r, u] of [
      [v(1, 0, 0), v(0, 1, 0)],
      [v(-1, 0, 0), v(0, 1, 0)],
      [v(1, 0, 0), v(0, -1, 0)],
      [v(-1, 0, 0), v(0, -1, 0)],
      [v(0, 0, -1), v(0, 1, 0)],
    ]
  ) {
    const n = { x: r.y * u.z - r.z * u.y, y: r.z * u.x - r.x * u.z, z: r.x * u.y - r.y * u.x };
    const q = quatFromAxes(r, u, n);
    assertNear(axes(q).right, r, "right");
    assertNear(axes(q).up, u, "up");
  }
});

Deno.test("an XR floor faces up", () => {
  const matrix = pose({ x: 1, y: 0, z: 0 }, { x: 0, y: 1, z: 0 }, { x: 0, y: 0, z: 1 }, { x: 0, y: -1.5, z: 0 });
  const p = planeFromXR(matrix, rect(-1, 1, -2, 2), "horizontal", "floor");
  assertEquals(p.kind, "floor");
  assertNear(normalOf(p.orientation), { x: 0, y: 1, z: 0 }, "normal");
  assert(Math.abs(p.width - 2) < 1e-6 && Math.abs(p.height - 4) < 1e-6);
});

Deno.test("an XR plane keeps its polygon, counter-clockwise from the front and about its center", () => {
  const matrix = pose({ x: 1, y: 0, z: 0 }, { x: 0, y: 1, z: 0 }, { x: 0, y: 0, z: 1 }, { x: 5, y: 0, z: 5 });
  // An L with its corner at the origin. The plane's height runs along -z.
  const polygon = [[0, 0], [0, 4], [2, 4], [2, 2], [4, 2], [4, 0]].map(([x, z]) => ({ x, z }));
  const expected = [[-2, 2], [-2, -2], [0, -2], [0, 0], [2, 0], [2, 2]].map(([x, y]) => ({ x, y }));
  const p = planeFromXR(matrix, polygon, "horizontal", "table");
  assertEquals(p.outline, expected);
  assertEquals([p.center, p.width, p.height], [{ x: 7, y: 0, z: 7 }, 4, 4]);
  assertEquals(planeFromXR(matrix, polygon.toReversed(), "horizontal", "table").outline, expected);
});

Deno.test("XR plane kinds come from the semantic label, or failing that from the orientation", () => {
  const m = pose({ x: 1, y: 0, z: 0 }, { x: 0, y: 1, z: 0 }, { x: 0, y: 0, z: 1 }, { x: 0, y: 0, z: 0 });
  const kind = (o: "horizontal" | "vertical" | undefined, label?: string) =>
    planeFromXR(m, rect(0, 1, 0, 1), o, label).kind;
  assertEquals(kind("vertical", "wall"), "wall");
  assertEquals(kind("horizontal", "ceiling"), "ceiling");
  assertEquals(kind("vertical", "door"), "other", "a labelled door is not a wall");
  assertEquals(kind("vertical"), "wall", "an unlabelled vertical plane");
  assertEquals(kind("horizontal"), "other");
  assertEquals(kind(undefined), "other");
});

Deno.test("strip and loop orders cover the same four corners", () => {
  const key = (o: readonly (readonly [number, number])[]) => o.map((p) => p.join(",")).sort();
  assertEquals(key(STRIP), key(LOOP));
});

Deno.test("the canvas screen is the rectangle the camera's pixel rays cross one metre out", () => {
  const [w, h] = [390, 844];
  const s = canvasScreen(w, h);
  for (const [x, y] of [[0, 0], [w, h], [w / 4, (3 * h) / 4]]) {
    const { direction: d } = pixelRay(x, y, w, h);
    // The ray reaches the screen's plane (z = -1) where the screen puts pixel (x, y).
    const at = { x: d.x / -d.z, y: d.y / -d.z };
    assertAlmostEquals(at.x, s.center.x + (x / w - 0.5) * s.width, 1e-9);
    assertAlmostEquals(at.y, s.center.y + (0.5 - y / h) * s.height, 1e-9);
  }
  assertEquals([s.pixelWidth, s.pixelHeight], [w, h]);
});

Deno.test("see-through triangles of a mesh go after the opaque ones, each kept in order", () => {
  // Five vertices; vertex 3 is see-through, so the triangles that use it are too.
  const colors = new Uint8Array([
    ...[255, 0, 0, 255],
    ...[0, 255, 0, 255],
    ...[0, 0, 255, 255],
    ...[0, 0, 0, 100],
    ...[9, 9, 9, 255],
  ]);
  const indices = new Uint32Array([0, 1, 3, 0, 1, 2, 1, 3, 4, 2, 1, 4]);
  const { sorted, opaque } = opaqueFirst(indices, colors);
  assertEquals(opaque, 6);
  assertEquals([...sorted], [0, 1, 2, 2, 1, 4, 0, 1, 3, 1, 3, 4]);
  assertEquals(opaqueFirst(new Uint32Array(), new Uint8Array()).opaque, 0);
});
