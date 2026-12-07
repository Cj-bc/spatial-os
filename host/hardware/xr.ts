// WebXR backend: immersive-ar (passthrough) or immersive-vr session, local reference space, per-eye views, and target
// rays from each input source. Controllers and hand pinch both arrive as select events.
/// <reference lib="dom" />
import type { Host } from "../runtime/host.ts";
import type { Plane, Ray } from "../runtime/types.ts";
import type { InputQueue } from "./input.ts";
import { planeFromXR } from "./math.ts";
import type { Renderer } from "./renderer.ts";

// Minimal WebXR typing: only what this backend touches.
interface XRRigidTransform {
  matrix: Float32Array;
  inverse: XRRigidTransform;
}
interface XRPose {
  transform: XRRigidTransform;
}
interface XRView {
  projectionMatrix: Float32Array;
  transform: XRRigidTransform;
}
interface XRInputSource {
  handedness: "none" | "left" | "right";
  targetRaySpace: unknown;
}
/** WebXR plane detection. On Quest these are the room's surfaces from Space Setup. */
interface XRPlane {
  planeSpace: unknown;
  polygon: { x: number; z: number }[];
  orientation?: "horizontal" | "vertical";
  semanticLabel?: string;
}
interface XRFrame {
  session: XRSession;
  detectedPlanes?: Iterable<XRPlane>;
  getPose(space: unknown, base: unknown): XRPose | undefined;
  getViewerPose(base: unknown): { views: XRView[] } | undefined;
}
interface XRInputSourceEvent extends Event {
  frame: XRFrame;
  inputSource: XRInputSource;
}
interface XRWebGLLayer {
  framebuffer: WebGLFramebuffer | null;
  getViewport(view: XRView): { x: number; y: number; width: number; height: number };
}
interface XRSession extends EventTarget {
  inputSources: Iterable<XRInputSource>;
  visibilityState: string;
  renderState: { baseLayer?: XRWebGLLayer };
  updateRenderState(state: { baseLayer: XRWebGLLayer }): void;
  requestReferenceSpace(type: string): Promise<unknown>;
  requestAnimationFrame(cb: (t: number, frame: XRFrame) => void): number;
  end(): Promise<void>;
}
interface XRSystem {
  isSessionSupported(mode: string): Promise<boolean>;
  requestSession(mode: string, init: object): Promise<XRSession>;
}
declare const XRWebGLLayer: new (session: XRSession, gl: WebGL2RenderingContext) => XRWebGLLayer;

export const xr = (navigator as Navigator & { xr?: XRSystem }).xr;

/** immersive-ar shows the passthrough camera behind the panels; immersive-vr is the opaque fallback. */
let mode: "immersive-ar" | "immersive-vr" = "immersive-ar";

export async function xrSupported() {
  if (!xr) return false;
  if (await xr.isSessionSupported("immersive-ar").catch(() => false)) return (mode = "immersive-ar", true);
  mode = "immersive-vr";
  return await xr.isSessionSupported("immersive-vr").catch(() => false);
}

/** The target ray of a pose: its position, pointing along its local -Z. */
export function poseRay(pose: XRPose): Ray {
  const m = pose.transform.matrix;
  return { origin: { x: m[12], y: m[13], z: m[14] }, direction: { x: -m[8], y: -m[9], z: -m[10] } };
}

/** Starts an immersive session. Must be called from a user gesture. Resolves when it ends. */
export async function runXR(gl: WebGL2RenderingContext, host: Host, renderer: Renderer, input: InputQueue) {
  const session = await xr!.requestSession(mode, {
    requiredFeatures: ["local"],
    // Planes need the user's Space Setup and their consent; without them there are none.
    optionalFeatures: ["hand-tracking", "plane-detection"],
  });
  await (gl as WebGL2RenderingContext & { makeXRCompatible(): Promise<void> }).makeXRCompatible();
  const layer = new XRWebGLLayer(session, gl);
  session.updateRenderState({ baseLayer: layer });
  const space = await session.requestReferenceSpace("local");

  // Session-local pointer IDs. A hand keeps its ID when the browser drops and recreates its
  // source after tracking loss, so a held press can resume; other sources get one per object.
  const HANDS = { left: 1, right: 2 } as const;
  const ids = new WeakMap<XRInputSource, number>();
  let nextId = 3;
  const idOf = (s: XRInputSource) =>
    s.handedness !== "none" ? HANDS[s.handedness] : ids.get(s) ?? (ids.set(s, nextId++), nextId - 1);
  const edgeRay = (e: XRInputSourceEvent) => {
    const pose = e.frame.getPose(e.inputSource.targetRaySpace, space);
    return pose && poseRay(pose);
  };

  // Session-local plane IDs, one per XRPlane object for as long as the browser tracks it.
  const planeIds = new WeakMap<XRPlane, number>();
  let nextPlaneId = 1;
  const planesOf = (frame: XRFrame): Plane[] => {
    const planes: Plane[] = [];
    for (const p of frame.detectedPlanes ?? []) {
      const pose = frame.getPose(p.planeSpace, space);
      if (!pose || p.polygon.length === 0) continue;
      let id = planeIds.get(p);
      if (id === undefined) planeIds.set(p, id = nextPlaneId++);
      planes.push({ id, ...planeFromXR(pose.transform.matrix, p.polygon, p.orientation, p.semanticLabel) });
    }
    return planes;
  };

  const on = (type: string, h: (e: never) => void) => session.addEventListener(type, h as EventListener);
  on("selectstart", (e: XRInputSourceEvent) => input.down(idOf(e.inputSource), edgeRay(e)));
  on("selectend", (e: XRInputSourceEvent) => input.up(idOf(e.inputSource), edgeRay(e)));
  on("inputsourceschange", (e: Event & { removed: XRInputSource[] }) => {
    for (const s of e.removed) input.lose(idOf(s), performance.now());
  });
  on("visibilitychange", () => session.visibilityState === "visible" || input.removeAll());

  const ended = new Promise<void>((resolve) =>
    on("end", () => {
      input.removeAll();
      host.frame(input.drain());
      resolve();
    })
  );

  const onFrame = (t: number, frame: XRFrame) => {
    session.requestAnimationFrame(onFrame);
    input.expire(t);
    for (const source of session.inputSources) {
      const pose = frame.getPose(source.targetRaySpace, space);
      // Tracking loss holds a press for a grace period; a later sample resumes it.
      if (pose) input.sample(idOf(source), poseRay(pose));
      else input.lose(idOf(source), t);
    }
    const viewer = frame.getViewerPose(space);
    const out = host.frame(input.drain(), planesOf(frame));
    if (!viewer) return;
    renderer.draw(
      out,
      viewer.views.map((v) => ({
        projection: v.projectionMatrix,
        view: v.transform.inverse.matrix,
        viewport: layer.getViewport(v),
      })),
      layer.framebuffer,
      mode === "immersive-ar",
    );
  };
  session.requestAnimationFrame(onFrame);
  await ended;
}
