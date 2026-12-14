// WebXR backend: immersive-ar (passthrough) or immersive-vr session, local reference space, per-eye views, and target
// rays from each input source. Controllers and hand pinch both arrive as select events. Each
// pointer also carries where its hand grabs, so a press within reach of a panel or volume
// can take hold of it directly. A tracked hand closed in a fist, or a controller's squeeze,
// is a second pointer of that hand with no ray, which only grabs.
/// <reference lib="dom" />
import type { Host } from "../runtime/host.ts";
import type { Plane, Ray, Vec3 } from "../runtime/types.ts";
import type { InputQueue } from "./input.ts";
import { fist, FIST_JOINTS, type FistJoints, palm, planeFromXR } from "./math.ts";
import type { Renderer, SensedDepth } from "./renderer.ts";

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
/** A tracked hand's joints, by WebXR joint name. */
interface XRHand {
  get(joint: string): unknown;
}
interface XRInputSource {
  handedness: "none" | "left" | "right";
  targetRaySpace: unknown;
  gripSpace?: unknown;
  hand?: XRHand;
}
/**
 * WebXR depth sensing, GPU form: window-space depth in a texture array layer per view. On
 * Quest the user's hands are in it too, unless an app asks for them to be removed.
 */
interface XRWebGLDepthInformation {
  isValid?: boolean;
  texture: WebGLTexture | null;
  imageIndex?: number;
  /** The projection the depth was written with, when it differs from the view's. */
  projectionMatrix?: Float32Array;
  depthNear: number;
  depthFar: number;
}
interface XRWebGLBinding {
  getDepthInformation(view: XRView): XRWebGLDepthInformation | null;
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
  getJointPose?(joint: unknown, base: unknown): XRPose | undefined;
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
  renderState: { baseLayer?: XRWebGLLayer; depthNear: number; depthFar: number };
  enabledFeatures?: readonly string[];
  depthUsage?: string;
  updateRenderState(state: { baseLayer?: XRWebGLLayer; depthNear?: number; depthFar?: number }): void;
  requestReferenceSpace(type: string): Promise<unknown>;
  requestAnimationFrame(cb: (t: number, frame: XRFrame) => void): number;
  end(): Promise<void>;
}
interface XRSystem {
  isSessionSupported(mode: string): Promise<boolean>;
  requestSession(mode: string, init: object): Promise<XRSession>;
}
declare const XRWebGLLayer: new (session: XRSession, gl: WebGL2RenderingContext) => XRWebGLLayer;
declare const XRWebGLBinding: new (session: XRSession, gl: WebGL2RenderingContext) => XRWebGLBinding;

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
  // Real things hide panels only where the user sees the real world.
  const passthrough = mode === "immersive-ar";
  const session = await xr!.requestSession(mode, {
    requiredFeatures: ["local"],
    // Planes need the user's Space Setup and their consent; without them there are none.
    optionalFeatures: ["hand-tracking", "plane-detection", ...(passthrough ? ["depth-sensing"] : [])],
    depthSensing: { usagePreference: ["gpu-optimized"], dataFormatPreference: [] },
  });
  await (gl as WebGL2RenderingContext & { makeXRCompatible(): Promise<void> }).makeXRCompatible();
  const layer = new XRWebGLLayer(session, gl);
  session.updateRenderState({ baseLayer: layer });
  const space = await session.requestReferenceSpace("local");
  const binding = session.enabledFeatures?.includes("depth-sensing") && session.depthUsage === "gpu-optimized"
    ? new XRWebGLBinding(session, gl)
    : undefined;

  /** The sensed depth for each view, or none for a view the headset has no valid depth for. */
  const depthOf = (views: XRView[]): (SensedDepth | undefined)[] => {
    if (!binding) return [];
    return views.map((view, i) => {
      const info = binding.getDepthInformation(view);
      if (!info || info.isValid === false || !info.texture) return undefined;
      const { depthNear: near, depthFar: far } = info;
      // Draw with the depth texture's planes, as three.js does, so a view's projection also
      // describes its depth when the depth carries none of its own. The far plane may be
      // infinite. A change applies from the next frame.
      if (near > 0 && far > near && (session.renderState.depthNear !== near || session.renderState.depthFar !== far)) {
        session.updateRenderState({ depthNear: near, depthFar: far });
      }
      return {
        texture: info.texture,
        layer: info.imageIndex ?? i,
        projection: info.projectionMatrix ?? view.projectionMatrix,
      };
    });
  };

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
  const position = (pose: XRPose | undefined): Vec3 | undefined => {
    const m = pose?.transform.matrix;
    return m && { x: m[12], y: m[13], z: m[14] };
  };
  /**
   * Where a source's hand grabs: midway between the thumb and index fingertips of a tracked
   * hand, which meet in a pinch, or a controller's grip. Undefined while it is not tracked.
   */
  /** The joints `fist` reads, or undefined if any of them is not tracked. */
  const fistJoints = (frame: XRFrame, s: XRInputSource): FistJoints | undefined => {
    const out: Partial<FistJoints> = {};
    for (const j of FIST_JOINTS) {
      const p = position(frame.getJointPose?.(s.hand!.get(j), space));
      if (!p) return undefined;
      out[j] = p;
    }
    return out as FistJoints;
  };
  const handOf = (frame: XRFrame, s: XRInputSource): Vec3 | undefined => {
    if (s.hand) {
      const [a, b] = ["thumb-tip", "index-finger-tip"].map((j) =>
        position(frame.getJointPose?.(s.hand!.get(j), space))
      );
      return a && b && { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2, z: (a.z + b.z) / 2 };
    }
    return s.gripSpace ? position(frame.getPose(s.gripSpace, space)) : undefined;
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
  on(
    "selectstart",
    (e: XRInputSourceEvent) => input.down(idOf(e.inputSource), edgeRay(e), handOf(e.frame, e.inputSource)),
  );
  on("selectend", (e: XRInputSourceEvent) => input.up(idOf(e.inputSource), edgeRay(e), handOf(e.frame, e.inputSource)));
  // Grabbing with the whole hand: a pointer of its own, apart from the hand's pinch. It is
  // pressed while the hand is closed or the controller squeezed, and forgotten when let go,
  // so it does not linger as a hand that could grab.
  const grabIdOf = (s: XRInputSource) => 1000 + idOf(s);
  const grabbing = new Set<number>();
  const letGo = (id: number, hand?: Vec3) => {
    grabbing.delete(id);
    input.up(id, undefined, hand);
    input.remove(id);
  };
  on("squeezestart", (e: XRInputSourceEvent) => {
    if (e.inputSource.hand) return; // Hands grab by closing; see onFrame.
    const id = grabIdOf(e.inputSource);
    grabbing.add(id);
    input.down(id, undefined, handOf(e.frame, e.inputSource));
  });
  on("squeezeend", (e: XRInputSourceEvent) => {
    if (e.inputSource.hand) return;
    letGo(grabIdOf(e.inputSource), handOf(e.frame, e.inputSource));
  });
  on("inputsourceschange", (e: Event & { removed: XRInputSource[] }) => {
    for (const s of e.removed) {
      input.lose(idOf(s), performance.now());
      input.lose(grabIdOf(s), performance.now());
    }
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
      if (pose) input.sample(idOf(source), poseRay(pose), handOf(frame, source));
      else input.lose(idOf(source), t);
      const grab = grabIdOf(source);
      if (source.hand) {
        const joints = fistJoints(frame, source);
        if (!joints) {
          if (grabbing.has(grab)) input.lose(grab, t);
          continue;
        }
        const closed = fist(joints, grabbing.has(grab));
        if (closed && !grabbing.has(grab)) {
          grabbing.add(grab);
          input.down(grab, undefined, palm(joints));
        } else if (!closed && grabbing.has(grab)) {
          letGo(grab, palm(joints));
        } else if (closed) {
          input.sample(grab, undefined, palm(joints));
        }
      } else if (grabbing.has(grab)) {
        const hand = handOf(frame, source);
        if (hand) input.sample(grab, undefined, hand);
        else input.lose(grab, t);
      }
    }
    const viewer = frame.getViewerPose(space);
    const out = host.frame(input.drain(), planesOf(frame));
    if (!viewer) return;
    const depth = depthOf(viewer.views);
    renderer.draw(
      out,
      viewer.views.map((v, i) => ({
        projection: v.projectionMatrix,
        view: v.transform.inverse.matrix,
        viewport: layer.getViewport(v),
        depth: depth[i],
      })),
      layer.framebuffer,
      passthrough,
    );
  };
  session.requestAnimationFrame(onFrame);
  await ended;
}
