// TypeScript shapes of the WIT records in wit/system.wit, as jco lowers them.
export interface Vec3 {
  x: number;
  y: number;
  z: number;
}
export interface Ray {
  origin: Vec3;
  direction: Vec3;
}
export type PointerPhase = "move" | "down" | "up" | "cancel";
export interface PointerEvent {
  pointerId: number;
  phase: PointerPhase;
  x: number;
  y: number;
}
export interface SpatialEvent {
  pointerId: number;
  phase: PointerPhase;
  targetRay?: Ray;
}
export interface SurfaceInfo {
  id: number;
  width: number;
  height: number;
}
export interface Quat {
  x: number;
  y: number;
  z: number;
  w: number;
}
export interface Quad {
  surfaceId: number;
  center: Vec3;
  orientation: Quat;
  width: number;
  height: number;
}
export type PlaneKind = "wall" | "floor" | "ceiling" | "other";
/** A flat surface of the real room. Faces +Z before `orientation`, like a quad. */
export interface Plane {
  id: number;
  kind: PlaneKind;
  center: Vec3;
  orientation: Quat;
  width: number;
  height: number;
}
export interface Delivery {
  surfaceId: number;
  event: PointerEvent;
}
export interface Cursor {
  pointerId: number;
  ray: Ray;
  end: Vec3;
  hit: boolean;
}
export type DecorationKind = "handle" | "handle-active" | "snap-guide" | "backdrop" | "indicator" | "indicator-dim";
export type DecorationStyle = "solid" | "outline" | "mottled" | "corner";
export interface Decoration {
  center: Vec3;
  orientation: Quat;
  width: number;
  height: number;
  kind: DecorationKind;
  style: DecorationStyle;
  /** 0, unseen, to 1. */
  opacity: number;
}
/**
 * A flat display the reference space is shown on, such as a phone. Seen from `eye`, the
 * rectangle at `center` covers exactly the visible picture; the pixel size is in CSS pixels.
 */
export interface Screen {
  center: Vec3;
  orientation: Quat;
  width: number;
  height: number;
  pixelWidth: number;
  pixelHeight: number;
  eye: Vec3;
}
/** What the backend knows about a frame apart from its input. */
export interface FrameContext {
  /** Milliseconds on a clock that never goes back. */
  time: number;
  /** Absent in a headset. */
  screen?: Screen;
}
/** A coarse triangle mesh for hit testing, in volume-local metres. */
export interface Collider {
  positions: Float32Array;
  indices: Uint32Array;
}
/** What a volume draws, in volume-local metres. */
export interface Mesh {
  positions: Float32Array;
  normals: Float32Array;
  colors: Uint8Array;
  indices: Uint32Array;
}
export interface VolumeInfo {
  id: number;
  size: Vec3;
  collider: Collider;
}
/** What holds a volume up: nothing, a level surface it rests on, or a wall it hangs on. */
export type VolumeSupport = "floating" | "resting" | "mounted";
export const VOLUME_SUPPORTS: readonly VolumeSupport[] = ["floating", "resting", "mounted"];
export interface VolumePlacement {
  volumeId: number;
  center: Vec3;
  orientation: Quat;
  /** Enlarges the box and its contents evenly about `center`. */
  scale: number;
  support: VolumeSupport;
}
export interface VolumePointerEvent {
  pointerId: number;
  phase: PointerPhase;
  ray: Ray;
  point?: Vec3;
}
export interface VolumeDelivery {
  volumeId: number;
  event: VolumePointerEvent;
}
export interface FrameResult {
  quads: Quad[];
  deliveries: Delivery[];
  cursors: Cursor[];
  /** A surface or a volume: they share one ID space. */
  focus?: number;
  decorations: Decoration[];
  volumes: VolumePlacement[];
  volumeDeliveries: VolumeDelivery[];
  /** Surfaces or volumes whose apps the user asked to close. jco lowers the list to a Uint32Array. */
  dismissals: ArrayLike<number>;
}
