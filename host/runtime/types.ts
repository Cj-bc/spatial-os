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
export type DecorationKind = "handle" | "handle-active";
export interface Decoration {
  center: Vec3;
  orientation: Quat;
  width: number;
  height: number;
  kind: DecorationKind;
}
export interface FrameResult {
  quads: Quad[];
  deliveries: Delivery[];
  cursors: Cursor[];
  focus?: number;
  decorations: Decoration[];
}
