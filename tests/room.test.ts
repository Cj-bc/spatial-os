// What `room-app` components get: the surfaces near their volume, and a call every frame.
// The host tests use an app written here instead of a built component, and so does the
// compositor, so that they can put the volume wherever a test needs it.
import { assert, assertAlmostEquals, assertEquals, assertRejects, assertThrows } from "@std/assert";
import { type CompositorModule, Host, type RoomAppModule, type VolumeAppModule } from "../host/runtime/host.ts";
import {
  bindRoom,
  clipToBox,
  convexPieces,
  type Point,
  Room,
  ROOM_LIMITS,
  type RoomPlane,
  type RoomSurface,
} from "../host/runtime/room.ts";
import type { Quat, Vec3, VolumePlacement } from "../host/runtime/types.ts";
import { bindVolumes, SurfaceRegistry } from "../host/surfaces/registry.ts";

const v = (x: number, y: number, z: number): Vec3 => ({ x, y, z });
const IDENTITY: Quat = { x: 0, y: 0, z: 0, w: 1 };
const about = (axis: "x" | "y", degrees: number): Quat => {
  const half = (degrees * Math.PI) / 360;
  return { ...IDENTITY, [axis]: Math.sin(half), w: Math.cos(half) };
};
/** A level surface facing up: its height runs away from the viewer, along -Z. */
const LEVEL = about("x", -90);

const floor = (y: number, more: Partial<RoomPlane> = {}): RoomPlane => ({
  id: 1,
  kind: "floor",
  center: v(0, y, 0),
  orientation: LEVEL,
  width: 10,
  height: 10,
  ...more,
});

function assertNear(actual: Vec3, expected: Vec3, message = "") {
  for (const k of ["x", "y", "z"] as const) assertAlmostEquals(actual[k], expected[k], 1e-5, `${message} ${k}`);
}

const vertices = ({ positions }: RoomSurface): Vec3[] =>
  Array.from(
    { length: positions.length / 3 },
    (_, i) => v(positions[i * 3], positions[i * 3 + 1], positions[i * 3 + 2]),
  );

/** The summed area of a surface's triangles, each counted along `up`: negative if it faces away. */
function areaFacing(s: RoomSurface, up: Vec3): number {
  const p = vertices(s);
  let sum = 0;
  for (let i = 0; i < s.indices.length; i += 3) {
    const [a, b, c] = [p[s.indices[i]], p[s.indices[i + 1]], p[s.indices[i + 2]]];
    const [u, w] = [v(b.x - a.x, b.y - a.y, b.z - a.z), v(c.x - a.x, c.y - a.y, c.z - a.z)];
    sum += ((u.y * w.z - u.z * w.y) * up.x + (u.z * w.x - u.x * w.z) * up.y + (u.x * w.y - u.y * w.x) * up.z) / 2;
  }
  return sum;
}

const area = (p: readonly Point[]) =>
  p.reduce((sum, a, i) => sum + a.x * p[(i + 1) % p.length].y - a.y * p[(i + 1) % p.length].x, 0) / 2;

const L_SHAPE: Point[] = [
  { x: -1, y: -1 },
  { x: 1, y: -1 },
  { x: 1, y: 0 },
  { x: 0, y: 0 },
  { x: 0, y: 1 },
  { x: -1, y: 1 },
];

Deno.test("a convex outline stays whole and any other is cut into triangles of the same area", () => {
  const square = [{ x: 0, y: 0 }, { x: 1, y: 0 }, { x: 1, y: 1 }, { x: 0, y: 1 }];
  assertEquals(convexPieces(square), [square]);
  const pieces = convexPieces(L_SHAPE);
  assert(pieces.every((p) => p.length === 3 && area(p) > 0));
  assertAlmostEquals(pieces.reduce((sum, p) => sum + area(p), 0), 3, 1e-9);
  assertEquals(convexPieces(square.slice(0, 2)), []);
});

Deno.test("clipping keeps what is inside the box, cuts what crosses it and drops what is outside", () => {
  const half = v(1, 1, 1);
  const inside = [v(0, 0, 0), v(0.5, 0, 0), v(0, 0.5, 0)];
  assertEquals(clipToBox(inside, half), inside);
  assertEquals(clipToBox(inside.map((p) => v(p.x + 3, p.y, p.z)), half), []);
  const large = clipToBox([v(-9, 0, -9), v(9, 0, -9), v(9, 0, 9), v(-9, 0, 9)], half);
  assertEquals(large.length, 4);
  assert(large.every((p) => Math.abs(p.x) === 1 && p.y === 0 && Math.abs(p.z) === 1));
});

const placed = (volumeId: number, more: Partial<VolumePlacement> = {}): VolumePlacement => ({
  volumeId,
  center: v(0, 0, 0),
  orientation: IDENTITY,
  scale: 1,
  support: "floating",
  ...more,
});

/** One app's `Scan` class and a volume of 1 m to scan around. */
function setUp(size = v(1, 1, 1)) {
  const room = new Room();
  const registry = new SurfaceRegistry();
  const owner = registry.newOwner();
  const { Volume } = bindVolumes(registry, owner);
  const { Scan } = bindRoom(room, registry, owner, Volume);
  const volume = new Volume(size);
  return { room, registry, owner, Volume, Scan, volume, id: Volume.idOf(volume) as number };
}

Deno.test("a scan holds the surfaces within reach of the volume, cut off there and in its own coordinates", () => {
  const { room, Scan, volume, id } = setUp();
  const wall: RoomPlane = { id: 2, kind: "wall", center: v(3, 1, -5), orientation: IDENTITY, width: 4, height: 3 };
  room.update([floor(-0.2), wall], [placed(id, { center: v(3, 0.5, -2) })]);

  const scan = Scan.take(volume, 0.25)!;
  const [only, ...rest] = scan.surfaces();
  assertEquals(rest, [], "the wall is 3 m behind, out of reach");
  assertEquals(only.kind, "floor");
  // The floor is 0.7 m under the volume's center, and the scan ends 0.75 m from it.
  assert(vertices(only).every((p) => Math.abs(p.y + 0.7) < 1e-6));
  assertAlmostEquals(areaFacing(only, v(0, 1, 0)), 1.5 * 1.5, 1e-5, "facing up, and as wide as the scanned space");

  assertEquals(Scan.take(volume, 0.1)!.surfaces(), [], "a shorter reach does not get to the floor");
  assertEquals(Scan.take(volume, 2)!.surfaces().length, 1, "2 m still ends short of the wall");
});

Deno.test("a surface keeps its outline: nothing is found where an L-shaped floor is missing", () => {
  const { room, Scan, volume, id } = setUp(v(0.2, 0.2, 0.2));
  const planes = [floor(0, { outline: L_SHAPE, width: 2, height: 2 })];
  // Height runs along -Z, so the missing corner is at +X, -Z.
  room.update(planes, [placed(id, { center: v(0.5, 0, -0.5) })]);
  assertEquals(Scan.take(volume, 0)!.surfaces(), []);
  room.update(planes, [placed(id, { center: v(-0.5, 0, -0.5) })]);
  assertAlmostEquals(areaFacing(Scan.take(volume, 0)!.surfaces()[0], v(0, 1, 0)), 0.04, 1e-6);
});

Deno.test("scan coordinates stay put, upright and in metres while the volume moves", () => {
  const { room, Scan, volume, id } = setUp();
  const planes = [floor(-0.5)];
  // Turned a quarter turn, so the volume's front (+Z) faces +X, and drawn twice as large.
  const start = placed(id, { center: v(1, 0, 0), orientation: about("y", 90), scale: 2 });
  room.update(planes, [start]);
  const scan = Scan.take(volume, 0.5)!;
  assertNear(scan.standing().position, v(0, 0, 0));
  assertNear(scan.standing().orientation, v(0, 0, 0), "unturned");
  assertEquals(scan.standing().scale, 2);
  const before = scan.surfaces()[0].positions.slice();
  assert(vertices(scan.surfaces()[0]).every((p) => Math.abs(p.y + 0.5) < 1e-6), "metres, not the volume's units");

  // 0.3 m along the room's +X is 0.3 m toward the scan's front.
  room.update(planes, [{ ...start, center: v(1.3, 0, 0), orientation: about("y", 180) }]);
  assertNear(scan.standing().position, v(0, 0, 0.3));
  assertAlmostEquals(scan.standing().orientation.y, Math.SQRT1_2, 1e-6, "turned a quarter turn since");
  assertEquals(scan.surfaces()[0].positions, before);
  assertEquals(scan.stale(), false, "still within the scanned space");

  room.update(planes, []);
  assertNear(scan.standing().position, v(0, 0, 0.3), "a volume that is not shown keeps its last place");
});

Deno.test("a tilted volume's scan is upright, with the tilt left to the standing", () => {
  const { room, Scan, volume, id } = setUp();
  room.update([floor(-0.5)], [placed(id, { orientation: about("x", 30) })]);
  const scan = Scan.take(volume, 0.1)!;
  assert(vertices(scan.surfaces()[0]).every((p) => Math.abs(p.y + 0.5) < 1e-6), "the floor is level");
  assertAlmostEquals(scan.standing().orientation.x, Math.sin(Math.PI / 12), 1e-6);
});

Deno.test("a scan goes stale when the room changes or the volume leaves it, but not from noise", () => {
  const { room, Scan, volume, id } = setUp();
  const at = (x: number, scale = 1) => [placed(id, { center: v(x, 0, 0), scale })];
  room.update([floor(-0.5)], at(0));
  const scan = Scan.take(volume, 0.2)!;
  assertEquals(scan.stale(), false);
  room.update([floor(-0.51)], at(0.19));
  assertEquals(scan.stale(), false, "a centimetre is tracking noise, and 19 cm is within reach");
  room.update([floor(-0.51)], at(0.21));
  assertEquals(scan.stale(), true, "past the reach");
  room.update([floor(-0.51)], at(0, 1.5));
  assertEquals(scan.stale(), true, "grown past the reach");
  room.update([floor(-0.51)], at(0));
  assertEquals(scan.stale(), false, "and back");
  room.update([floor(-0.53)], at(0));
  assertEquals(scan.stale(), true, "slow drift adds up to a change");

  const next = Scan.take(volume, 0.2)!;
  room.update([], at(0));
  assertEquals(next.stale(), true, "a surface went away");
  assertEquals(next.surfaces().length, 1, "the scan itself never changes");
});

Deno.test("scans are refused for bad reaches, other apps' volumes and past the quota", () => {
  const { room, registry, Scan, volume, id } = setUp();
  assertEquals(Scan.take(volume, 0), undefined, "not placed yet");
  room.update([], [placed(id)]);
  for (const reach of [-0.1, ROOM_LIMITS.maxReach + 0.01, NaN]) {
    assertThrows(() => Scan.take(volume, reach), Error, "reach");
  }
  const other = bindVolumes(registry, registry.newOwner()).Volume;
  assertThrows(() => Scan.take(new other(v(1, 1, 1)), 0), TypeError);

  const scans = Array.from({ length: ROOM_LIMITS.maxScansPerOwner }, () => Scan.take(volume, 0)!);
  assertThrows(() => Scan.take(volume, 0), Error, "too many scans");
  scans[0][Symbol.dispose]();
  scans[0][Symbol.dispose]();
  assert(Scan.take(volume, 0));
  assertThrows(() => Scan.take(volume, 0), Error, "too many scans", "dropping one twice frees one");
});

type Hooks = Partial<{ onFrame(elapsed: number): void; onVolumePointer(): void }>;
type Imports = Parameters<RoomAppModule["instantiate"]>[1];

/** A room app made of `hooks`, with one volume of 1 m. `seen` gets the imports and the volume. */
function fakeApp(hooks: Hooks, seen: { imports?: Imports; volume?: unknown } = {}): RoomAppModule {
  return {
    instantiate: (_load, imports) => {
      seen.imports = imports;
      return Promise.resolve({
        application: {
          init: () => void (seen.volume = new imports["spatial:system/volumes"].Volume(v(1, 1, 1))),
          onPointer() {},
        },
        volumeApplication: { onVolumePointer: () => hooks.onVolumePointer?.(), onVolumeSupport() {} },
        animation: { onFrame: (elapsed) => hooks.onFrame?.(elapsed) },
        _util: { stop() {} },
      });
    },
  };
}

/** A compositor that puts every volume at `at.center`, and delivers a press to it if asked. */
function fakeCompositor(at: { center: Vec3; press?: boolean }): CompositorModule {
  return {
    instantiate: () =>
      Promise.resolve({
        compositor: {
          frame: (_surfaces, volumes, events) => ({
            quads: [],
            deliveries: [],
            cursors: [],
            decorations: [],
            volumes: volumes.map(({ id }) => placed(id, { center: at.center })),
            volumeDeliveries: at.press
              ? volumes.map(({ id }) => ({
                volumeId: id,
                event: {
                  pointerId: events[0].pointerId,
                  phase: "down" as const,
                  ray: { origin: v(0, 0, 0), direction: v(0, 0, -1) },
                },
              }))
              : [],
            dismissals: [],
          }),
        },
        _util: { stop() {} },
      }),
  };
}

const noCore = () => Promise.reject(new Error("no core modules here"));

Deno.test("a room app is called every frame with the time since the last, for where its volume is now", async () => {
  const at = { center: v(0, 0, -1) };
  const calls: number[] = [];
  const places: Vec3[] = [];
  const seen: { imports?: Imports; volume?: unknown } = {};
  let scan: { standing(): { position: Vec3 } } | undefined;
  const app = fakeApp({
    onFrame(elapsed) {
      calls.push(elapsed);
      const { Scan } = seen.imports!["spatial:system/room"];
      scan ??= Scan.take(seen.volume, 0.5)!;
      places.push(scan.standing().position);
    },
  }, seen);
  const host = await Host.create("fake", fakeCompositor(at), noCore);
  await host.launch("fake", app, "room-app");
  host.frame([], [floor(-1)], { time: 1000 });
  at.center = v(0, 0, -0.75);
  host.frame([], [floor(-1)], { time: 1016 });
  host.frame([], [floor(-1)], { time: 9000 });
  host.frame([], [floor(-1)], { time: 8000 });
  assertEquals(calls, [0, 0.016, 0.1, 0], "a pause is cut to 0.1 s and time never runs back");
  assertNear(places[0], v(0, 0, 0), "it can scan in its very first frame");
  assertNear(places[1], v(0, 0, 0.25), "and sees a move in the frame it happens");
});

Deno.test("an app that fails in a frame is not called again before it stops", async () => {
  const faults: unknown[] = [];
  let frames = 0;
  const at = { center: v(0, 0, -1), press: false };
  const host = await Host.create("fake", fakeCompositor(at), noCore, { onFault: (_, e) => faults.push(e) });
  const app = fakeApp({
    onFrame: () => void frames++,
    onVolumePointer: () => {
      throw new Error("bad app");
    },
  });
  await host.launch("fake", app, "room-app");
  host.frame([], [], { time: 0 });
  assertEquals(frames, 1);
  at.press = true;
  host.frame([{ pointerId: 1, phase: "down" }], [], { time: 16 });
  assertEquals([frames, faults.length], [1, 1], "one fault, and no on-frame after it");
  at.press = false;
  host.frame([], [], { time: 32 });
  assertEquals(host.apps(), []);
});

Deno.test("the room is granted only to room-app launches, which must export animation", async () => {
  const seen: { imports?: Imports } = {};
  const host = await Host.create("fake", fakeCompositor({ center: v(0, 0, -1) }), noCore);
  await host.launch("fake", fakeApp({}, seen) as unknown as VolumeAppModule, "volume-app");
  assertEquals(Object.keys(seen.imports!).sort(), ["spatial:system/surfaces", "spatial:system/volumes"]);

  const still: RoomAppModule = {
    instantiate: async (load, imports) => ({
      ...await fakeApp({}).instantiate(load, imports),
      animation: undefined as never,
    }),
  };
  await assertRejects(() => host.launch("still", still, "room-app"), TypeError, "spatial:system/animation");
  host.frame([]);
  assertEquals(host.apps().map((a) => a.name), ["fake"]);
});
