extends RefCounted

# A compositor component and the canonical ABI of its one export, frame(), as
# wit-bindgen 0.64 lays it out for wasm32. Its arguments are too many to pass
# flat, so they are written into the guest's memory with its cabi_realloc and
# passed by pointer; the result comes back by pointer too, and the guest frees
# it in cabi_post. `validate` is host/runtime/host.ts's validateFrame.
#
# Values cross as Dictionaries shaped like the WIT records, with snake_case keys,
# Vector3 for vec3, Quaternion for quat and ints for enums. An option is null
# when absent. The lifted enums are not checked here; `validate` does that.

const Registry = preload("res://registry.gd")
const Guest = preload("res://guest.gd")
const FRAME := "spatial:system/compositor@0.1.0#frame"
const POST_RETURN := "cabi_post_" + FRAME

const MAX_EVENTS_PER_FRAME := 256
const MAX_POINTERS := 32
const MAX_QUAD_EXTENT := 100.0
## Room surfaces passed to the compositor per frame. A Space Setup room has far fewer.
const MAX_PLANES := 64
## A four-strip frame around every surface the registry can hold, a four-strip snap
## guide and a two-strip resize corner per pointer, and a plate under every volume.
const MAX_DECORATIONS := 4 * Registry.MAX_SURFACES + (4 + 2) * MAX_POINTERS + Registry.MAX_VOLUMES
## No list in a result is read past this many entries.
const MAX_LIFTED := 4096

enum Phase { MOVE, DOWN, UP, CANCEL }
enum PlaneKind { WALL, FLOOR, CEILING, OTHER }
enum Decoration { HANDLE, HANDLE_ACTIVE, SNAP_GUIDE, BACKDROP, INDICATOR, INDICATOR_DIM }
enum Style { SOLID, OUTLINE, MOTTLED, CORNER }
enum Support { FLOATING, RESTING, MOUNTED }

var guest

## Instantiates a compositor module, which imports nothing. Returns null, or why not.
func open(data: PackedByteArray):
	guest = Guest.new(null, 0, null)
	return guest.open(data, "compositor")

## Runs one frame. Returns the result as a Dictionary, or why it failed.
## `context` has `time` (ms) and `screen`, a Dictionary or null.
func frame(surfaces: Array, volumes: Array, events: Array, planes: Array, context: Dictionary):
	var args := PackedByteArray()
	args.resize(104)
	var lists := [
		_lower_list(surfaces, 12, 4, _lower_surface),
		_lower_list(volumes, 32, 4, _lower_volume),
		_lower_list(events, 36, 4, _lower_event),
		_lower_list(planes, 44, 4, _lower_plane),
	]
	for i in lists.size():
		if lists[i] is String:
			return lists[i]
		args.encode_u32(8 * i, lists[i][0])
		args.encode_u32(8 * i + 4, lists[i][1])
	args.encode_double(32, context.get("time", 0.0))
	var screen = context.get("screen")
	if screen != null:
		args.encode_u8(40, 1)
		_put_vec3(args, 44, screen.center)
		_put_quat(args, 56, screen.orientation)
		args.encode_float(72, screen.width)
		args.encode_float(76, screen.height)
		args.encode_float(80, screen.pixel_width)
		args.encode_float(84, screen.pixel_height)
		_put_vec3(args, 88, screen.eye)
	var at = _store(args, 8)
	if at is String:
		return at
	var returned = guest.call_values(FRAME, [at])
	if returned is String:
		return returned
	if returned.size() != 1:
		return "frame returned %d values" % returned.size()
	var result = _lift_result(returned[0])
	# The guest frees what it returned; nothing lifted points into its memory.
	if guest.has(POST_RETURN):
		var freed = guest.call_values(POST_RETURN, [returned[0]])
		if freed is String:
			return freed
	return result

func _alloc(size: int, align: int):
	var r = guest.call_values("cabi_realloc", [0, 0, align, size])
	if r is String:
		return r
	return r[0]

func _store(bytes: PackedByteArray, align: int):
	var ptr = _alloc(bytes.size(), align)
	if ptr is String:
		return ptr
	var refused = guest.write(ptr, bytes)
	return refused if refused else ptr

# Writes a list's elements into guest memory. Returns [pointer, length] or why not.
func _lower_list(items: Array, size: int, align: int, lower: Callable):
	var bytes := PackedByteArray()
	bytes.resize(items.size() * size)
	for i in items.size():
		var refused = lower.call(bytes, i * size, items[i])
		if refused is String:
			return refused
	var ptr = _store(bytes, align)
	return ptr if ptr is String else [ptr, items.size()]

func _lower_surface(b: PackedByteArray, at: int, s: Dictionary):
	b.encode_u32(at, s.id)
	b.encode_u32(at + 4, s.width)
	b.encode_u32(at + 8, s.height)

func _lower_volume(b: PackedByteArray, at: int, v: Dictionary):
	b.encode_u32(at, v.id)
	_put_vec3(b, at + 4, v.size)
	var positions = _store(PackedFloat32Array(v.collider_positions).to_byte_array(), 4)
	var indices = _store(PackedInt32Array(v.collider_indices).to_byte_array(), 4)
	for ptr in [positions, indices]:
		if ptr is String:
			return ptr
	b.encode_u32(at + 16, positions)
	b.encode_u32(at + 20, v.collider_positions.size())
	b.encode_u32(at + 24, indices)
	b.encode_u32(at + 28, v.collider_indices.size())

func _lower_event(b: PackedByteArray, at: int, e: Dictionary):
	b.encode_u32(at, e.pointer_id)
	b.encode_u8(at + 4, e.phase)
	if e.ray != null:
		b.encode_u8(at + 8, 1)
		_put_vec3(b, at + 12, e.ray.origin)
		_put_vec3(b, at + 24, e.ray.direction)

func _lower_plane(b: PackedByteArray, at: int, p: Dictionary):
	b.encode_u32(at, p.id)
	b.encode_u8(at + 4, p.kind)
	_put_vec3(b, at + 8, p.center)
	_put_quat(b, at + 20, p.orientation)
	b.encode_float(at + 36, p.width)
	b.encode_float(at + 40, p.height)

func _put_vec3(b: PackedByteArray, at: int, v: Vector3):
	b.encode_float(at, v.x)
	b.encode_float(at + 4, v.y)
	b.encode_float(at + 8, v.z)

func _put_quat(b: PackedByteArray, at: int, q: Quaternion):
	b.encode_float(at, q.x)
	b.encode_float(at + 4, q.y)
	b.encode_float(at + 8, q.z)
	b.encode_float(at + 12, q.w)

func _lift_result(ptr: int):
	var top = guest.read(ptr, 64)
	if top is String:
		return top
	var result := {}
	var lists := {
		"quads": [0, 40, _lift_quad],
		"deliveries": [8, 20, _lift_delivery],
		"cursors": [16, 44, _lift_cursor],
		"decorations": [32, 44, _lift_decoration],
		"volumes": [40, 40, _lift_placement],
		"volume_deliveries": [48, 52, _lift_volume_delivery],
		"dismissals": [56, 4, func(b, at): return b.decode_u32(at)],
	}
	for key in lists:
		var spec: Array = lists[key]
		var len: int = top.decode_u32(spec[0] + 4)
		if len > MAX_LIFTED:
			return "too many %s" % key
		var bytes = guest.read(top.decode_u32(spec[0]), len * spec[1])
		if bytes is String:
			return bytes
		var items := []
		for i in len:
			items.append(spec[2].call(bytes, i * spec[1]))
		result[key] = items
	result.focus = top.decode_u32(28) if top[24] else null
	return result

func _vec3(b: PackedByteArray, at: int) -> Vector3:
	return Vector3(b.decode_float(at), b.decode_float(at + 4), b.decode_float(at + 8))

func _quat(b: PackedByteArray, at: int) -> Quaternion:
	return Quaternion(b.decode_float(at), b.decode_float(at + 4), b.decode_float(at + 8), b.decode_float(at + 12))

func _lift_quad(b: PackedByteArray, at: int) -> Dictionary:
	return {"surface_id": b.decode_u32(at), "center": _vec3(b, at + 4), "orientation": _quat(b, at + 16),
			"width": b.decode_float(at + 32), "height": b.decode_float(at + 36)}

func _lift_delivery(b: PackedByteArray, at: int) -> Dictionary:
	return {"surface_id": b.decode_u32(at), "event": {"pointer_id": b.decode_u32(at + 4),
			"phase": b[at + 8], "x": b.decode_float(at + 12), "y": b.decode_float(at + 16)}}

func _lift_cursor(b: PackedByteArray, at: int) -> Dictionary:
	return {"pointer_id": b.decode_u32(at), "ray": {"origin": _vec3(b, at + 4), "direction": _vec3(b, at + 16)},
			"end": _vec3(b, at + 28), "hit": b[at + 40] != 0}

func _lift_decoration(b: PackedByteArray, at: int) -> Dictionary:
	return {"center": _vec3(b, at), "orientation": _quat(b, at + 12), "width": b.decode_float(at + 28),
			"height": b.decode_float(at + 32), "kind": b[at + 36], "style": b[at + 37],
			"opacity": b.decode_float(at + 40)}

func _lift_placement(b: PackedByteArray, at: int) -> Dictionary:
	return {"volume_id": b.decode_u32(at), "center": _vec3(b, at + 4), "orientation": _quat(b, at + 16),
			"scale": b.decode_float(at + 32), "support": b[at + 36]}

func _lift_volume_delivery(b: PackedByteArray, at: int) -> Dictionary:
	return {"volume_id": b.decode_u32(at), "event": {"pointer_id": b.decode_u32(at + 4), "phase": b[at + 8],
			"origin": _vec3(b, at + 12), "direction": _vec3(b, at + 24),
			"point": _vec3(b, at + 40) if b[at + 36] else null}}

static func _finite3(v: Vector3) -> bool:
	return v.is_finite()

## A finite quaternion that is a rotation, not a scale.
static func _unit(q: Quaternion) -> bool:
	return q.is_finite() and absf(q.length() - 1) <= 0.01

static func _extent_ok(w: float, h: float) -> bool:
	# NaN fails these comparisons too.
	return w > 0 and h > 0 and w <= MAX_QUAD_EXTENT and h <= MAX_QUAD_EXTENT

## Checks compositor output against the registry and this frame's input. Returns
## {frame, deliveries, volume_deliveries, dismissed}, or why the frame is refused.
## In `frame`, quads and volumes carry the registry's Surface and Volume.
static func validate(result: Dictionary, registry, events: Array):
	var pointers := {}
	for e in events:
		pointers[e.pointer_id] = true
	if result.quads.size() > Registry.MAX_SURFACES:
		return "too many quads"
	if result.deliveries.size() > 2 * events.size():
		return "too many deliveries"
	if result.cursors.size() > MAX_POINTERS:
		return "too many cursors"
	if result.decorations.size() > MAX_DECORATIONS:
		return "too many decorations"
	if result.volumes.size() > Registry.MAX_VOLUMES:
		return "too many volumes"
	if result.volume_deliveries.size() > 2 * events.size():
		return "too many volume deliveries"
	if result.dismissals.size() > Registry.MAX_SURFACES + Registry.MAX_VOLUMES:
		return "too many dismissals"

	var quads := []
	for quad in result.quads:
		var surface = registry.get_surface(quad.surface_id)
		if not surface:
			return "quad for unknown surface %d" % quad.surface_id
		if quads.any(func(q): return q.surface == surface):
			return "surface %d drawn twice" % quad.surface_id
		if not _finite3(quad.center) or not is_finite(quad.width) or not is_finite(quad.height):
			return "non-finite quad"
		if not _unit(quad.orientation):
			return "quad orientation is not a unit quaternion"
		if not _extent_ok(quad.width, quad.height):
			return "quad size out of range"
		quads.append({"surface": surface, "quad": quad})

	var deliveries := []
	for d in result.deliveries:
		var surface = registry.get_surface(d.surface_id)
		if not surface:
			return "delivery to unknown surface %d" % d.surface_id
		if not pointers.has(d.event.pointer_id):
			return "delivery for pointer %d not in input" % d.event.pointer_id
		if d.event.phase > Phase.CANCEL:
			return "unknown pointer phase"
		if not is_finite(d.event.x) or not is_finite(d.event.y):
			return "non-finite delivery coordinates"
		deliveries.append({"owner": surface.owner, "event": d.event})

	var volumes := []
	for placement in result.volumes:
		var volume = registry.get_volume(placement.volume_id)
		if not volume:
			return "placement for unknown volume %d" % placement.volume_id
		if volumes.any(func(v): return v.volume == volume):
			return "volume %d drawn twice" % placement.volume_id
		if not _finite3(placement.center):
			return "non-finite volume placement"
		if not _unit(placement.orientation):
			return "volume orientation is not a unit quaternion"
		if placement.support > Support.MOUNTED:
			return "unknown volume support"
		var longest: float = maxf(volume.size.x, maxf(volume.size.y, volume.size.z)) * placement.scale
		if not (placement.scale > 0 and longest <= Registry.MAX_PLACED_SIZE):
			return "volume scale out of range"
		volumes.append({"volume": volume, "placement": placement})

	var volume_deliveries := []
	for d in result.volume_deliveries:
		var volume = registry.get_volume(d.volume_id)
		if not volume:
			return "delivery to unknown volume %d" % d.volume_id
		if not pointers.has(d.event.pointer_id):
			return "delivery for pointer %d not in input" % d.event.pointer_id
		if d.event.phase > Phase.CANCEL:
			return "unknown pointer phase"
		var point = d.event.point
		if not _finite3(d.event.origin) or not _finite3(d.event.direction) or (point != null and not _finite3(point)):
			return "non-finite volume delivery"
		volume_deliveries.append({"owner": volume.owner, "event": d.event})

	for d in result.decorations:
		if not _finite3(d.center) or not is_finite(d.width) or not is_finite(d.height):
			return "non-finite decoration"
		if not _unit(d.orientation):
			return "decoration orientation is not a unit quaternion"
		if not _extent_ok(d.width, d.height):
			return "decoration size out of range"
		if not (d.opacity >= 0 and d.opacity <= 1):
			return "decoration opacity out of range"
		if d.kind > Decoration.INDICATOR_DIM or d.style > Style.CORNER:
			return "unknown decoration"

	for c in result.cursors:
		if not _finite3(c.end) or not _finite3(c.ray.origin) or not _finite3(c.ray.direction):
			return "non-finite cursor"

	# Each names the app to stop by one of its surfaces or volumes; an app is stopped once.
	var dismissed := []
	for id in result.dismissals:
		var owned = registry.get_surface(id)
		if not owned:
			owned = registry.get_volume(id)
		if not owned:
			return "dismissal of unknown surface or volume %d" % id
		if not owned.owner in dismissed:
			dismissed.append(owned.owner)

	var focus = null
	if result.focus != null:
		focus = registry.get_surface(result.focus)
		if not focus:
			focus = registry.get_volume(result.focus)
		if not focus:
			return "focus on unknown surface or volume %d" % result.focus
	return {
		"frame": {"quads": quads, "volumes": volumes, "cursors": result.cursors, "focus": focus,
				"decorations": result.decorations},
		"deliveries": deliveries,
		"volume_deliveries": volume_deliveries,
		"dismissed": dismissed,
	}
