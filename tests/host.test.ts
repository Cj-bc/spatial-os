// End-to-end tests: real transpiled components, the real host, synthetic input.
// Run `deno task build` first.
import { assert, assertEquals, assertNotEquals, assertRejects, assertThrows } from "@std/assert";
import { GRACE_MS, InputQueue } from "../host/hardware/input.ts";
import { axes, canvasScreen, pixelRay } from "../host/hardware/math.ts";
import { bindClock, ClockError, type HostClock } from "../host/runtime/clock.ts";
import {
  AppData,
  bindStorage,
  MemoryStorage,
  STORAGE_LIMITS,
  StorageError,
  WebStorageBackend,
} from "../host/runtime/storage.ts";
import {
  type AppModule,
  type CompositorModule,
  type Frame,
  FRAME_LIMITS,
  FrameError,
  Host,
  type StoredTimedVolumeAppModule,
  type TimedAppModule,
  type TimedVolumeAppModule,
  validateFrame,
  type VolumeAppModule,
} from "../host/runtime/host.ts";
import type { FrameResult, Plane, Quad, Ray, SpatialEvent, Vec3, VolumeSupport } from "../host/runtime/types.ts";
import {
  bindSurfaces,
  bindVolumes,
  type OwnerId,
  SURFACE_LIMITS,
  SurfaceError,
  SurfaceRegistry,
  VOLUME_LIMITS,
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

/** The middle of the top strip of a panel's 4 cm frame. */
function frameTop(q: Quad): Vec3 {
  const { up } = axes(q.orientation);
  const d = q.height / 2 + 0.02;
  return { x: q.center.x + up.x * d, y: q.center.y + up.y * d, z: q.center.z + up.z * d };
}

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
  // The middle of the top of the counter's frame. Frames are drawn only once a pointer is
  // near, so none is drawn yet, but a press there grabs it all the same.
  const handle = { center: frameTop(counterBefore) };
  const origin = { x: 0, y: 0, z: 0 };
  const grab: Ray = { origin, direction: handle.center };
  const to: Ray = { origin, direction: { x: handle.center.x + 0.4, y: handle.center.y + 0.3, z: handle.center.z } };
  const offset = {
    x: handle.center.x - counterBefore.center.x,
    y: handle.center.y - counterBefore.center.y,
    z: handle.center.z - counterBefore.center.z,
  };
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
    Math.abs(angle(grab.direction, grabbed) - angle(grab.direction, to.direction) - angle(to.direction, grabbed)) <
      1e-3,
    "in the same direction as the ray turned",
  );
  assert(Math.abs(Math.hypot(grabbed.x, grabbed.y, grabbed.z) - range) < 1e-3, "at the distance it was grabbed");
  assertEquals(quadOf(moved, color).center, colorBefore.center, "the other panel stayed put");
  assertEquals([surfaceOf(host, counter).version, surfaceOf(host, color).version], versions, "no app saw input");

  // The panel turned to face the origin from its new place.
  const { right, up } = axes(now.orientation);
  const normal = {
    x: right.y * up.z - right.z * up.y,
    y: right.z * up.x - right.x * up.z,
    z: right.x * up.y - right.y * up.x,
  };
  assert(near(normal, unit({ x: -now.center.x, y: -now.center.y, z: -now.center.z })), "faces the origin");

  // A click aimed at the moved panel's button still reaches it.
  const ray = rayTo(moved, host, counter, ...PLUS);
  host.frame([ev(2, "down", ray), ev(2, "up", ray)]);
  assertEquals(digitCells(surfaceOf(host, counter).pixels), 8);
});

Deno.test("pulling a panel's corner enlarges it, the app sees nothing, and clicks still land", async () => {
  const { host, counter, first } = await boot();
  const quadOf = (f: Frame) => f.quads.find((q) => q.surface.id === surfaceOf(host, counter).id)!.quad;
  const before = quadOf(first);
  const { right, up } = axes(before.orientation);
  // The middle of the frame's top-right corner, which is 4 cm wide, now and at twice the size.
  const corner = (k: number): Ray => {
    const [dx, dy] = [k * before.width / 2 + 0.02, k * before.height / 2 + 0.02];
    const c = before.center;
    return {
      origin: { x: 0, y: 0, z: 0 },
      direction: {
        x: c.x + right.x * dx + up.x * dy,
        y: c.y + right.y * dx + up.y * dy,
        z: c.z + right.z * dx + up.z * dy,
      },
    };
  };
  const version = surfaceOf(host, counter).version;

  const hover = host.frame([ev(1, "move", corner(1))]);
  const lit = (f: Frame) => f.decorations.filter((d) => d.kind === "handle-active").length;
  assertEquals(lit(hover), 1, "the corner lights up under the pointer");
  const frame = hover.decorations.find((d) => d.style === "outline");
  assertEquals(frame?.kind, "handle", "and the frame shows, as the pointer is on it");
  assertEquals(frame?.opacity, 1);
  host.frame([ev(1, "down", corner(1))]);
  const grown = host.frame([ev(1, "move", corner(2)), ev(1, "up", corner(2))]);

  const after = quadOf(grown);
  assert(Math.abs(after.width - 2 * before.width) < 1e-3, `${after.width} wide`);
  assert(Math.abs(after.height - 2 * before.height) < 1e-3);
  assertEquals(after.center, before.center, "it grew about its center");
  assertEquals(surfaceOf(host, counter).version, version, "the app saw no input");

  const ray = rayTo(grown, host, counter, ...PLUS);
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
  const grab: Ray = { origin: { x: 0, y: 0, z: 0 }, direction: frameTop(panel) };

  host.frame([ev(1, "down", grab)], [wall]);
  const held = host.frame([ev(1, "move", grab)], [wall]);
  assertEquals(held.decorations.filter((d) => d.kind === "snap-guide").length, 1, "a guide shows on the wall");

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

// The mobile compositor on a phone-sized canvas, driven by touches at screen pixels.
const PHONE = { width: 390, height: 844 };

async function bootPhone() {
  const host = await Host.create("compositor-mobile", await mod<CompositorModule>("compositor-mobile"), load);
  const counter = await host.launch("counter", await mod<AppModule>("counter"));
  const color = await host.launch("color", await mod<AppModule>("color"));
  let time = 0;
  const screen = canvasScreen(PHONE.width, PHONE.height);
  const step = (input: SpatialEvent[] = []) => host.frame(input, [], { screen, time: time += 1000 / 60 });
  const settle = () => {
    let f = step();
    for (let i = 0; i < 90; i++) f = step();
    return f;
  };
  return { host, counter, color, step, settle, first: step() };
}

const touch = (x: number, y: number) => pixelRay(x, y, PHONE.width, PHONE.height);

/** The screen pixels a quad covers, seen from the camera at the origin. */
function onScreen(frame: Frame, surface: number) {
  const { quad } = frame.quads.find((q) => q.surface.id === surface)!;
  const s = canvasScreen(PHONE.width, PHONE.height);
  const perMetre = PHONE.height / s.height;
  const depth = -quad.center.z;
  const w = (quad.width / depth) * perMetre;
  const h = (quad.height / depth) * perMetre;
  const cx = PHONE.width / 2 + (quad.center.x / depth) * perMetre;
  const cy = PHONE.height / 2 - (quad.center.y / depth) * perMetre;
  return { x: cx - w / 2, y: cy - h / 2, w, h, cx, cy };
}

Deno.test("mobile: a tapped tile opens full screen and taps inside reach the app", async () => {
  const { host, counter, step, settle, first } = await bootPhone();
  const id = surfaceOf(host, counter).id;
  const tile = onScreen(first, id);
  assert(tile.w < PHONE.width / 2, "a tile on the home screen");
  step([ev(1, "down", touch(tile.cx, tile.cy))]);
  step([ev(1, "up", touch(tile.cx, tile.cy))]);
  assertEquals(digitCells(surfaceOf(host, counter).pixels), 12, "opening is not a tap on the app");

  const open = onScreen(settle(), id);
  assert(Math.abs(open.w - PHONE.width) < 1, `full width: ${open.w}`);
  const [px, py] = [open.x + (PLUS[0] / 256) * open.w, open.y + (PLUS[1] / 256) * open.h];
  step([ev(1, "down", touch(px, py))]);
  step([ev(1, "up", touch(px, py))]);
  assertEquals(digitCells(surfaceOf(host, counter).pixels), 8, "counter shows 1");
});

Deno.test("mobile: flicking an app's card away in the switcher stops the app", async () => {
  const { host, counter, color, step, settle } = await bootPhone();
  // Swipe up from the bottom edge of the home screen for the switcher.
  const x = PHONE.width / 2;
  step([ev(1, "down", touch(x, PHONE.height - 4))]);
  step([ev(1, "move", touch(x, PHONE.height - 100))]);
  step([ev(1, "up", touch(x, PHONE.height - 200))]);
  const cards = settle();
  const id = surfaceOf(host, counter).id;
  const card = onScreen(cards, id);

  step([ev(1, "down", touch(card.cx, card.cy))]);
  step([ev(1, "move", touch(card.cx, card.cy - 80))]);
  step([ev(1, "up", touch(card.cx, card.cy - 300))]);
  settle();
  assertEquals(host.apps().map((a) => a.owner), [color], "only the color app is left");
  assertEquals(host.registry.ownedBy(counter).length, 0, "its surface is released");
});

Deno.test("a dismissal names an app by any of its surfaces or volumes, and stops it once", () => {
  const r = new SurfaceRegistry();
  const owner = r.newOwner();
  const surface = r.create(owner, 4, 4);
  const volume = r.createVolume(owner, { x: 0.3, y: 0.3, z: 0.3 });
  const empty: FrameResult = {
    quads: [],
    deliveries: [],
    cursors: [],
    decorations: [],
    volumes: [],
    volumeDeliveries: [],
    dismissals: new Uint32Array([surface, volume]),
  };
  assertEquals(validateFrame(empty, r, []).dismissed, [owner]);
});

Deno.test("a component with an unauthorized import does not instantiate", async () => {
  const { host } = await boot();
  const count = host.registry.all().length;
  const rogue = await mod<AppModule>("rogue");
  await assertRejects(() => host.launch("rogue", rogue), TypeError, "test:fixtures/steal");
  host.frame([]);
  assertEquals(host.registry.all().length, count);
});

/** A clock the test moves by hand. `ms` is UTC; `offset` is seconds east of UTC. */
function fakeClock(ms: number, offset = 0): HostClock & { ms: number; offset: number } {
  return {
    ms,
    offset,
    now() {
      return this.ms;
    },
    utcOffset() {
      return this.offset;
    },
  };
}

/** 2026-12-07T00:00:00Z */
const DEC_7 = 1_796_601_600_000;

async function bootClock(clock: HostClock, compositor = mod<CompositorModule>("compositor")) {
  const faults: string[] = [];
  const host = await Host.create("compositor", await compositor, load, {
    onFault: (who) => faults.push(who),
  }, clock);
  const owner = await host.launch("clock", await mod<TimedVolumeAppModule>("clock"), "timed-volume-app");
  host.frame([]);
  return { host, owner, faults };
}

const volumeOf = (host: Host, owner: OwnerId) => host.registry.volumesOwnedBy(owner)[0];

Deno.test("the clock app redraws once each new second and not in between", async () => {
  const clock = fakeClock(DEC_7 + 100);
  const { host, owner, faults } = await bootClock(clock);
  const first = volumeOf(host, owner);
  const [v0, p0] = [first.version, first.mesh.positions];

  clock.ms += 800;
  host.frame([]);
  assertEquals(volumeOf(host, owner).version, v0, "same second, no tick");

  clock.ms += 200;
  host.frame([]);
  assertEquals(volumeOf(host, owner).version, v0 + 1, "next second ticks once");
  assertNotEquals(volumeOf(host, owner).mesh.positions, p0, "the seconds changed");
  host.frame([]);
  assertEquals(volumeOf(host, owner).version, v0 + 1);
  assertEquals(faults, []);
});

Deno.test("the clock app shows local time: the UTC offset is applied", async () => {
  // 00:00 UTC seen from UTC+9 is the same wall time as 09:00 UTC seen from UTC.
  const tokyo = await bootClock(fakeClock(DEC_7, 9 * 3600));
  const utc = await bootClock(fakeClock(DEC_7 + 9 * 3600 * 1000, 0));
  const midnight = await bootClock(fakeClock(DEC_7, 0));
  const dots = ({ host, owner }: { host: Host; owner: OwnerId }) => volumeOf(host, owner).mesh.positions;
  assertEquals(dots(tokyo), dots(utc));
  assertNotEquals(dots(tokyo), dots(midnight));
});

/** The real compositor, with what holds each volume up replaced by `support.now` if set. */
function steeredCompositor(support: { now?: VolumeSupport }): CompositorModule {
  return {
    async instantiate(getCore, imports) {
      const real = await (await mod<CompositorModule>("compositor")).instantiate(getCore, imports);
      return {
        ...real,
        compositor: {
          frame(...args) {
            const r = real.compositor.frame(...args);
            const now = support.now;
            return now ? { ...r, volumes: r.volumes.map((v) => ({ ...v, support: now })) } : r;
          },
        },
      };
    },
  };
}

Deno.test("a volume's app is told when what holds it up changes, and only then", async () => {
  const support: { now?: VolumeSupport } = {};
  const { host, owner, faults } = await bootClock(fakeClock(DEC_7), Promise.resolve(steeredCompositor(support)));
  // Dots of the shadow are the black vertices; the text is never black.
  const shadow = () => {
    const { colors } = volumeOf(host, owner).mesh;
    let n = 0;
    for (let i = 0; i < colors.length; i += 4) if (colors[i] + colors[i + 1] + colors[i + 2] === 0) n++;
    return n;
  };
  const version = () => volumeOf(host, owner).version;
  const v0 = version();
  assertEquals(shadow(), 0, "floating: no shadow");

  support.now = "floating";
  host.frame([]);
  assertEquals(version(), v0, "a volume starts floating, so that is no change");

  support.now = "resting";
  host.frame([]);
  assertEquals(version(), v0 + 1, "told once");
  assert(shadow() > 0, "resting on a surface, it casts a shadow");
  host.frame([]);
  assertEquals(version(), v0 + 1, "and not told again while it stays there");

  support.now = "mounted";
  host.frame([]);
  assertEquals(version(), v0 + 2);
  assertEquals(shadow(), 0, "on a wall: no shadow");
  assertEquals(faults, []);
});

Deno.test("the clock interface is granted only to timed launches", async () => {
  const { host } = await boot();
  const count = host.registry.all().length;
  const clock = await mod<AppModule>("clock");
  await assertRejects(() => host.launch("clock", clock), TypeError, "spatial:system/");
  // The clock also needs volumes, which a timed-app launch does not grant.
  await assertRejects(
    () => host.launch("clock", clock as unknown as TimedAppModule, "timed-app"),
    TypeError,
    "spatial:system/volumes",
  );
  // And the wall clock, which a volume-app launch does not grant.
  await assertRejects(
    () => host.launch("clock", clock as unknown as VolumeAppModule, "volume-app"),
    TypeError,
    "spatial:system/clock",
  );
  // A plain app launched as timed-app has no ticker to call.
  const counter = await mod<TimedAppModule>("counter");
  await assertRejects(() => host.launch("counter", counter, "timed-app"), TypeError, "spatial:system/ticker");
  host.frame([]);
  assertEquals(host.registry.all().length, count);
  assertEquals(host.registry.volumes(), []);
});

Deno.test("the volumes interface is granted only to volume-app launches", async () => {
  const { host } = await boot();
  const cube = await mod<AppModule>("cube");
  await assertRejects(() => host.launch("cube", cube), TypeError, "spatial:system/volumes");
  // A plain app launched as volume-app has no handler for volume events.
  const counter = await mod<VolumeAppModule>("counter");
  await assertRejects(
    () => host.launch("counter", counter, "volume-app"),
    TypeError,
    "spatial:system/volume-application",
  );
  host.frame([]);
  assertEquals(host.registry.volumes(), []);
});

Deno.test("clock binding gives whole seconds and rejects times it cannot represent", () => {
  const clock = bindClock(fakeClock(DEC_7 + 999, 3600));
  assertEquals(clock.now(), { seconds: BigInt(DEC_7 / 1000), nanoseconds: 0 });
  assertEquals(clock.utcOffset(clock.now()), 3600);
  assertThrows(() => clock.utcOffset({ seconds: 2n ** 62n, nanoseconds: 0 }), ClockError);
  const broken = bindClock(fakeClock(0, 0.5));
  assertThrows(() => broken.utcOffset({ seconds: 0n, nanoseconds: 0 }), ClockError);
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
  const handle = {
    center: v3(),
    orientation: turn,
    width: 1,
    height: 0.1,
    kind: "handle" as const,
    style: "outline" as const,
    opacity: 1,
  };
  const vol = r.createVolume(r.newOwner(), { x: 0.3, y: 0.3, z: 0.3 });
  const placement = { volumeId: vol, center: v3(), orientation: turn, scale: 1, support: "floating" as const };
  const ray = { origin: v3(), direction: v3(1) };
  const volumeDelivery = { volumeId: vol, event: { pointerId: 1, phase: "down" as const, ray, point: v3() } };
  const ok: FrameResult = {
    quads: [quad],
    deliveries: [delivery],
    cursors: [],
    decorations: [handle],
    volumes: [placement],
    volumeDeliveries: [volumeDelivery],
    dismissals: [],
  };
  const input = [ev(1, "down")];
  validateFrame(ok, r, input);
  assertEquals(validateFrame({ ...ok, focus: vol }, r, input).frame.focus?.id, vol, "a volume can have focus");
  // A frame of four strips around every panel the registry can hold, a four-strip snap
  // guide and a two-strip resize corner for every pointer, and a plate under every volume
  // is fine.
  const most = 4 * SURFACE_LIMITS.maxSurfaces + 6 * FRAME_LIMITS.maxPointers + VOLUME_LIMITS.maxVolumes;
  validateFrame({ ...ok, decorations: Array(most).fill(handle) }, r, input);
  // The 0.3 m cube may be drawn as large as the limit allows, and as small as wanted.
  const largest = VOLUME_LIMITS.maxPlacedSize / 0.3;
  validateFrame({ ...ok, volumes: [{ ...placement, scale: largest * 0.999 }] }, r, input);
  validateFrame({ ...ok, volumes: [{ ...placement, scale: 0.01 }] }, r, input);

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
    ["decoration rotation with Infinity", {
      ...ok,
      decorations: [{ ...handle, orientation: { ...turn, y: Infinity } }],
    }],
    ["NaN decoration", { ...ok, decorations: [{ ...handle, center: v3(NaN) }] }],
    ["NaN decoration opacity", { ...ok, decorations: [{ ...handle, opacity: NaN }] }],
    ["decoration opacity above 1", { ...ok, decorations: [{ ...handle, opacity: 1.5 }] }],
    ["negative decoration opacity", { ...ok, decorations: [{ ...handle, opacity: -0.1 }] }],
    ["zero-size decoration", { ...ok, decorations: [{ ...handle, height: 0 }] }],
    ["huge decoration", { ...ok, decorations: [{ ...handle, width: 1e6 }] }],
    ["too many decorations", { ...ok, decorations: Array(FRAME_LIMITS.maxDecorations + 1).fill(handle) }],
    ["unknown volume", { ...ok, volumes: [{ ...placement, volumeId: 99 }] }],
    ["a surface placed as a volume", { ...ok, volumes: [{ ...placement, volumeId: id }] }],
    ["duplicate volume", { ...ok, volumes: [placement, placement] }],
    ["NaN volume center", { ...ok, volumes: [{ ...placement, center: v3(NaN) }] }],
    ["volume rotation that scales", { ...ok, volumes: [{ ...placement, orientation: { ...turn, w: 2 } }] }],
    ["volume scale of zero", { ...ok, volumes: [{ ...placement, scale: 0 }] }],
    ["unknown volume support", {
      ...ok,
      volumes: [{ ...placement, support: "orbiting" as unknown as VolumeSupport }],
    }],
    ["negative volume scale", { ...ok, volumes: [{ ...placement, scale: -1 }] }],
    ["NaN volume scale", { ...ok, volumes: [{ ...placement, scale: NaN }] }],
    ["volume scaled past the limit", {
      ...ok,
      volumes: [{ ...placement, scale: (VOLUME_LIMITS.maxPlacedSize / 0.3) * 1.01 }],
    }],
    ["volume delivery to unknown volume", { ...ok, volumeDeliveries: [{ ...volumeDelivery, volumeId: 99 }] }],
    ["volume delivery to a surface", { ...ok, volumeDeliveries: [{ ...volumeDelivery, volumeId: id }] }],
    ["volume delivery for absent pointer", {
      ...ok,
      volumeDeliveries: [{ ...volumeDelivery, event: { ...volumeDelivery.event, pointerId: 5 } }],
    }],
    ["too many volume deliveries", { ...ok, volumeDeliveries: [volumeDelivery, volumeDelivery, volumeDelivery] }],
    ["NaN volume ray", {
      ...ok,
      volumeDeliveries: [{ ...volumeDelivery, event: { ...volumeDelivery.event, ray: { ...ray, origin: v3(NaN) } } }],
    }],
    ["Infinite volume point", {
      ...ok,
      volumeDeliveries: [{ ...volumeDelivery, event: { ...volumeDelivery.event, point: v3(Infinity) } }],
    }],
    ["dismissal of an unknown surface", { ...ok, dismissals: [99] }],
    ["too many dismissals", {
      ...ok,
      dismissals: Array(SURFACE_LIMITS.maxSurfaces + VOLUME_LIMITS.maxVolumes + 1).fill(id),
    }],
    ["NaN cursor", {
      ...ok,
      cursors: [{ pointerId: 1, ray: { origin: v3(), direction: v3(NaN) }, end: v3(), hit: false }],
    }],
  ];
  for (const [what, result, events] of bad) {
    assertThrows(() => validateFrame(result, r, events ?? input), FrameError, undefined, what);
  }
});

/** A cube of side 2h as positions, normals, colors and indices, with one triangle per face. */
function boxMesh(h: number) {
  const positions = new Float32Array([-h, -h, h, h, -h, h, 0, h, h]);
  return {
    positions,
    normals: new Float32Array([0, 0, 1, 0, 0, 1, 0, 0, 1]),
    colors: new Uint8Array(12).fill(255),
    indices: new Uint32Array([0, 1, 2]),
  };
}

Deno.test("registry checks volume sizes, meshes, colliders, quotas and ownership", () => {
  const r = new SurfaceRegistry();
  const a = r.newOwner();
  const b = r.newOwner();
  const size = { x: 0.2, y: 0.2, z: 0.2 };
  assertThrows(() => r.createVolume(a, { ...size, y: 0 }), SurfaceError);
  assertThrows(() => r.createVolume(a, { ...size, z: VOLUME_LIMITS.maxSize + 1 }), SurfaceError);
  assertThrows(() => r.createVolume(a, { ...size, x: NaN }), SurfaceError);
  const surface = r.create(a, 1, 1);
  const id = r.createVolume(a, size);
  assert(id > surface, "surfaces and volumes share one ID space");
  assertEquals(r.get(id as never), undefined);

  const good = boxMesh(0.1);
  r.updateVolume(a, id, good);
  assertEquals(r.getVolume(id)!.version, 1);
  good.positions[0] = 0.05;
  assertEquals(r.getVolume(id)!.mesh.positions[0], Math.fround(-0.1), "the registry keeps its own copy");

  const bad: [string, () => void][] = [
    [
      "vertex outside the box",
      () => r.updateVolume(a, id, { ...good, positions: new Float32Array([0.2, 0, 0, 0, 0, 0, 0, 0, 0]) }),
    ],
    [
      "NaN vertex",
      () => r.updateVolume(a, id, { ...good, positions: new Float32Array([NaN, 0, 0, 0, 0, 0, 0, 0, 0]) }),
    ],
    ["partial vertex", () => r.updateVolume(a, id, { ...good, positions: new Float32Array(8) })],
    ["index past the end", () => r.updateVolume(a, id, { ...good, indices: new Uint32Array([0, 1, 3]) })],
    ["partial triangle", () => r.updateVolume(a, id, { ...good, indices: new Uint32Array([0, 1]) })],
    ["too few normals", () => r.updateVolume(a, id, { ...good, normals: new Float32Array(6) })],
    ["NaN normal", () => r.updateVolume(a, id, { ...good, normals: new Float32Array(9).fill(NaN) })],
    ["too few colors", () => r.updateVolume(a, id, { ...good, colors: new Uint8Array(8) })],
    ["plain array", () => r.updateVolume(a, id, { ...good, indices: [0, 1, 2] as unknown as Uint32Array })],
    ["someone else's volume", () => r.updateVolume(b, id, good)],
    [
      "collider outside the box",
      () => r.setCollider(a, id, { positions: new Float32Array(9).fill(1), indices: new Uint32Array([0, 1, 2]) }),
    ],
    ["collider too fine", () =>
      r.setCollider(a, id, {
        positions: new Float32Array(9),
        indices: new Uint32Array(3 * (VOLUME_LIMITS.maxColliderTriangles + 1)),
      })],
    ["someone else's collider", () => r.setCollider(b, id, { positions: good.positions, indices: good.indices })],
    ["someone else's release", () => r.releaseVolume(b, id)],
  ];
  for (const [what, call] of bad) assertThrows(call, SurfaceError, undefined, what);
  assertEquals(r.getVolume(id)!.version, 1, "a rejected update changes nothing");

  r.createVolume(a, size);
  assertThrows(() => r.createVolume(a, size), SurfaceError, "for this component");
  while (r.volumes().length < VOLUME_LIMITS.maxVolumes) r.createVolume(r.newOwner(), size);
  assertThrows(() => r.createVolume(r.newOwner(), size), SurfaceError, "too many volumes");
  r.releaseOwner(a);
  assertEquals(r.volumesOwnedBy(a), []);
  assertEquals(r.ownedBy(a), []);
});

Deno.test("one instance's volume handle is useless to another instance", () => {
  const r = new SurfaceRegistry();
  const A = bindVolumes(r, r.newOwner()).Volume;
  const B = bindVolumes(r, r.newOwner()).Volume;
  const a = new A({ x: 0.2, y: 0.2, z: 0.2 });
  assertThrows(() => B.prototype.update.call(a, boxMesh(0.1)), TypeError);
  assertThrows(() => B.prototype[Symbol.dispose].call(a), TypeError);
  assertEquals(r.volumes().length, 1);
});

Deno.test("a click on the cube's collider reaches only the cube, which repaints that face", async () => {
  const host = await Host.create("compositor", await mod<CompositorModule>("compositor"), load);
  const counter = await host.launch("counter", await mod<AppModule>("counter"));
  const cube = await host.launch("cube", await mod<VolumeAppModule>("cube"), "volume-app");
  const first = host.frame([]);
  const [{ volume, placement }] = first.volumes;
  assertEquals(volume.owner, cube);
  const counterPixels = surfaceOf(host, counter).pixels;
  const before = volume.mesh.colors.slice();

  const at = { origin: { x: 0, y: 0, z: 0 }, direction: placement.center };
  const down = host.frame([ev(1, "down", at)]);
  assertEquals(down.focus, volume);
  host.frame([ev(1, "up", at)]);
  const after = host.registry.getVolume(volume.id)!;
  assertEquals(after.version, 2, "the cube drew again");
  // The ray through the cube's center lands on its front face, and only that face changes.
  const changed = [...after.mesh.colors].filter((c, i) => c !== before[i]).length;
  assertEquals(changed, 4 * 3, "four corners of one face, red green and blue");
  assertEquals(surfaceOf(host, counter).pixels, counterPixels, "the counter saw nothing");
});

Deno.test("a volume pulled larger by its plate's corner is drawn scaled and still takes clicks", async () => {
  const host = await Host.create("compositor", await mod<CompositorModule>("compositor"), load);
  await host.launch("cube", await mod<VolumeAppModule>("cube"), "volume-app");
  const first = host.frame([]);
  const [{ volume, placement }] = first.volumes;
  assertEquals(placement.scale, 1);
  const { x: side } = volume.size;
  const { right, up } = axes(placement.orientation);
  const front = {
    x: right.y * up.z - right.z * up.y,
    y: right.z * up.x - right.x * up.z,
    z: right.x * up.y - right.y * up.x,
  };
  // The middle of the plate's rim at its front-right corner, for the cube `k` times as large.
  // The plate lies 1 cm under the box and stays put while the box grows up from it.
  const corner = (k: number): Ray => {
    const out = k * side / 2 + 0.02;
    const c = placement.center;
    const down = side / 2 + 0.01;
    return {
      origin: { x: 0, y: 0, z: 0 },
      direction: {
        x: c.x + (right.x + front.x) * out - up.x * down,
        y: c.y + (right.y + front.y) * out - up.y * down,
        z: c.z + (right.z + front.z) * out - up.z * down,
      },
    };
  };
  host.frame([ev(1, "down", corner(1))]);
  const grown = host.frame([ev(1, "move", corner(2)), ev(1, "up", corner(2))]);
  const after = grown.volumes[0].placement;
  assert(Math.abs(after.scale - 2) < 1e-3, `scale ${after.scale}`);
  assert(Math.abs(after.center.y - (placement.center.y + side / 2)) < 1e-3, "it grew up from its plate");
  assertEquals(host.registry.getVolume(volume.id)!.version, 1, "the cube saw no input");

  const at = { origin: { x: 0, y: 0, z: 0 }, direction: after.center };
  host.frame([ev(2, "down", at)]);
  host.frame([ev(2, "up", at)]);
  assertEquals(host.registry.getVolume(volume.id)!.version, 2, "a click on the larger cube reaches it");
});

Deno.test("two hands on the cube's plate scale it by how far apart they move", async () => {
  const host = await Host.create("compositor", await mod<CompositorModule>("compositor"), load);
  await host.launch("cube", await mod<VolumeAppModule>("cube"), "volume-app");
  const [{ volume, placement }] = host.frame([]).volumes;
  const { x: side } = volume.size;
  const { right, up } = axes(placement.orientation);
  const front = {
    x: right.y * up.z - right.z * up.y,
    y: right.z * up.x - right.x * up.z,
    z: right.x * up.y - right.y * up.x,
  };
  // Two spots on the rim of the plate, 1 cm under the box: the middle of its front edge and
  // its front-left corner. Each hand points at its spot from beside the viewer.
  const out = side / 2 + 0.02;
  const c = placement.center;
  const spot = (sideways: number): Vec3 => ({
    x: c.x + front.x * out + right.x * sideways - up.x * (side / 2 + 0.01),
    y: c.y + front.y * out + right.y * sideways - up.y * (side / 2 + 0.01),
    z: c.z + front.z * out + right.z * sideways - up.z * (side / 2 + 0.01),
  });
  const spots = [spot(0), spot(-out)];
  const hands = [{ x: 0.2, y: -0.3, z: -0.4 }, { x: -0.2, y: -0.3, z: -0.4 }];
  const ray = (hand: Vec3, to: Vec3): Ray => ({
    origin: hand,
    direction: { x: to.x - hand.x, y: to.y - hand.y, z: to.z - hand.z },
  });
  host.frame([ev(1, "down", ray(hands[0], spots[0]))]);
  host.frame([ev(2, "down", ray(hands[1], spots[1]))]);
  // Move each hand away from the other, so the held spots end up twice as far apart.
  const half = { x: (spots[1].x - spots[0].x) / 2, y: (spots[1].y - spots[0].y) / 2, z: (spots[1].z - spots[0].z) / 2 };
  const shift = (v: Vec3, k: number): Vec3 => ({ x: v.x + half.x * k, y: v.y + half.y * k, z: v.z + half.z * k });
  const apart = [-1, 1].map((k, i) => ({ ...ray(hands[i], spots[i]), origin: shift(hands[i], k) }));
  const grown = host.frame([ev(1, "move", apart[0]), ev(2, "move", apart[1])]);
  const after = grown.volumes[0].placement;
  assert(Math.abs(after.scale - 2) < 1e-3, `scale ${after.scale}`);
  host.frame([ev(1, "up", apart[0]), ev(2, "up", apart[1])]);
  assertEquals(host.registry.getVolume(volume.id)!.version, 1, "the cube saw no input");
  assertEquals(host.frame([]).volumes[0].placement.scale, after.scale, "it keeps its size");
});

Deno.test("replacing the compositor cancels a press on a volume too", async () => {
  const host = await Host.create("compositor", await mod<CompositorModule>("compositor"), load);
  const real = await mod<VolumeAppModule>("cube");
  // The cube shows nothing for a press, so watch what reaches it.
  const seen: string[] = [];
  const spied: VolumeAppModule = {
    async instantiate(getCore, imports) {
      const exports = await real.instantiate(getCore, imports);
      const inner = exports.volumeApplication;
      return {
        ...exports,
        volumeApplication: {
          onVolumePointer(event) {
            seen.push(`${event.pointerId}:${event.phase}`);
            inner.onVolumePointer(event);
          },
          onVolumeSupport: (support) => inner.onVolumeSupport(support),
        },
      };
    },
  };
  await host.launch("cube", spied, "volume-app");
  const [{ placement }] = host.frame([]).volumes;
  const at = { origin: { x: 0, y: 0, z: 0 }, direction: placement.center };
  host.frame([ev(1, "down", at)]);
  await host.replaceCompositor("compositor", await mod<CompositorModule>("compositor"));
  host.frame([]);
  assertEquals(seen, ["1:down", "1:cancel"]);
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

// ---------------------------------------------------------------------------------------------
// Saved data, and the two todo apps that keep it.

Deno.test("saved data is kept apart by app name and held to its limits", () => {
  const backend = new MemoryStorage();
  const data = new AppData(backend);
  const a = bindStorage(data, "a");
  const b = bindStorage(data, "b");
  const bytes = (n: number, v = 1) => new Uint8Array(n).fill(v);
  assertEquals(a.get("k"), undefined);
  a.set("k", bytes(3));
  assertEquals(a.get("k"), bytes(3));
  assertEquals(b.get("k"), undefined, "another app cannot read it");
  // A second copy of the same app shares it.
  assertEquals(bindStorage(data, "a").get("k"), bytes(3));
  assertEquals(backend.data.get("a")?.get("k"), bytes(3), "every save reaches the backend");

  assertThrows(() => a.set("", bytes(1)), StorageError, "1–64 bytes");
  assertThrows(() => a.get("é".repeat(33)), StorageError, "1–64 bytes");
  assertThrows(() => a.set("big", bytes(STORAGE_LIMITS.maxValueBytes + 1)), StorageError, "too large");
  assertThrows(() => a.set("k", "text" as unknown as Uint8Array), StorageError, "bytes");
  // Four full values and their keys come to more than an app may keep.
  for (let i = 0; i < 3; i++) a.set(`v${i}`, bytes(STORAGE_LIMITS.maxValueBytes));
  assertThrows(() => a.set("v3", bytes(STORAGE_LIMITS.maxValueBytes)), StorageError, "over its limit");
  assertEquals(a.get("v3"), undefined, "a refused save keeps nothing");
  // Replacing a value counts only the new one.
  a.set("v0", bytes(STORAGE_LIMITS.maxValueBytes, 2));
  for (let i = 0; i < STORAGE_LIMITS.maxKeysPerApp - 1; i++) b.set(`n${i}`, bytes(1));
  b.set("k", bytes(1));
  assertThrows(() => b.set("one-too-many", bytes(1)), StorageError, "too many keys");
  b.delete("k");
  b.delete("k");
  assertEquals(backend.data.get("b")?.has("k"), false);
  b.set("one-too-many", bytes(1));
});

Deno.test("the browser backend writes base64 entries per app and reads back only its own", () => {
  const entries = new Map<string, string>();
  const store = {
    get length() {
      return entries.size;
    },
    key: (i: number) => [...entries.keys()][i] ?? null,
    getItem: (k: string) => entries.get(k) ?? null,
    setItem: (k: string, v: string) => void entries.set(k, v),
    removeItem: (k: string) => void entries.delete(k),
  };
  const web = new WebStorageBackend(store);
  const value = Uint8Array.from({ length: 20000 }, (_, i) => i % 251);
  web.save("todo-board", "tasks", value);
  web.save("todo-board", "a:b", new Uint8Array([1]));
  web.save("todo-board2", "tasks", new Uint8Array([2]));
  entries.set("spatial-os:storage:todo-board:junk", "not base64!");
  assertEquals(entries.get("spatial-os:storage:todo-board:a:b"), "AQ==");
  const loaded = web.load("todo-board");
  assertEquals([...loaded.keys()].sort(), ["a:b", "tasks"]);
  assertEquals(loaded.get("tasks"), value);
  web.save("todo-board", "tasks", undefined);
  assertEquals(web.load("todo-board").has("tasks"), false);
  // A store that refuses writes leaves the app running on what it has in memory.
  const full = new WebStorageBackend({
    ...store,
    setItem: () => {
      throw new DOMException("full", "QuotaExceededError");
    },
  });
  full.save("x", "k", new Uint8Array([1]));
});

Deno.test("storage is granted only to stored launches", async () => {
  const host = await Host.create("compositor", await mod<CompositorModule>("compositor"), load);
  const board = await mod<TimedVolumeAppModule>("todo-board");
  await assertRejects(
    () => host.launch("todo-board", board, "timed-volume-app"),
    TypeError,
    "spatial:system/storage",
  );
});

/** Where a point in a volume's own coordinates is in the room, and a ray to it from the origin. */
function volumeRay(placement: Frame["volumes"][number]["placement"], p: Vec3): Ray {
  const { right, up } = axes(placement.orientation);
  const forward = {
    x: right.y * up.z - right.z * up.y,
    y: right.z * up.x - right.x * up.z,
    z: right.x * up.y - right.y * up.x,
  };
  const k = placement.scale;
  const c = placement.center;
  const at = (axis: "x" | "y" | "z") => c[axis] + (right[axis] * p.x + up[axis] * p.y + forward[axis] * p.z) * k;
  return { origin: { x: 0, y: 0, z: 0 }, direction: { x: at("x"), y: at("y"), z: at("z") } };
}

/** The text a todo app saved, one task per line after the two header lines. */
function savedTasks(storage: MemoryStorage, app: string) {
  const bytes = storage.data.get(app)?.get("tasks");
  return bytes ? new TextDecoder().decode(bytes).split("\n").slice(2).filter(Boolean) : [];
}

/** Monday 2026-12-07 at noon, UTC. */
const MONDAY_NOON = DEC_7 + 12 * 3600 * 1000;
const DEC_7_DAY = Math.floor(DEC_7 / 86_400_000);

async function bootTodo(
  app: "todo-board" | "todo-orbit",
  storage = new MemoryStorage(),
  clock = fakeClock(MONDAY_NOON),
) {
  const faults: string[] = [];
  const host = await Host.create(
    "compositor",
    await mod<CompositorModule>("compositor"),
    load,
    {
      onFault: (who, e) => faults.push(`${who}: ${e}`),
    },
    clock,
    storage,
  );
  const owner = await host.launch(app, await mod<StoredTimedVolumeAppModule>(app), "stored-timed-volume-app");
  const first = host.frame([]);
  const placed = first.volumes.find((v) => v.volume.owner === owner)!;
  const click = (p: Vec3) => {
    const ray = volumeRay(placed.placement, p);
    host.frame([ev(1, "down", ray)]);
    host.frame([ev(1, "up", ray)]);
  };
  return { host, owner, storage, clock, faults, placed, click };
}

/** Clicks keys of the keyboard panel, by the characters on them, then OK. */
function typeOnKeyboard(host: Host, owner: OwnerId, text: string) {
  const rows = ["1234567890", "QWERTYUIOP", "ASDFGHJKL-", "ZXCVBNM.!?"];
  const press = (px: number, py: number) => {
    const frame = host.frame([]);
    const ray = rayTo(frame, host, owner, px, py);
    host.frame([ev(2, "down", ray)]);
    host.frame([ev(2, "up", ray)]);
  };
  for (const ch of text) {
    const r = rows.findIndex((row) => row.includes(ch));
    press(3 + rows[r].indexOf(ch) * 25 + 12, 56 + r * 26 + 12);
  }
  press(191 + 31, 56 + 4 * 26 + 12);
}

const TEAL = [95, 175, 163];
function vertices(mesh: { colors: Uint8Array }, [r, g, b]: number[]) {
  let n = 0;
  for (let i = 0; i < mesh.colors.length; i += 4) {
    if (mesh.colors[i] === r && mesh.colors[i + 1] === g && mesh.colors[i + 2] === b) n++;
  }
  return n;
}

Deno.test("the board starts with the welcome cards, saves a finished card and finds it again", async () => {
  const { host, owner, storage, faults, click } = await bootTodo("todo-board");
  assertEquals(savedTasks(storage, "todo-board"), [
    `0 ${DEC_7_DAY} - PRESS TO FINISH`,
    `1 ${DEC_7_DAY} - DRAG TO MOVE`,
    `2 ${DEC_7_DAY + 6} - PRESS + TO ADD`,
    "3 - - SOMEDAY",
  ]);
  assertEquals(vertices(volumeOf(host, owner).mesh, TEAL), 0);
  // The first card of the TODAY column, on the front of the cards.
  click({ x: -0.29, y: 0.185, z: -0.012 });
  assertEquals(savedTasks(storage, "todo-board")[0], `0 ${DEC_7_DAY} ${DEC_7_DAY} PRESS TO FINISH`);
  assertEquals(vertices(volumeOf(host, owner).mesh, TEAL), 24, "the card turned teal: six faces");
  assertEquals(faults, []);

  // A new run with the same saved data shows the card still done.
  const again = await bootTodo("todo-board", storage);
  assertEquals(vertices(volumeOf(again.host, again.owner).mesh, TEAL), 24);
  assertEquals(savedTasks(storage, "todo-board")[0], `0 ${DEC_7_DAY} ${DEC_7_DAY} PRESS TO FINISH`);
  // The next day it has come off the board.
  const tomorrow = await bootTodo("todo-board", storage, fakeClock(MONDAY_NOON + 86_400_000));
  assertEquals(savedTasks(storage, "todo-board").length, 3);
  assertEquals(tomorrow.faults, []);
});

Deno.test("dragging a card to another column changes when it is due", async () => {
  const { host, storage, faults, placed } = await bootTodo("todo-board");
  const from = volumeRay(placed.placement, { x: -0.29, y: 0.097, z: -0.012 });
  const to = volumeRay(placed.placement, { x: 0.29, y: 0.185, z: -0.012 });
  host.frame([ev(1, "down", from)]);
  host.frame([ev(1, "move", to)]);
  host.frame([ev(1, "up", to)]);
  // DRAG TO MOVE, the second card of TODAY, is now the first of LATER, with no date.
  assertEquals(savedTasks(storage, "todo-board"), [
    `0 ${DEC_7_DAY} - PRESS TO FINISH`,
    `2 ${DEC_7_DAY + 6} - PRESS + TO ADD`,
    "1 - - DRAG TO MOVE",
    "3 - - SOMEDAY",
  ]);
  assertEquals(faults, []);
});

Deno.test("the board's + opens a keyboard panel, and OK adds the card and closes the panel", async () => {
  const { host, owner, storage, faults, click } = await bootTodo("todo-board");
  assertEquals(host.registry.ownedBy(owner).length, 0);
  // TODAY has two cards, so its + is in the third row.
  click({ x: -0.29, y: 0.185 - 2 * 0.088, z: -0.012 });
  host.frame([]);
  assertEquals(host.registry.ownedBy(owner).length, 1, "the keyboard panel opened");
  typeOnKeyboard(host, owner, "GYM");
  host.frame([]);
  assertEquals(host.registry.ownedBy(owner).length, 0, "and closed again");
  assertEquals(savedTasks(storage, "todo-board").at(-1), `4 ${DEC_7_DAY} - GYM`);
  assertEquals(faults, []);
});

/** The centres of the orbit's collider shapes: the core first, then each planet. */
function shapes(host: Host, owner: OwnerId): Vec3[] {
  const p = volumeOf(host, owner).collider.positions;
  const out: Vec3[] = [];
  for (let i = 0; i < p.length; i += 18) {
    const c = { x: 0, y: 0, z: 0 };
    for (let j = i; j < i + 18; j += 3) {
      c.x += p[j] / 6;
      c.y += p[j + 1] / 6;
      c.z += p[j + 2] / 6;
    }
    out.push(c);
  }
  return out;
}

Deno.test("the orbit picks a planet with one press and finishes it with a second", async () => {
  const { host, owner, storage, faults, click, clock } = await bootTodo("todo-orbit");
  const [core, ...planets] = shapes(host, owner);
  assertEquals(planets.length, 4, "the four welcome tasks");
  assert(Math.abs(core.y + 0.03) < 1e-6, "the core is first");
  // The frontmost of today's two planets, so nothing is in front of it.
  const today = planets.slice(0, 2);
  const target = today[0].z > today[1].z ? 0 : 1;
  click(today[target]);
  assertEquals(savedTasks(storage, "todo-orbit")[target].split(" ")[2], "-", "a first press only picks");
  click(today[target]);
  assertEquals(savedTasks(storage, "todo-orbit")[target].split(" ")[2], `${DEC_7_DAY}`, "a second finishes");
  assertEquals(shapes(host, owner).length, 4, "the finished planet left the collider");
  // It drifts out over the next seconds and is gone after three.
  const before = volumeOf(host, owner).version;
  clock.ms += 1000;
  host.frame([]);
  assertEquals(volumeOf(host, owner).version, before + 1, "the rings turn each second");
  assertEquals(faults, []);
});

Deno.test("the orbit's core opens the keyboard, and a planet dragged out goes to a later ring", async () => {
  const { host, owner, storage, faults, click, placed } = await bootTodo("todo-orbit");
  click({ x: 0, y: -0.03, z: 0 });
  host.frame([]);
  assertEquals(host.registry.ownedBy(owner).length, 1, "the keyboard panel opened");
  typeOnKeyboard(host, owner, "TAX");
  host.frame([]);
  assertEquals(host.registry.ownedBy(owner).length, 0);
  assertEquals(savedTasks(storage, "todo-orbit").at(-1), `4 ${DEC_7_DAY} - TAX`);

  // Drag a TODAY planet out to the far side of the LATER ring, in the rings' plane.
  const [, ...planets] = shapes(host, owner);
  const today = planets.slice(0, 3);
  const i = today.reduce((best, p, k) => (p.z > today[best].z ? k : best), 0);
  const id = Number(
    savedTasks(storage, "todo-orbit").filter((l) => l.split(" ")[1] === `${DEC_7_DAY}`)[i]?.split(" ")[0],
  );
  // On the rings' plane, which passes through the core, at the LATER ring's radius.
  const far = { x: 0.245, y: -0.03, z: 0 };
  host.frame([ev(1, "down", volumeRay(placed.placement, today[i]))]);
  host.frame([ev(1, "move", volumeRay(placed.placement, far))]);
  host.frame([ev(1, "up", volumeRay(placed.placement, far))]);
  const line = savedTasks(storage, "todo-orbit").find((l) => l.startsWith(`${id} `))!;
  assertEquals(line.split(" ")[1], "-", `${line} has no date after the drop on LATER`);
  assertEquals(faults, []);
});
