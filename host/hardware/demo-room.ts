// A made-up room for the desktop, where there is no real one: apps that need real surfaces
// can be tried on it, and panels and volumes snap to it. The camera is at the origin, as if
// the viewer sat in front of the table.
import type { RoomPlane } from "../runtime/room.ts";

/** A quarter turn about X: a plane facing +Z faces up, with its height running along -Z. */
const LEVEL = { x: -Math.SQRT1_2, y: 0, z: 0, w: Math.SQRT1_2 };
const FLOOR_Y = -1.35;
const WALL_Z = -2.9;
/** How far the floor goes on behind the viewer. An edge right at the camera cannot be projected. */
const BEHIND = 1;

export const DEMO_ROOM: readonly RoomPlane[] = [
  {
    id: 1,
    kind: "floor",
    center: { x: 0, y: FLOOR_Y, z: (WALL_Z + BEHIND) / 2 },
    orientation: LEVEL,
    width: 5,
    height: BEHIND - WALL_Z,
  },
  {
    id: 2,
    kind: "wall",
    center: { x: 0, y: FLOOR_Y + 1.25, z: WALL_Z },
    orientation: { x: 0, y: 0, z: 0, w: 1 },
    width: 5,
    height: 2.5,
  },
  // A table. Backends report one as an unnamed level surface.
  { id: 3, kind: "other", center: { x: 0, y: -0.75, z: -1.75 }, orientation: LEVEL, width: 1, height: 0.8 },
];
