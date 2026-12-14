// Pure geometry for drawing panels. No DOM or WebGL here, so it can be tested on its own.
import type { Plane, Quat, Ray, Screen, Vec3 } from "../runtime/types.ts";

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


/** The rotation whose matrix has these unit axes as its columns, dividing by the largest diagonal term. */
export function quatFromAxes(r: Vec3, u: Vec3, n: Vec3): Quat {
  const trace = r.x + u.y + n.z;
  if (trace > 0) {
    const s = Math.sqrt(trace + 1) * 2;
    return { x: (u.z - n.y) / s, y: (n.x - r.z) / s, z: (r.y - u.x) / s, w: s / 4 };
  }
  if (r.x > u.y && r.x > n.z) {
    const s = Math.sqrt(1 + r.x - u.y - n.z) * 2;
    return { x: s / 4, y: (u.x + r.y) / s, z: (n.x + r.z) / s, w: (u.z - n.y) / s };
  }
  if (u.y > n.z) {
    const s = Math.sqrt(1 + u.y - r.x - n.z) * 2;
    return { x: (u.x + r.y) / s, y: s / 4, z: (n.y + u.z) / s, w: (n.x - r.z) / s };
  }
  const s = Math.sqrt(1 + n.z - r.x - u.y) * 2;
  return { x: (n.x + r.z) / s, y: (n.y + u.z) / s, z: s / 4, w: (r.y - u.x) / s };
}

const KINDS: Record<string, Plane["kind"]> = { wall: "wall", floor: "floor", ceiling: "ceiling" };

/**
 * A room surface from WebXR plane detection, without its ID. `matrix` is the plane space's
 * pose: its +Y is the plane's normal and `polygon` lies in its x-z plane. The result is the
 * polygon's bounding rectangle, with width along the plane's x and height along its -z, so
 * it faces along the normal. The kind comes from the semantic label; an unlabelled
 * vertical plane is taken to be a wall.
 */
export function planeFromXR(
  matrix: Float32Array,
  polygon: { x: number; z: number }[],
  orientation: "horizontal" | "vertical" | undefined,
  label?: string,
): Omit<Plane, "id"> {
  const col = (i: number): Vec3 => ({ x: matrix[i * 4], y: matrix[i * 4 + 1], z: matrix[i * 4 + 2] });
  const [x, n, z] = [col(0), col(1), col(2)];
  const xs = polygon.map((p) => p.x);
  const zs = polygon.map((p) => p.z);
  const [x0, x1, z0, z1] = [Math.min(...xs), Math.max(...xs), Math.min(...zs), Math.max(...zs)];
  const [cx, cz] = [(x0 + x1) / 2, (z0 + z1) / 2];
  const kind = label !== undefined ? KINDS[label] ?? "other" : orientation === "vertical" ? "wall" : "other";
  return {
    kind,
    center: {
      x: matrix[12] + x.x * cx + z.x * cz,
      y: matrix[13] + x.y * cx + z.y * cz,
      z: matrix[14] + x.z * cx + z.z * cz,
    },
    orientation: quatFromAxes(x, { x: -z.x, y: -z.y, z: -z.z }, n),
    width: x1 - x0,
    height: z1 - z0,
  };
}

/** Vertical field of view of the page's camera, which sits at the origin looking down -Z. */
export const FOV_Y = Math.PI / 3;

/** Ray from the camera through a canvas pixel. */
export function pixelRay(x: number, y: number, width: number, height: number): Ray {
  const t = Math.tan(FOV_Y / 2);
  const nx = (2 * x) / width - 1;
  const ny = 1 - (2 * y) / height;
  return { origin: { x: 0, y: 0, z: 0 }, direction: { x: nx * t * (width / height), y: ny * t, z: -1 } };
}

/**
 * The canvas as a screen in reference space: the rectangle one metre in front of the camera
 * that the picture shows exactly, with its size in CSS pixels.
 */
export function canvasScreen(width: number, height: number): Screen {
  const h = 2 * Math.tan(FOV_Y / 2);
  return {
    center: { x: 0, y: 0, z: -1 },
    orientation: { x: 0, y: 0, z: 0, w: 1 },
    width: h * (width / height),
    height: h,
    pixelWidth: width,
    pixelHeight: height,
    eye: { x: 0, y: 0, z: 0 },
  };
}

/** The tracked-hand joints `fist` reads, by WebXR joint name. */
export const FIST_JOINTS = [
  "wrist",
  "middle-finger-phalanx-proximal",
  "ring-finger-phalanx-proximal",
  "pinky-finger-phalanx-proximal",
  "middle-finger-tip",
  "ring-finger-tip",
  "pinky-finger-tip",
] as const;
export type FistJoints = Record<(typeof FIST_JOINTS)[number], Vec3>;

const dist = (a: Vec3, b: Vec3) => Math.hypot(a.x - b.x, a.y - b.y, a.z - b.z);

/**
 * Whether a tracked hand is closed in a fist, for grabbing with the whole hand. Looks at the
 * middle, ring and little fingers only, so a pinch, which bends the index finger, is not a
 * fist. Each fingertip's distance from the wrist is compared with its knuckle's, which keeps
 * the test the same for small and large hands: an open finger reaches about twice as far as
 * its knuckle, a curled one about as far or less. A hand that `was` closed opens only past a
 * higher ratio than it closes at, so it does not flicker at the edge.
 */
export function fist(j: FistJoints, was: boolean): boolean {
  const ratio = (["middle", "ring", "pinky"] as const)
    .map((f) => dist(j[`${f}-finger-tip`], j.wrist) / dist(j[`${f}-finger-phalanx-proximal`], j.wrist))
    .reduce((a, b) => a + b) / 3;
  return ratio < (was ? 1.45 : 1.25);
}

/** Where a fist holds: the middle of the palm, between the wrist and the middle knuckle. */
export function palm(j: FistJoints): Vec3 {
  const a = j.wrist, b = j["middle-finger-phalanx-proximal"];
  return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2, z: (a.z + b.z) / 2 };
}
