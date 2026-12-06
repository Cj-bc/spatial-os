// Desktop mock backend: a fixed camera at the reference-space origin looking down -Z.
// Mouse and touch pointers become rays through the clicked pixel.
import type { Host } from "../runtime/host.ts";
import type { Ray } from "../runtime/types.ts";
import type { InputQueue } from "./input.ts";
import { IDENTITY, perspective, type Renderer } from "./renderer.ts";

const FOV_Y = Math.PI / 3;

/** Ray from the camera through a canvas pixel. */
export function pixelRay(x: number, y: number, width: number, height: number): Ray {
  const t = Math.tan(FOV_Y / 2);
  const nx = (2 * x) / width - 1;
  const ny = 1 - (2 * y) / height;
  return { origin: { x: 0, y: 0, z: 0 }, direction: { x: nx * t * (width / height), y: ny * t, z: -1 } };
}

export function startDesktop(canvas: HTMLCanvasElement, host: Host, renderer: Renderer, input: InputQueue) {
  const positions = new Map<number, { x: number; y: number }>();
  const rayAt = (e: PointerEvent) => {
    const r = canvas.getBoundingClientRect();
    return pixelRay(e.clientX - r.left, e.clientY - r.top, r.width, r.height);
  };
  const track = (e: PointerEvent) => {
    const r = canvas.getBoundingClientRect();
    positions.set(e.pointerId, { x: e.clientX - r.left, y: e.clientY - r.top });
  };
  const forget = (e: PointerEvent) => {
    positions.delete(e.pointerId);
    input.remove(e.pointerId);
  };
  const handlers: [string, (e: PointerEvent) => void][] = [
    ["pointerdown", (e) => {
      canvas.setPointerCapture(e.pointerId);
      track(e);
      input.down(e.pointerId, rayAt(e));
    }],
    ["pointerup", (e) => {
      track(e);
      input.up(e.pointerId, rayAt(e));
    }],
    ["pointermove", track],
    ["pointercancel", forget],
    ["pointerleave", (e) => e.pointerType === "mouse" && forget(e)],
  ];
  for (const [type, h] of handlers) canvas.addEventListener(type, h as EventListener);

  let raf = 0;
  const tick = () => {
    const dpr = devicePixelRatio;
    const width = Math.round(canvas.clientWidth * dpr);
    const height = Math.round(canvas.clientHeight * dpr);
    if (canvas.width !== width || canvas.height !== height) Object.assign(canvas, { width, height });
    for (const [id, p] of positions) input.sample(id, pixelRay(p.x, p.y, canvas.clientWidth, canvas.clientHeight));
    const frame = host.frame(input.drain());
    renderer.draw(frame, [{
      projection: perspective(FOV_Y, width / height, 0.05, 100),
      view: IDENTITY,
      viewport: { x: 0, y: 0, width, height },
    }], null);
    raf = requestAnimationFrame(tick);
  };
  raf = requestAnimationFrame(tick);

  return () => {
    cancelAnimationFrame(raf);
    for (const [type, h] of handlers) canvas.removeEventListener(type, h as EventListener);
    input.removeAll();
  };
}
