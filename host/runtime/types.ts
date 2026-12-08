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
export type DecorationKind = "handle" | "handle-active" | "snap-guide";
export interface Decoration {
  center: Vec3;
  orientation: Quat;
  width: number;
  height: number;
  kind: DecorationKind;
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
export interface VolumePlacement {
  volumeId: number;
  center: Vec3;
  orientation: Quat;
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
}
