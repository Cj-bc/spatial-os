// Browser smoke test, run on the host against `deno task serve`. It drives a Chromium-family
// browser started with --remote-debugging-port=9333 through real mouse events: clicks the
// counter "+" twice and the blue color button, then saves a screenshot to the given path.
// Usage: deno run --allow-net=127.0.0.1:9333 --allow-write=<dir> tests/browser/click.ts <out.png>
const [out] = Deno.args;
const version = await (await fetch("http://127.0.0.1:9333/json/list")).json();
const page = version.find((t: { type: string; url: string }) =>
  t.type === "page" && t.url.startsWith("http://localhost:8443")
);
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((r) => ws.onopen = r);
let id = 0;
const pending = new Map<number, (v: unknown) => void>();
ws.onmessage = (m) => {
  const msg = JSON.parse(m.data);
  pending.get(msg.id)?.(msg.result ?? msg.error);
};
const send = (method: string, params = {}) =>
  // deno-lint-ignore no-explicit-any -- CDP results are untyped JSON
  new Promise<any>((r) => {
    pending.set(++id, r);
    ws.send(JSON.stringify({ id, method, params }));
  });
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const click = async (x: number, y: number) => {
  for (const type of ["mouseMoved", "mousePressed", "mouseReleased"]) {
    await send("Input.dispatchMouseEvent", { type, x, y, button: "left", clickCount: 1 });
    await sleep(100);
  }
};
await sleep(1500);
const vp =
  (await send("Runtime.evaluate", { expression: "[innerWidth, innerHeight]", returnByValue: true })).result.value;
// Project a point through the desktop camera (60 degree vertical FOV) at the origin.
const t = Math.tan(Math.PI / 6);
const at = (X: number, Y: number, Z = -2) => [
  vp[0] / 2 * (1 + X / -Z / (t * vp[0] / vp[1])),
  vp[1] / 2 * (1 - Y / -Z / t),
];
// Two 0.8 m panels 1 m apart: counter at x=-0.5 and color at +0.5, on z=-2; the clock is a
// volume. The "+" sits on the counter's center column, so the counter's turn toward the
// origin does not move it. Color's swatch is off its center, so follow its turned right axis.
const plus = at(-0.5, -0.2);
const [cx, cz] = [0.5, -2];
const [rx, rz] = [-cz / Math.hypot(cx, cz), cx / Math.hypot(cx, cz)];
const dx = (157 / 256 - 0.5) * 0.8;
const blue = at(cx + rx * dx, (0.5 - 212 / 256) * 0.8, cz + rz * dx);
console.log("viewport", vp, "plus", plus, "blue", blue);
await click(plus[0], plus[1]);
await click(plus[0], plus[1]);
await click(blue[0], blue[1]);
await sleep(500);
// Read the app surfaces back through the host handle main.ts exposes.
const state = await send("Runtime.evaluate", {
  returnByValue: true,
  expression: `(() => {
    const [counter, color] = spatial.host.registry.all();
    let lit = 0;
    for (let i = 0; i < counter.pixels.length; i += 4) {
      if (counter.pixels[i] === 240 && counter.pixels[i + 1] === 240 && counter.pixels[i + 2] === 240) lit++;
    }
    const at = (80 * 256 + 128) * 4;
    return { counterCells: lit / 144, swatch: [...color.pixels.slice(at, at + 3)] };
  })()`,
});
const got = state.result.value;
console.log(got);
// The digit "2" lights 11 font cells; the blue swatch is (70, 120, 240).
const ok = got.counterCells === 11 && got.swatch.join() === "70,120,240";
const shot = await send("Page.captureScreenshot", { format: "png" });
await Deno.writeFile(out, Uint8Array.from(atob(shot.data), (c) => c.charCodeAt(0)));
ws.close();
if (!ok) throw new Error("browser smoke test failed");
console.log("browser smoke test passed");
