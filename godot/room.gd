extends RefCounted

# Room surfaces as the compositor's WIT planes, after planeFromXR in
# host/hardware/math.ts. Godot keeps a surface as a pose whose +Y is the
# normal, with its polygon in the pose's X/Z plane.

const KINDS := {"wall": 0, "floor": 1, "ceiling": 2}
const WALL := 0
const OTHER := 3

enum SurfaceKind { UNSUPPORTED, WALL, LEVEL }

## Whether a surface can hold a panel (a wall) or a volume (a wall or a level
## surface), for the WebXR plane counts.
static func surface_kind(normal: Vector3, label: String) -> SurfaceKind:
	var vertical := absf(normal.y)
	if vertical < 0.31 and label in ["wall", ""]:
		return SurfaceKind.WALL
	if vertical > 0.95 and label in ["", "table", "floor", "desk"]:
		return SurfaceKind.LEVEL
	return SurfaceKind.UNSUPPORTED

## A plane with `id` for the polygon's bounding rectangle, with width along the
## pose's x and height along its -z, so it faces along the normal. `pose` is in
## the compositor's reference space. The kind comes from the label; an unlabelled
## upright surface is taken to be a wall, and tables and desks are level `other`.
static func plane(id: int, pose: Transform3D, polygon: PackedVector2Array, label: String) -> Dictionary:
	var x := pose.basis.x.normalized()
	var normal := pose.basis.y.normalized()
	var z := pose.basis.z.normalized()
	var low := Vector2(INF, INF)
	var high := -low
	for p in polygon:
		low = low.min(p)
		high = high.max(p)
	var middle := (low + high) / 2
	var kind: int = KINDS.get(label, OTHER)
	if label == "" and absf(normal.y) < 0.31:
		kind = WALL
	return {
		"id": id,
		"kind": kind,
		"center": pose.origin + x * middle.x + z * middle.y,
		"orientation": Basis(x, -z, normal).orthonormalized().get_rotation_quaternion(),
		"width": high.x - low.x,
		"height": high.y - low.y,
	}
