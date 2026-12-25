// The water app end to end: the built component and compositor, the real host, and the room
// the desktop shows with `?room=demo`. Run `deno task build` first.
import { assert, assertAlmostEquals, assertEquals } from "@std/assert";
import { DEMO_ROOM } from "../host/hardware/demo-room.ts";
import { type CompositorModule, type Frame, Host, type RoomAppModule } from "../host/runtime/host.ts";
import type { RoomPlane } from "../host/runtime/room.ts";
import type { Ray, SpatialEvent, Vec3 } from "../host/runtime/types.ts";

const load = async (name: string, path: string) => WebAssembly.compile(await Deno.readFile(`web/gen/${name}/${path}`));
const mod = async <T>(name: string) => (await import(`../web/gen/${name}/${name}.js`)) as T;

const FLOOR = -1.35;
const TABLE = -0.75;
/** The tap, once the compositor has stood the volume on the floor. */
const TAP: Vec3 = { x: 0, y: 0.22, z: -1.75 };
const toward = (direction: Vec3): Ray => ({ origin: { x: 0, y: 0, z: 0 }, direction });
const onTable = (p: Vec3) => Math.abs(p.x) < 0.5 && Math.abs(p.z + 1.75) < 0.4;

/** The water app, alone in `room`, drawn at 60 frames a second. */
async function pour(room: readonly RoomPlane[]) {
  const faults: unknown[] = [];
  const host = await Host.create("compositor", await mod<CompositorModule>("compositor"), load, {
    onFault: (who, e) => faults.push([who, e]),
  });
  await host.launch("water", await mod<RoomAppModule>("water"), "room-app");
  let time = 0;
  let last: Frame;
  const frame = (events: SpatialEvent[] = []) => last = host.frame(events, room, { time: time += 1000 / 60 });
  return {
    frame,
    run(seconds: number) {
      for (let i = 0; i < seconds * 60; i++) frame();
      assertEquals(faults, []);
      return this.water();
    },
    change: (planes: readonly RoomPlane[]) => void (room = planes),
    /** Every see-through vertex that shows: the middles of spots, and falling water. */
    water(): Vec3[] {
      const [{ volume, placement: { center, orientation, scale } }] = last.volumes;
      assertEquals([orientation.w, scale], [1, 1], "so far straight ahead, so unturned");
      const { positions, colors } = volume.mesh!;
      const found: Vec3[] = [];
      for (let i = 0; i < positions.length / 3; i++) {
        if (colors[i * 4 + 3] === 0 || colors[i * 4 + 3] === 255) continue;
        const [x, y, z] = positions.subarray(i * 3);
        found.push({ x: x + center.x, y: y + center.y, z: z + center.z });
      }
      return found;
    },
  };
}
/** The volume stands 2 cm above the floor, and what it draws ends there. */
const at = (y: number) => (p: Vec3) => p.y > y && p.y < y + 0.025;

Deno.test("water falls on the table, covers it and runs off to the floor without going through", async () => {
  const app = await pour(DEMO_ROOM);
  const early = app.run(1.5);
  assert(early.filter(at(TABLE)).length > 50, "it lands on the table");
  assertEquals(early.filter(at(FLOOR)).length, 0, "and has not got past it yet");

  const late = app.run(10.5);
  assert(late.filter(at(TABLE)).length > 300);
  const down = late.filter(at(FLOOR));
  assert(down.length > 50, `${down.length} on the floor`);
  const lowest = Math.min(...late.map((p) => p.y));
  assertAlmostEquals(lowest, FLOOR + 0.02, 1e-4, "nothing is under the floor");
  // Water may run back under the table along the floor, but not fall there.
  assertEquals(late.filter((p) => onTable(p) && p.y < TABLE - 0.1 && p.y > FLOOR + 0.1 && Math.abs(p.x) < 0.4), []);
});

Deno.test("a click on the tap closes it and a drag takes it elsewhere", async () => {
  const app = await pour(DEMO_ROOM);
  app.run(1);
  const press = (phase: SpatialEvent["phase"], x: number): SpatialEvent => ({
    pointerId: 1,
    phase,
    targetRay: toward({ ...TAP, x }),
  });
  app.frame([press("down", 0)]);
  for (let i = 1; i <= 10; i++) app.frame([press("move", i * 0.03)]);
  app.frame([press("up", 0.3)]);
  const falling = app.run(1).filter((p) => p.y > TABLE + 0.2);
  assert(falling.length > 10);
  assert(falling.every((p) => Math.abs(p.x - 0.3) < 0.05), "the stream is where the tap was let go");

  app.frame([press("down", 0.3)]);
  app.frame([press("up", 0.3)]);
  assertEquals(app.run(1).filter((p) => p.y > TABLE + 0.2), [], "closed");
  assert(app.water().length > 100, "what has run out stays a while");
  assertEquals(app.run(10), [], "and dries up");
});

Deno.test("water on a table that is taken away falls to the floor", async () => {
  const app = await pour(DEMO_ROOM);
  assertEquals(app.run(1.5).filter(at(FLOOR)).length, 0);
  app.change(DEMO_ROOM.filter((p) => p.kind !== "other"));
  const after = app.run(1);
  assertEquals(after.filter((p) => at(TABLE)(p) && Math.hypot(p.x, p.z + 1.75) > 0.1), []);
  assert(after.filter(at(FLOOR)).length > 80);
});

Deno.test("where no room is known, water collects at the bottom of the volume", async () => {
  const app = await pour([]);
  const water = app.run(3);
  assert(water.filter(at(-1.55)).length > 100);
});
