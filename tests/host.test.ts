// End-to-end tests: real transpiled components, the real host, synthetic input.
// Run `deno task build` first.
import { assert, assertEquals, assertNotEquals, assertRejects, assertThrows } from "@std/assert";
import { GRACE_MS, InputQueue } from "../host/hardware/input.ts";
import { axes } from "../host/hardware/math.ts";
import {
  type AppModule,
  type CompositorModule,
  type Frame,
  FrameError,
  FRAME_LIMITS,
  Host,
  validateFrame,
} from "../host/runtime/host.ts";
import type { FrameResult, Plane, Ray, SpatialEvent, Vec3 } from "../host/runtime/types.ts";
import {
  bindSurfaces,
  type OwnerId,
  SURFACE_LIMITS,
  SurfaceError,
  SurfaceRegistry,
} from "../host/surfaces/registry.ts";

const GEN: Record<string, string> = { rogue: "tests/gen", liar: "tests/gen" };
const dir = (name: string) => `${GEN[name] ?? "web/gen"}/${name}`;
const load = async (name: string, path: string) => WebAssembly.compile(await Deno.readFile(`${dir(name)}/${path}`));
const mod = async <T>(name: string) => (await import(`../${dir(name)}/${name}.js`)) as T;

async function boot(compositor = "compositor") {
  const faults: string[] = [];
  const host = await Host.create(compositor, await mod<CompositorModule>(compositor), load, {
    onFault: (who) => faults.push(who),
  });
  const counter = await host.launch("counter", await mod<AppModule>("counter"));
  const color = await host.launch("color", await mod<AppModule>("color"));
  const first = host.frame([]);
  return { host, counter, color, first, faults };
}

const surfaceOf = (host: Host, owner: OwnerId) => host.registry.ownedBy(owner)[0];

/** Ray from the origin to pixel (px, py) of a surface, using the quad the compositor drew. */
function rayTo(frame: Frame, host: Host, owner: OwnerId, px: number, py: number): Ray {
  const s = surfaceOf(host, owner);
  const { quad } = frame.quads.find((q) => q.surface.id === s.id)!;
  // Panels are turned to face the origin, so measure along the panel's own axes.
  const { right, up } = axes(quad.orientation);
  const dx = (px / s.width - 0.5) * quad.width;
  const dy = (0.5 - py / s.height) * quad.height;
  return {
    origin: { x: 0, y: 0, z: 0 },
    direction: {
      x: quad.center.x + right.x * dx + up.x * dy,
      y: quad.center.y + right.y * dx + up.y * dy,
      z: quad.center.z + right.z * dx + up.z * dy,
    },
  };
}

const ev = (pointerId: number, phase: SpatialEvent["phase"], targetRay?: Ray): SpatialEvent => ({
  pointerId,
  phase,
  targetRay,
});

/** Font cells lit in the counter's digit color: "0" lights 12, "1" lights 8. */
function digitCells(pixels: Uint8Array) {
  let n = 0;
  for (let i = 0; i < pixels.length; i += 4) {
    if (pixels[i] === 240 && pixels[i + 1] === 240 && pixels[i + 2] === 240) n++;
  }
  return n / 144;
}

const pixel = (
  pixels: Uint8Array,
  width: number,
  x: number,
  y: number,
) => [...pixels.slice((y * width + x) * 4, (y * width + x) * 4 + 4)];

const PLUS = [128, 192] as const;
const BLUE_BUTTON = [157, 212] as const;

Deno.test("both apps draw and a click reaches only the app under the pointer", async () => {
  const { host, counter, color, first } = await boot();
  assertEquals(first.quads.length, 2);
  assertEquals(digitCells(surfaceOf(host, counter).pixels), 12);
  const colorVersion = surfaceOf(host, color).version;

  const ray = rayTo(first, host, counter, ...PLUS);
  host.frame([ev(1, "down", ray), ev(1, "up", ray)]);

  assertEquals(digitCells(surfaceOf(host, counter).pixels), 8, "counter shows 1");
  assertEquals(surfaceOf(host, color).version, colorVersion, "color app saw nothing");
});

Deno.test("down and up in separate frames still click", async () => {
  const { host, counter, first } = await boot();
  const ray = rayTo(first, host, counter, ...PLUS);
  host.frame([ev(1, "down", ray)]);
  host.frame([ev(1, "move", ray)]);
  host.frame([ev(1, "up", ray)]);
  assertEquals(digitCells(surfaceOf(host, counter).pixels), 8);
});

Deno.test("removal cancels capture and the later stale up is suppressed", async () => {
  const { host, counter, first } = await boot();
  const before = surfaceOf(host, counter).pixels;
  const input = new InputQueue();
  const ray = rayTo(first, host, counter, ...PLUS);
  input.down(1, ray);
  host.frame(input.drain());
  assertNotEquals(surfaceOf(host, counter).pixels, before, "button shows pressed");
  input.remove(1);
  host.frame(input.drain());
  input.up(1, ray);
  host.frame(input.drain());
  assertEquals(surfaceOf(host, counter).pixels, before, "no click, button released");
});

Deno.test("dragging a handle moves one panel along the ray and the apps see nothing", async () => {
  const { host, counter, color, first } = await boot();
  const quadOf = (f: Frame, owner: OwnerId) => f.quads.find((q) => q.surface.id === surfaceOf(host, owner).id)!.quad;
  const dist = (a: Vec3, b: Vec3) => Math.hypot(a.x - b.x, a.y - b.y, a.z - b.z);
  const unit = (v: Vec3): Vec3 => {
    const l = Math.hypot(v.x, v.y, v.z);
    return { x: v.x / l, y: v.y / l, z: v.z / l };
  };
  const near = (a: Vec3, b: Vec3) => dist(a, b) < 1e-4;

  const counterBefore = quadOf(first, counter);
  const colorBefore = quadOf(first, color);
  // The counter's handle is the decoration closest to its panel.
  const handle = [...first.decorations].sort((a, b) => dist(a.center, counterBefore.center) - dist(b.center, counterBefore.center))[0];
  const origin = { x: 0, y: 0, z: 0 };
  const grab: Ray = { origin, direction: handle.center };
  const to: Ray = { origin, direction: { x: handle.center.x + 0.4, y: handle.center.y + 0.3, z: handle.center.z } };
  const offset = { x: handle.center.x - counterBefore.center.x, y: handle.center.y - counterBefore.center.y, z: handle.center.z - counterBefore.center.z };
  const range = Math.hypot(handle.center.x, handle.center.y, handle.center.z);
  const versions = [surfaceOf(host, counter).version, surfaceOf(host, color).version];

  host.frame([ev(1, "down", grab)]);
  const moved = host.frame([ev(1, "move", to), ev(1, "up", to)]);

  const now = quadOf(moved, counter);
  const grabbed = { x: now.center.x + offset.x, y: now.center.y + offset.y, z: now.center.z + offset.z };
  // The compositor amplifies the turn: the grabbed point swings past the ray, in the same
  // direction, and with a still hand stays at the distance it was grabbed.
  const angle = (a: Vec3, b: Vec3) => {
    const [ua, ub] = [unit(a), unit(b)];
    return Math.acos(Math.min(1, ua.x * ub.x + ua.y * ub.y + ua.z * ub.z));
  };
  assert(angle(grab.direction, grabbed) > angle(grab.direction, to.direction) + 0.01, "swung past the ray");
  assert(
    Math.abs(angle(grab.direction, grabbed) - angle(grab.direction, to.direction) - angle(to.direction, grabbed)) < 1e-3,
    "in the same direction as the ray turned",
  );
  assert(Math.abs(Math.hypot(grabbed.x, grabbed.y, grabbed.z) - range) < 1e-3, "at the distance it was grabbed");
  assertEquals(quadOf(moved, color).center, colorBefore.center, "the other panel stayed put");
  assertEquals([surfaceOf(host, counter).version, surfaceOf(host, color).version], versions, "no app saw input");

  // The panel turned to face the origin from its new place.
  const { right, up } = axes(now.orientation);
  const normal = { x: right.y * up.z - right.z * up.y, y: right.z * up.x - right.x * up.z, z: right.x * up.y - right.y * up.x };
  assert(near(normal, unit({ x: -now.center.x, y: -now.center.y, z: -now.center.z })), "faces the origin");

  // A click aimed at the moved panel's button still reaches it.
  const ray = rayTo(moved, host, counter, ...PLUS);
  host.frame([ev(2, "down", ray), ev(2, "up", ray)]);
  assertEquals(digitCells(surfaceOf(host, counter).pixels), 8);
});

Deno.test("walls given to the host reach the compositor: a panel dropped near one sticks to it", async () => {
  const { host, counter, first } = await boot();
  const panel = first.quads.find((q) => q.surface.id === surfaceOf(host, counter).id)!.quad;
  // A wall 10 cm behind the counter's panel, facing the viewer.
  const wall: Plane = {
    id: 1,
    kind: "wall",
    center: { x: 0, y: 0, z: panel.center.z - 0.1 },
    orientation: { x: 0, y: 0, z: 0, w: 1 },
    width: 4,
    height: 3,
  };
  const dist = (a: Vec3, b: Vec3) => Math.hypot(a.x - b.x, a.y - b.y, a.z - b.z);
  const handle = [...first.decorations].sort((a, b) => dist(a.center, panel.center) - dist(b.center, panel.center))[0];
  const grab: Ray = { origin: { x: 0, y: 0, z: 0 }, direction: handle.center };

  host.frame([ev(1, "down", grab)], [wall]);
  const held = host.frame([ev(1, "move", grab)], [wall]);
  assertEquals(held.decorations.filter((d) => d.kind === "snap-guide").length, 4, "a guide shows on the wall");

  host.frame([ev(1, "up", grab)], [wall]);
  const after = host.frame([], [wall]).quads.find((q) => q.surface.id === surfaceOf(host, counter).id)!.quad;
  assert(Math.abs(after.center.z - (wall.center.z + 0.01)) < 1e-4, `stuck to the wall: ${after.center.z}`);
});

Deno.test("simultaneous pointers do not interfere", async () => {
  const { host, counter, color, first } = await boot();
  const a = rayTo(first, host, counter, ...PLUS);
  const b = rayTo(first, host, color, ...BLUE_BUTTON);
  host.frame([ev(1, "down", a), ev(2, "down", b)]);
  host.frame([ev(1, "move", b), ev(2, "move", a)]); // each drags across the other's panel
  host.frame([ev(2, "up", b), ev(1, "up", a)]);
  assertEquals(digitCells(surfaceOf(host, counter).pixels), 8);
  assertEquals(pixel(surfaceOf(host, color).pixels, 256, 128, 80), [70, 120, 240, 255], "swatch turned blue");
});

Deno.test("dragging off the button before release does not click", async () => {
  const { host, counter, color, first } = await boot();
  host.frame([ev(1, "down", rayTo(first, host, counter, ...PLUS))]);
  host.frame([ev(1, "up", rayTo(first, host, color, ...PLUS))]);
  assertEquals(digitCells(surfaceOf(host, counter).pixels), 12);
});

Deno.test("replacement compositor changes placement with the same host", async () => {
  const side = await boot("compositor");
  const stacked = await boot("compositor-vertical");
  const centers = (f: Frame) => f.quads.map((q) => q.quad.center);
  assertNotEquals(centers(side.first), centers(stacked.first));
  assert(stacked.first.quads.every((q) => q.quad.center.x === 0), "stacked in one column");

  const { host, counter, first } = stacked;
  const ray = rayTo(first, host, counter, ...PLUS);
  host.frame([ev(1, "down", ray), ev(1, "up", ray)]);
  assertEquals(digitCells(surfaceOf(host, counter).pixels), 8);
});

Deno.test("a component with an unauthorized import does not instantiate", async () => {
  const { host } = await boot();
  const count = host.registry.all().length;
  const rogue = await mod<AppModule>("rogue");
  await assertRejects(() => host.launch("rogue", rogue), TypeError, "test:fixtures/steal");
  host.frame([]);
  assertEquals(host.registry.all().length, count);
});

Deno.test("an invalid surface update terminates only the offending app", async () => {
  const { host, counter, faults } = await boot();
  const liar = await host.launch("liar", await mod<AppModule>("liar"));
  host.frame([]); // liar's init sends 3 bytes for a 16x16 surface
  assertEquals(faults, ["liar"]);
  const frame = host.frame([]); // termination applies here
  assertEquals(host.registry.ownedBy(liar), []);
  assertEquals(host.apps().map((a) => a.name).sort(), ["color", "counter"]);
  const ray = rayTo(frame, host, counter, ...PLUS);
  host.frame([ev(1, "down", ray), ev(1, "up", ray)]);
  assertEquals(digitCells(surfaceOf(host, counter).pixels), 8);
});

Deno.test("terminating an app releases its surfaces and they leave the frame", async () => {
  const { host, counter, color } = await boot();
  host.terminate(counter);
  const frame = host.frame([]);
  assertEquals(host.registry.ownedBy(counter), []);
  assertEquals(frame.quads.map((q) => q.surface.owner), [color]);
});

Deno.test("an app launched while running gets its own spot and takes clicks", async () => {
  let changes = 0;
  const host = await Host.create("compositor", await mod<CompositorModule>("compositor"), load, {
    onChange: () => changes++,
  });
  await host.launch("counter", await mod<AppModule>("counter"));
  await host.launch("color", await mod<AppModule>("color"));
  host.frame([]);
  assertEquals(changes, 1);
  host.frame([]);
  assertEquals(changes, 1, "a frame with no lifecycle change reports none");

  const third = await host.launch("counter", await mod<AppModule>("counter"));
  const frame = host.frame([]);
  assertEquals(changes, 2);
  assertEquals(host.apps().map((a) => a.name), ["counter", "color", "counter"]);
  const centers = frame.quads.map((q) => q.quad.center);
  for (const [i, a] of centers.entries()) {
    for (const b of centers.slice(i + 1)) {
      assert(Math.hypot(a.x - b.x, a.y - b.y, a.z - b.z) >= 0.8, "panels do not overlap");
    }
  }
  const ray = rayTo(frame, host, third, ...PLUS);
  host.frame([ev(1, "down", ray), ev(1, "up", ray)]);
  assertEquals(digitCells(surfaceOf(host, third).pixels), 8, "the new counter shows 1");
});

Deno.test("apps past the surface limit fault alone and the others keep running", async () => {
  const { host, counter, faults } = await boot();
  const extra = SURFACE_LIMITS.maxSurfaces - 2 + 1;
  for (let i = 0; i < extra; i++) await host.launch("color", await mod<AppModule>("color"));
  host.frame([]);
  assertEquals(faults, ["color"], "only the one that found no room");
  const frame = host.frame([]);
  assertEquals(host.apps().length, SURFACE_LIMITS.maxSurfaces);
  const ray = rayTo(frame, host, counter, ...PLUS);
  host.frame([ev(1, "down", ray), ev(1, "up", ray)]);
  assertEquals(digitCells(surfaceOf(host, counter).pixels), 8);
});

Deno.test("a compositor replaced while running takes over at the next frame", async () => {
  let changes = 0;
  const host = await Host.create("compositor", await mod<CompositorModule>("compositor"), load, {
    onChange: () => changes++,
  });
  const counter = await host.launch("counter", await mod<AppModule>("counter"));
  await host.launch("color", await mod<AppModule>("color"));
  const side = host.frame([]);
  assertEquals(changes, 1);

  const replacing = host.replaceCompositor("compositor-vertical", await mod<CompositorModule>("compositor-vertical"));
  await replacing;
  assertEquals(host.compositorName, "compositor", "not before the frame");
  const stacked = host.frame([]);
  assertEquals(host.compositorName, "compositor-vertical");
  assertEquals(changes, 2);
  assertNotEquals(stacked.quads.map((q) => q.quad.center), side.quads.map((q) => q.quad.center));
  assert(stacked.quads.every((q) => q.quad.center.x === 0), "stacked in one column");

  const ray = rayTo(stacked, host, counter, ...PLUS);
  host.frame([ev(1, "down", ray), ev(1, "up", ray)]);
  assertEquals(digitCells(surfaceOf(host, counter).pixels), 8);
});

Deno.test("replacing the compositor cancels the presses the old one left open", async () => {
  const { host, counter, first } = await boot();
  const before = surfaceOf(host, counter).pixels;
  const ray = rayTo(first, host, counter, ...PLUS);
  host.frame([ev(1, "down", ray)]);
  assertNotEquals(surfaceOf(host, counter).pixels, before, "button shows pressed");

  await host.replaceCompositor("compositor", await mod<CompositorModule>("compositor"));
  host.frame([ev(1, "move", ray)]);
  assertEquals(surfaceOf(host, counter).pixels, before, "released by the cancel");
  host.frame([ev(1, "up", ray)]);
  assertEquals(digitCells(surfaceOf(host, counter).pixels), 12, "the up after it is no click");

  // Presses that ended normally are not cancelled again by a later replacement.
  host.frame([ev(1, "down", ray), ev(1, "up", ray)]);
  assertEquals(digitCells(surfaceOf(host, counter).pixels), 8);
  const clicked = surfaceOf(host, counter).version;
  await host.replaceCompositor("compositor", await mod<CompositorModule>("compositor"));
  host.frame([]);
  assertEquals(surfaceOf(host, counter).version, clicked, "nothing was delivered");
});

Deno.test("registry enforces sizes, quotas and ownership", () => {
  const r = new SurfaceRegistry();
  const a = r.newOwner();
  const b = r.newOwner();
  assertThrows(() => r.create(a, 0, 10), SurfaceError);
  assertThrows(() => r.create(a, SURFACE_LIMITS.maxDimension + 1, 10), SurfaceError);
  assertThrows(() => r.create(a, 1.5, 10), SurfaceError);
  const id = r.create(a, 2, 2);
  assertThrows(() => r.update(a, id, new Uint8Array(15)), SurfaceError);
  assertThrows(() => r.update(b, id, new Uint8Array(16)), SurfaceError);
  assertThrows(() => r.release(b, id), SurfaceError);
  r.update(a, id, new Uint8Array(16).fill(7));
  assertEquals(r.get(id)!.pixels[0], 7);

  for (let i = 1; i < SURFACE_LIMITS.maxSurfacesPerOwner; i++) r.create(a, 1, 1);
  assertThrows(() => r.create(a, 1, 1), SurfaceError, "for this component");
  while (r.all().length < SURFACE_LIMITS.maxSurfaces) r.create(r.newOwner(), 1, 1);
  assertThrows(() => r.create(r.newOwner(), 1, 1), SurfaceError, "too many surfaces");
  r.releaseOwner(a);
  assert(r.create(b, 1, 1) > id, "IDs are not reused");
});

Deno.test("one instance's window handle is useless to another instance", () => {
  const r = new SurfaceRegistry();
  const A = bindSurfaces(r, r.newOwner()).Window;
  const B = bindSurfaces(r, r.newOwner()).Window;
  const a = new A(2, 2);
  assertThrows(() => B.prototype.update.call(a, new Uint8Array(16)), TypeError);
  assertThrows(() => B.prototype[Symbol.dispose].call(a), TypeError);
  assertEquals(r.all().length, 1);
});

Deno.test("compositor output is validated before use", () => {
  const r = new SurfaceRegistry();
  const id = r.create(r.newOwner(), 4, 4);
  const v3 = (x = 0) => ({ x, y: 0, z: -2 });
  const turn = { x: 0, y: 0, z: 0, w: 1 };
  const quad = { surfaceId: id, center: v3(), orientation: turn, width: 1, height: 1 };
  const delivery = { surfaceId: id, event: { pointerId: 1, phase: "down" as const, x: 1, y: 1 } };
  const handle = { center: v3(), orientation: turn, width: 1, height: 0.1, kind: "handle" as const };
  const ok: FrameResult = { quads: [quad], deliveries: [delivery], cursors: [], decorations: [handle] };
  const input = [ev(1, "down")];
  validateFrame(ok, r, input);
  // A frame of four strips around every panel the registry can hold, plus a four-strip
  // snap guide for every pointer, is fine.
  const most = 4 * (SURFACE_LIMITS.maxSurfaces + FRAME_LIMITS.maxPointers);
  validateFrame({ ...ok, decorations: Array(most).fill(handle) }, r, input);

  const bad: [string, FrameResult, SpatialEvent[]?][] = [
    ["unknown surface", { ...ok, quads: [{ ...quad, surfaceId: 99 }] }],
    ["duplicate quad", { ...ok, quads: [quad, quad] }],
    ["NaN center", { ...ok, quads: [{ ...quad, center: v3(NaN) }] }],
    ["zero width", { ...ok, quads: [{ ...quad, width: 0 }] }],
    ["huge quad", { ...ok, quads: [{ ...quad, height: 1e6 }] }],
    ["delivery to unknown surface", { ...ok, deliveries: [{ ...delivery, surfaceId: 99 }] }],
    ["delivery for absent pointer", {
      ...ok,
      deliveries: [{ ...delivery, event: { ...delivery.event, pointerId: 5 } }],
    }],
    ["too many deliveries", { ...ok, deliveries: [delivery, delivery, delivery] }],
    ["Infinite coordinates", { ...ok, deliveries: [{ ...delivery, event: { ...delivery.event, x: Infinity } }] }],
    ["unknown focus", { ...ok, focus: 99 }],
    ["quad rotation that scales", { ...ok, quads: [{ ...quad, orientation: { ...turn, w: 2 } }] }],
    ["quad rotation of zero", { ...ok, quads: [{ ...quad, orientation: { x: 0, y: 0, z: 0, w: 0 } }] }],
    ["quad rotation with NaN", { ...ok, quads: [{ ...quad, orientation: { ...turn, x: NaN } }] }],
    ["decoration rotation that scales", { ...ok, decorations: [{ ...handle, orientation: { ...turn, w: 2 } }] }],
    ["decoration rotation with Infinity", { ...ok, decorations: [{ ...handle, orientation: { ...turn, y: Infinity } }] }],
    ["NaN decoration", { ...ok, decorations: [{ ...handle, center: v3(NaN) }] }],
    ["zero-size decoration", { ...ok, decorations: [{ ...handle, height: 0 }] }],
    ["huge decoration", { ...ok, decorations: [{ ...handle, width: 1e6 }] }],
    ["too many decorations", { ...ok, decorations: Array(FRAME_LIMITS.maxDecorations + 1).fill(handle) }],
    ["NaN cursor", {
      ...ok,
      cursors: [{ pointerId: 1, ray: { origin: v3(), direction: v3(NaN) }, end: v3(), hit: false }],
    }],
  ];
  for (const [what, result, events] of bad) {
    assertThrows(() => validateFrame(result, r, events ?? input), FrameError, undefined, what);
  }
});

Deno.test("input queue keeps edge order, then pose samples, and drops stale ups", () => {
  const q = new InputQueue();
  const ray: Ray = { origin: { x: 0, y: 0, z: 0 }, direction: { x: 0, y: 0, z: -1 } };
  q.sample(1, ray);
  q.down(1, ray);
  q.up(1, ray);
  q.down(2, ray);
  q.up(3, ray); // never went down
  const phases = (es: SpatialEvent[]) => es.map((e) => `${e.pointerId}:${e.phase}`);
  assertEquals(phases(q.drain()), ["1:down", "1:up", "2:down", "1:move"]);
  q.remove(2);
  q.up(2, ray);
  assertEquals(phases(q.drain()), ["2:cancel"]);
  assertEquals(q.drain(), []);
});

Deno.test("a pressed pointer that loses tracking is held for a grace period, then cancelled", () => {
  const q = new InputQueue();
  const ray: Ray = { origin: { x: 0, y: 0, z: 0 }, direction: { x: 0, y: 0, z: -1 } };
  const phases = (es: SpatialEvent[]) => es.map((e) => `${e.pointerId}:${e.phase}`);
  q.down(1, ray);
  q.drain();
  q.lose(1, 1000);
  q.expire(1000 + GRACE_MS - 1);
  assertEquals(q.drain(), [], "still held inside the grace period");
  q.expire(1000 + GRACE_MS);
  assertEquals(phases(q.drain()), ["1:cancel"]);
});

Deno.test("losing a pointer again each frame does not extend the grace period", () => {
  const q = new InputQueue();
  const ray: Ray = { origin: { x: 0, y: 0, z: 0 }, direction: { x: 0, y: 0, z: -1 } };
  q.down(1, ray);
  q.drain();
  for (let t = 1000; t < 1000 + GRACE_MS; t += 100) q.lose(1, t);
  q.expire(1000 + GRACE_MS);
  assertEquals(q.drain().map((e) => e.phase), ["cancel"]);
});

Deno.test("a pointer whose tracking returns in time keeps its press", () => {
  const q = new InputQueue();
  const ray: Ray = { origin: { x: 0, y: 0, z: 0 }, direction: { x: 0, y: 0, z: -1 } };
  q.down(1, ray);
  q.drain();
  q.lose(1, 1000);
  q.sample(1, ray);
  q.expire(1000 + GRACE_MS * 10);
  assertEquals(q.drain().map((e) => e.phase), ["move"]);
  q.up(1, ray);
  assertEquals(q.drain().map((e) => e.phase), ["up"], "the press survived the loss");
});

Deno.test("a pointer that is not pressed is dropped at once when tracking is lost", () => {
  const q = new InputQueue();
  const ray: Ray = { origin: { x: 0, y: 0, z: 0 }, direction: { x: 0, y: 0, z: -1 } };
  q.sample(1, ray);
  q.drain();
  q.lose(1, 1000);
  assertEquals(q.drain().map((e) => e.phase), ["cancel"]);
});

Deno.test("a release while tracking is lost is delivered, and then the lost pointer is forgotten", () => {
  const q = new InputQueue();
  const ray: Ray = { origin: { x: 0, y: 0, z: 0 }, direction: { x: 0, y: 0, z: -1 } };
  q.down(1, ray);
  q.lose(1, 1000);
  q.up(1);
  assertEquals(q.drain().map((e) => e.phase), ["down", "up", "cancel"]);
});
