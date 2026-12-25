// Desktop mock backend: a fixed camera at the reference-space origin looking down -Z.
// Mouse and touch pointers become rays through the clicked pixel.
import type { Host } from "../runtime/host.ts";
import type { RoomPlane } from "../runtime/room.ts";
import type { InputQueue } from "./input.ts";
import { canvasScreen, FOV_Y, pixelRay } from "./math.ts";
import { IDENTITY, perspective, type Renderer } from "./renderer.ts";

/** `room` stands in for the real room, which a desktop cannot see: it is drawn, and given to the host. */
export function startDesktop(
  canvas: HTMLCanvasElement,
  host: Host,
  renderer: Renderer,
  input: InputQueue,
  room: readonly RoomPlane[] = [],
) {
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
  const tick = (time: number) => {
    const dpr = devicePixelRatio;
    const width = Math.round(canvas.clientWidth * dpr);
    const height = Math.round(canvas.clientHeight * dpr);
    if (canvas.width !== width || canvas.height !== height) Object.assign(canvas, { width, height });
    for (const [id, p] of positions) input.sample(id, pixelRay(p.x, p.y, canvas.clientWidth, canvas.clientHeight));
    const screen = canvasScreen(canvas.clientWidth, canvas.clientHeight);
    const frame = host.frame(input.drain(), room, { screen, time });
    const view = {
      projection: perspective(FOV_Y, width / height, 0.05, 100),
      view: IDENTITY,
      viewport: { x: 0, y: 0, width, height },
    };
    renderer.draw(frame, [view], null, { room });
    raf = requestAnimationFrame(tick);
  };
  raf = requestAnimationFrame(tick);

  return () => {
    cancelAnimationFrame(raf);
    for (const [type, h] of handlers) canvas.removeEventListener(type, h as EventListener);
    input.removeAll();
  };
}
