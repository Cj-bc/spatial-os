// Drives the spatial-os desktop page in a headless Edge started by launch.ps1, over the
// Chrome DevTools Protocol, with real mouse and keyboard events. Panels and volumes are
// located from the frame the host last drew, so nothing depends on a fixed layout.
//
// Usage (from the repo root):
//   deno run --no-config --allow-net=127.0.0.1 --allow-write=.verify \
//     .claude/skills/verify-spatial-os/scripts/drive.ts [--cdp 19333] [--port 18443] <command> [args]
// Commands: see HELP below. Every command prints one JSON object on stdout and exits 1 on failure.

const HELP = `commands:
  doctor                         page reachable, host ready, apps and compositor listed
  state                          compositor, running apps, panel/volume placement, status line
  click-panel <app> <px> <py>    real click at panel pixel (0..width, 0..height, origin top-left)
  click-volume <app> <x> <y> <z> real click at a volume-local point in metres (box centre is 0,0,0)
  drag-panel <app> <dx> <dy>     press the panel's top frame strip, move by dx,dy CSS px, release
  pixel <app> <px> <py>          RGBA of the app's surface at that pixel
  count <app> <r,g,b>            how many surface pixels have exactly that colour
  volume-colors <app>            per-vertex colour histogram of the app's volume mesh
  add <app>                      pick <app> in the "App to add" menu and press Add
  close <app>                    press the x of the first running <app> in the panel
  compositor <name>              pick <name> in the Compositor menu (compositor | compositor-vertical)
  screenshot <file.png>          capture the page (path must be under .verify/)
  occlusion-flicker [frames] [seed] [hand m] [wall m] [leave]
                                 draw the current scene over a synthetic noisy hand edge as sensed
                                 depth, and report how much each pixel's alpha changes per frame
                                 and how many pixels away from the edge are left half transparent
  --nth N (click-panel, click-volume, drag-panel, pixel, count, close): pick the Nth instance, 0-based`;

type Vec3 = { x: number; y: number; z: number };
type Quat = Vec3 & { w: number };

const argv = [...Deno.args];
const flag = (name: string, dflt: string) => {
  const i = argv.indexOf(name);
  if (i < 0) return dflt;
  const [, v] = argv.splice(i, 2);
  return v;
};
const cdpPort = flag("--cdp", "19333");
const pagePort = flag("--port", "18443");
const nth = Number(flag("--nth", "0"));
const [cmd, ...rest] = argv;

const out = (o: unknown) => console.log(JSON.stringify(o, null, 2));
const fail = (msg: string, extra: Record<string, unknown> = {}): never => {
  out({ ok: false, error: msg, ...extra });
  Deno.exit(1);
};
if (!cmd || cmd === "help") {
  console.log(HELP);
  Deno.exit(cmd ? 0 : 1);
}

// --- CDP plumbing -------------------------------------------------------------------------
const targets = await fetch(`http://127.0.0.1:${cdpPort}/json/list`).then((r) => r.json()).catch(() =>
  fail(`no DevTools endpoint on 127.0.0.1:${cdpPort}; run launch.ps1 first`)
);
const page = targets.find((t: { type: string; url: string }) =>
  t.type === "page" && t.url.startsWith(`http://localhost:${pagePort}`)
);
if (!page) fail(`no page on http://localhost:${pagePort} in this browser`, { targets: targets.map((t: { url: string }) => t.url) });
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((r, j) => (ws.onopen = r, ws.onerror = j));
let seq = 0;
const pending = new Map<number, (v: { result?: unknown; error?: { message: string } }) => void>();
ws.onmessage = (m) => {
  const msg = JSON.parse(m.data);
  pending.get(msg.id)?.(msg);
};
// deno-lint-ignore no-explicit-any -- CDP results are untyped JSON
const send = async (method: string, params: Record<string, unknown> = {}): Promise<any> => {
  const msg = await new Promise<{ result?: unknown; error?: { message: string } }>((r) => {
    pending.set(++seq, r);
    ws.send(JSON.stringify({ id: seq, method, params }));
  });
  if (msg.error) fail(`${method}: ${msg.error.message}`);
  return msg.result;
};
// deno-lint-ignore no-explicit-any -- page values are untyped JSON
const evaluate = async (expression: string): Promise<any> => {
  const r = await send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true });
  if (r.exceptionDetails) fail(`page threw: ${r.exceptionDetails.exception?.description ?? r.exceptionDetails.text}`);
  return r.result.value;
};
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
/** Waits for n animation frames, so the host has run its frame loop that many times. */
const frames = (n = 3) =>
  evaluate(`new Promise((r) => { let k = ${n}; const f = () => (--k ? requestAnimationFrame(f) : r(0)); requestAnimationFrame(f); })`);

// --- Observation: the last frame the host returned ----------------------------------------
// Shadows host.frame on the instance to remember its result. It reads; it changes nothing the
// compositor or apps see. Installed once per page load.
const TAP = `(() => {
  const h = globalThis.spatial?.host;
  if (!h) return false;
  if (!Object.hasOwn(h, "frame")) {
    const real = h.frame.bind(h);
    h.frame = (...a) => (h.__lastFrame = real(...a));
  }
  return true;
})()`;

async function ready() {
  const deadline = Date.now() + 20000;
  while (Date.now() < deadline) {
    const s = await evaluate(`({ status: document.getElementById("status")?.textContent, has: !!globalThis.spatial })`);
    if (s.has && (await evaluate(TAP))) {
      await frames(3);
      return s.status as string;
    }
    await sleep(250);
  }
  return fail("page never exposed globalThis.spatial (did main.ts fail to load? check the status line)");
}

interface Placed {
  app: string;
  owner: number;
  kind: "panel" | "volume";
  center: Vec3;
  orientation: Quat;
  width: number; // metres (panel) or box size x (volume)
  height: number;
  depth?: number;
  pixels?: { width: number; height: number };
}

async function scene() {
  return await evaluate(`(() => {
    const h = spatial.host, f = h.__lastFrame;
    const names = new Map(h.apps().map((a) => [a.owner, a.name]));
    return {
      compositor: h.compositorName,
      status: document.getElementById("status").textContent,
      apps: h.apps().map((a) => ({ name: a.name, owner: a.owner })),
      viewport: [innerWidth, innerHeight],
      placed: !f ? [] : [
        ...f.quads.map(({ surface, quad }) => ({ app: names.get(surface.owner), owner: surface.owner, kind: "panel",
          center: quad.center, orientation: quad.orientation, width: quad.width, height: quad.height,
          pixels: { width: surface.width, height: surface.height } })),
        ...f.volumes.map(({ volume, placement }) => ({ app: names.get(volume.owner), owner: volume.owner, kind: "volume",
          center: placement.center, orientation: placement.orientation,
          width: volume.size.x, height: volume.size.y, depth: volume.size.z })),
      ],
    };
  })()`) as { compositor: string; status: string; apps: { name: string; owner: number }[]; viewport: [number, number]; placed: Placed[] };
}

const rotate = (q: Quat, v: Vec3): Vec3 => {
  // v' = v + 2w(q×v) + 2 q×(q×v)
  const cx = q.y * v.z - q.z * v.y, cy = q.z * v.x - q.x * v.z, cz = q.x * v.y - q.y * v.x;
  const dx = q.y * cz - q.z * cy, dy = q.z * cx - q.x * cz, dz = q.x * cy - q.y * cx;
  return { x: v.x + 2 * (q.w * cx + dx), y: v.y + 2 * (q.w * cy + dy), z: v.z + 2 * (q.w * cz + dz) };
};
/** Desktop camera: origin, looking down -Z, 60 degree vertical FOV (host/hardware/desktop.ts). */
const project = (p: Vec3, [w, h]: [number, number]) => {
  if (p.z >= -0.05) fail("point is behind the desktop camera", { point: p });
  const t = Math.tan(Math.PI / 6);
  return { x: (w / 2) * (1 + p.x / -p.z / (t * w / h)), y: (h / 2) * (1 - p.y / -p.z / t) };
};
const world = (o: Placed, local: Vec3) => {
  const r = rotate(o.orientation, local);
  return { x: o.center.x + r.x, y: o.center.y + r.y, z: o.center.z + r.z };
};
/** Panel pixel (origin top-left) to a point on the panel plane. */
const panelPoint = (o: Placed, px: number, py: number) =>
  world(o, { x: (px / o.pixels!.width - 0.5) * o.width, y: (0.5 - py / o.pixels!.height) * o.height, z: 0 });

async function find(app: string, kind: "panel" | "volume") {
  const s = await scene();
  const hits = s.placed.filter((p) => p.app === app && p.kind === kind).sort((a, b) => a.owner - b.owner);
  if (!hits[nth]) fail(`no ${kind} #${nth} for "${app}"`, { running: s.apps, placed: s.placed.map((p) => `${p.app}:${p.kind}`) });
  return { o: hits[nth], s };
}

// --- Input: real mouse and keyboard events -----------------------------------------------
const mouse = async (type: string, x: number, y: number, buttons = 0) => {
  await send("Input.dispatchMouseEvent", { type, x, y, button: type === "mouseMoved" && !buttons ? "none" : "left", buttons, clickCount: 1 });
  await sleep(60);
};
const click = async (x: number, y: number) => {
  await mouse("mouseMoved", x, y);
  await mouse("mousePressed", x, y, 1);
  await frames(2);
  await mouse("mouseReleased", x, y, 0);
  await frames(3);
};
const key = async (k: string, code: number) => {
  for (const type of ["keyDown", "keyUp"]) {
    await send("Input.dispatchKeyEvent", { type, key: k, code: k, windowsVirtualKeyCode: code });
  }
};
const rect = (selector: string) =>
  evaluate(`(() => { const e = document.querySelector(${JSON.stringify(selector)}); if (!e) return null;
    const r = e.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2, disabled: e.disabled }; })()`);
/** Picks an option in a <select> the way a keyboard user does: click it, arrow to the option, Enter. */
async function choose(selector: string, value: string) {
  const opts: string[] = await evaluate(`[...document.querySelector(${JSON.stringify(selector)}).options].map((o) => o.value)`);
  if (!opts.includes(value)) fail(`"${value}" is not in ${selector}`, { options: opts });
  const r = await rect(selector);
  await click(r.x, r.y);
  const from = opts.indexOf(await evaluate(`document.querySelector(${JSON.stringify(selector)}).value`));
  const to = opts.indexOf(value);
  for (let i = 0; i < Math.abs(to - from); i++) await (to > from ? key("ArrowDown", 40) : key("ArrowUp", 38));
  await key("Enter", 13);
  await frames(3);
}

// --- Commands -----------------------------------------------------------------------------
const status = await ready();
const num = (s: string | undefined, what: string) => {
  const n = Number(s);
  if (s === undefined || !Number.isFinite(n)) fail(`${what} must be a number\n${HELP}`);
  return n;
};

switch (cmd) {
  case "doctor": {
    const s = await scene();
    const webgl = await evaluate(`!!document.querySelector("canvas").getContext("webgl2")`);
    const ok = s.status === "ready" && webgl && s.apps.length > 0 && s.placed.length > 0;
    out({ ok, url: page.url, status, compositor: s.compositor, apps: s.apps.map((a) => `${a.name}#${a.owner}`), placed: s.placed.length, webgl2: webgl });
    if (!ok) Deno.exit(1);
    break;
  }
  case "state": {
    const s = await scene();
    out({ ok: true, ...s, placed: s.placed.map(({ app, owner, kind, center, width, height }) => ({ app, owner, kind, center, width, height })) });
    break;
  }
  case "click-panel": {
    const { o, s } = await find(rest[0], "panel");
    const p = project(panelPoint(o, num(rest[1], "px"), num(rest[2], "py")), s.viewport);
    await click(p.x, p.y);
    out({ ok: true, app: o.app, owner: o.owner, screen: p });
    break;
  }
  case "click-volume": {
    const { o, s } = await find(rest[0], "volume");
    const p = project(world(o, { x: num(rest[1], "x"), y: num(rest[2], "y"), z: num(rest[3], "z") }), s.viewport);
    await click(p.x, p.y);
    out({ ok: true, app: o.app, owner: o.owner, screen: p });
    break;
  }
  case "drag-panel": {
    const { o, s } = await find(rest[0], "panel");
    const dx = num(rest[1], "dx"), dy = num(rest[2], "dy");
    // The frame is 4 cm wide around the panel; aim 2 cm above the top edge, at the centre.
    const a = project(world(o, { x: 0, y: o.height / 2 + 0.02, z: 0 }), s.viewport);
    await mouse("mouseMoved", a.x, a.y);
    await mouse("mousePressed", a.x, a.y, 1);
    await frames(2);
    const steps = 10;
    for (let i = 1; i <= steps; i++) {
      await mouse("mouseMoved", a.x + (dx * i) / steps, a.y + (dy * i) / steps, 1);
      await frames(1);
    }
    await mouse("mouseReleased", a.x + dx, a.y + dy, 0);
    await frames(3);
    const after = (await scene()).placed.find((p) => p.owner === o.owner && p.kind === "panel");
    out({ ok: true, app: o.app, owner: o.owner, from: o.center, to: after?.center, grab: a });
    break;
  }
  case "pixel":
  case "count": {
    // PowerShell splits an unquoted 240,240,240 into three arguments, so accept both forms.
    const rgb = () => {
      const parts = rest.length >= 4 ? rest.slice(1, 4) : (rest[1] ?? "").split(",");
      return parts.map((p, i) => num(p, ["r", "g", "b"][i]));
    };
    const { o } = await find(rest[0], "panel");
    const v = await evaluate(`(() => {
      const s = spatial.host.registry.all().find((s) => s.owner === ${o.owner});
      const want = ${JSON.stringify(cmd === "count" ? rgb() : [num(rest[1], "px"), num(rest[2], "py")])};
      if (${cmd === "pixel"}) { const i = (want[1] * s.width + want[0]) * 4; return [...s.pixels.slice(i, i + 4)]; }
      let n = 0;
      for (let i = 0; i < s.pixels.length; i += 4) if (s.pixels[i] === want[0] && s.pixels[i + 1] === want[1] && s.pixels[i + 2] === want[2]) n++;
      return n;
    })()`);
    out({ ok: true, app: o.app, owner: o.owner, [cmd === "pixel" ? "rgba" : "count"]: v });
    break;
  }
  case "volume-colors": {
    const { o } = await find(rest[0], "volume");
    const v = await evaluate(`(() => {
      const c = spatial.host.registry.volumes().find((v) => v.owner === ${o.owner}).mesh.colors, n = {};
      for (let i = 0; i < c.length; i += 4) { const k = c[i] + "," + c[i + 1] + "," + c[i + 2]; n[k] = (n[k] ?? 0) + 1; }
      return n;
    })()`);
    out({ ok: true, app: o.app, owner: o.owner, vertexColors: v });
    break;
  }
  case "add": {
    const before = (await scene()).apps.length;
    await choose("#catalog", rest[0]);
    const r = await rect("#add");
    await click(r.x, r.y);
    await sleep(500);
    await frames(3);
    const s = await scene();
    out({ ok: s.apps.length === before + 1, apps: s.apps.map((a) => `${a.name}#${a.owner}`), status: s.status });
    if (s.apps.length !== before + 1) Deno.exit(1);
    break;
  }
  case "close": {
    const s0 = await scene();
    const target = s0.apps.filter((a) => a.name === rest[0])[nth];
    if (!target) fail(`no running "${rest[0]}" #${nth}`, { apps: s0.apps });
    const r = await rect(`button[aria-label="Close ${target.name} #${target.owner}"]`);
    if (!r) fail("close button not found in the panel");
    await click(r.x, r.y);
    const s = await scene();
    const gone = !s.apps.some((a) => a.owner === target.owner);
    out({ ok: gone, closed: `${target.name}#${target.owner}`, apps: s.apps.map((a) => `${a.name}#${a.owner}`) });
    if (!gone) Deno.exit(1);
    break;
  }
  case "compositor": {
    await choose("#compositor", rest[0]);
    await sleep(500);
    await frames(3);
    const s = await scene();
    const url = await evaluate("location.href");
    out({ ok: s.compositor === rest[0], compositor: s.compositor, url, status: s.status });
    if (s.compositor !== rest[0]) Deno.exit(1);
    break;
  }
  case "screenshot": {
    const file = rest[0] ?? fail("screenshot needs a path under .verify/");
    const shot = await send("Page.captureScreenshot", { format: "png" });
    await Deno.writeFile(file, Uint8Array.from(atob(shot.data), (c) => c.charCodeAt(0)));
    out({ ok: true, file });
    break;
  }
  case "occlusion-flicker": {
    // A Quest-sized depth image (256x192): a hand on the left (1 m away by default), a wall on the
    // right (6 m), split by a slanted edge across the middle panel, which is 2 m away. Every frame,
    // texels within 1.5 of the edge are reassigned to hand or wall at random, and every depth gets
    // 1% noise. That noise model is a guess at the sensor's, not a recording of it. Away from the
    // edge every pixel should end fully drawn or fully hidden; `ghostPixels` counts those that do
    // not in the last frame. Put the hand and wall close to 2 m to stress that.
    const n = num(rest[0] ?? "30", "frames"), seed = num(rest[1] ?? "1", "seed");
    const handM = num(rest[2] ?? "1", "hand"), wallM = num(rest[3] ?? "6", "wall");
    // With "leave", the hand is gone for the second half, so every pixel should end fully drawn.
    const leave = rest[4] === "leave";
    const r = await evaluate(`(async () => {
      const R = spatial.renderer, gl = document.querySelector("canvas").getContext("webgl2");
      let views, frame;
      R.draw = function (f, v, ...a) { frame = f; views = v; return Object.getPrototypeOf(R).draw.call(this, f, v, ...a); };
      await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
      delete R.draw;
      const P = views[0].projection, W = 256, H = 192;
      let s = ${seed} >>> 0;
      const rand = () => { s = (s + 0x6d2b79f5) >>> 0; let t = Math.imul(s ^ (s >>> 15), 1 | s);
        t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t; return ((t ^ (t >>> 14)) >>> 0) / 4294967296; };
      const gauss = () => Math.sqrt(-2 * Math.log(1 - rand())) * Math.cos(2 * Math.PI * rand());
      const windowOf = (m) => (-P[10] + P[14] / m) * 0.5 + 0.5;
      const tex = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_2D_ARRAY, tex);
      gl.texParameteri(gl.TEXTURE_2D_ARRAY, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
      gl.texParameteri(gl.TEXTURE_2D_ARRAY, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
      gl.texStorage3D(gl.TEXTURE_2D_ARRAY, 1, gl.R32F, W, H, 1);
      const depth = new Float32Array(W * H);
      const w = gl.drawingBufferWidth, h = gl.drawingBufferHeight;
      let prev = null, cur = new Uint8Array(w * h * 4);
      const changed = new Uint8Array(w * h), diffs = [];
      let partial = 0;
      for (let k = 0; k < ${n}; k++) {
        for (let y = 0; y < H; y++) {
          const edge = W * (0.5 + 0.1 * (y / H - 0.5));
          for (let x = 0; x < W; x++) {
            const d = x + 0.5 - edge;
            const hand = ${leave} && k >= ${n} / 2 ? false : Math.abs(d) < 1.5 ? rand() < 0.5 - d / 3 : d < 0;
            depth[y * W + x] = windowOf((hand ? ${handM} : ${wallM}) * (1 + 0.01 * gauss()));
          }
        }
        gl.bindTexture(gl.TEXTURE_2D_ARRAY, tex);
        gl.texSubImage3D(gl.TEXTURE_2D_ARRAY, 0, 0, 0, 0, W, H, 1, gl.RED, gl.FLOAT, depth);
        gl.bindTexture(gl.TEXTURE_2D_ARRAY, null);
        const depthOf = { texture: tex, layer: 0, projection: P, width: W, height: H };
        Object.getPrototypeOf(R).draw.call(R, frame, views.map((v) => ({ ...v, depth: depthOf })), null, { passthrough: true });
        gl.readPixels(0, 0, w, h, gl.RGBA, gl.UNSIGNED_BYTE, cur);
        for (let i = 0; i < w * h; i++) {
          const a = cur[i * 4 + 3];
          if (a > 0 && a < 255) partial++;
          if (prev) { const dA = Math.abs(a - prev[i * 4 + 3]); if (dA) { changed[i] = 1; diffs.push(dA); } }
        }
        [prev, cur] = [cur, prev ?? new Uint8Array(w * h * 4)];
      }
      gl.deleteTexture(tex);
      // prev holds the last frame. The edge, in window pixels (y up): x = w * (0.5 + 0.1 * (y / h - 0.5)).
      let ghosts = 0;
      for (let y = 0; y < h; y++) {
        const edge = w * (0.5 + 0.1 * (y / h - 0.5));
        for (let x = 0; x < w; x++) {
          const a = prev[(y * w + x) * 4 + 3];
          if (a > 0 && a < 255 && (${leave} || Math.abs(x + 0.5 - edge) > 40)) ghosts++;
        }
      }
      diffs.sort((a, b) => a - b);
      const pairs = ${n} - 1, flickering = changed.reduce((a, b) => a + b, 0);
      const q = (p) => diffs.length ? diffs[Math.min(diffs.length - 1, Math.floor(p * diffs.length))] : 0;
      return {
        frames: ${n}, seed: ${seed}, hand: ${handM}, wall: ${wallM}, size: [w, h], ghostPixels: ghosts,
        softPixelsPerFrame: Math.round(partial / ${n}),
        flickeringPixels: flickering,
        alphaChangePerFrame: { mean: +(diffs.reduce((a, b) => a + b, 0) / Math.max(1, flickering * pairs)).toFixed(2),
          p50: q(0.5), p95: q(0.95), max: q(1) },
        changesOver25PerFrame: Math.round(diffs.filter((d) => d > 25).length / pairs),
      };
    })()`);
    out({ ok: true, ...r });
    break;
  }
  default:
    fail(`unknown command "${cmd}"\n${HELP}`);
}
ws.close();
