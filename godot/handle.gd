extends StaticBody3D

const FRAME = preload("res://frame.gdshader")
const BORDER = 0.04
var held_by: Node3D
var local_grab: Vector3
var distance: float
var frame := ShaderMaterial.new()
var extent: Vector2
var focus := 0.0
var held := 0.0
var surface := MeshInstance3D.new()
var plate: bool
var content_size: Vector2
var strips: Array[CollisionShape3D] = []
var corner := Vector2.ZERO
var start_scale: float
var start_hit: Vector2
var grab_depth: float
var arm: float
var axis: Vector2
var attached := {}
var candidate := {}
var guide := MeshInstance3D.new()
var room_planes: Callable
var free_basis: Basis
const SNAP := 0.15
const DETACH := 0.03

func _ready():
	collision_layer = 1 << 20
	collision_mask = 0
	var body = get_parent()
	plate = body.volume_size != Vector3.ZERO
	if plate:
		content_size = Vector2(body.volume_size.x, body.volume_size.z)
		rotation.x = -PI / 2
	else:
		content_size = Vector2.ONE * body.PANEL
	for i in (1 if plate else 4):
		var strip := CollisionShape3D.new()
		strip.shape = BoxShape3D.new()
		add_child(strip)
		strips.append(strip)
	frame.shader = FRAME
	frame.set_shader_parameter("plate", plate)
	surface.mesh = QuadMesh.new()
	surface.material_override = frame
	surface.cast_shadow = GeometryInstance3D.SHADOW_CASTING_SETTING_OFF
	add_child(surface)
	_layout(1.0)
	guide.mesh = surface.mesh
	guide.material_override = frame
	guide.top_level = true
	guide.hide()
	add_child(guide)

func _layout(factor: float):
	# Only the guest scales. Keep the strips four centimetres wide even
	# at minimum size, and leave the middle open for guest clicks.
	scale = Vector3.ONE / factor
	var size := content_size * factor
	extent = size + Vector2.ONE * BORDER * 2
	if plate:
		position.y = -get_parent().volume_size.y / 2 - 0.01 / factor
		strips[0].shape.size = Vector3(extent.x, extent.y, 0.012)
	else:
		for i in 2:
			var sign_ := 2 * i - 1
			strips[i].position.y = sign_ * (size.y + BORDER) / 2
			strips[i].shape.size = Vector3(extent.x, BORDER, 0.012)
			strips[i+2].position.x = sign_ * (size.x + BORDER) / 2
			strips[i+2].shape.size = Vector3(BORDER, size.y, 0.012)
	surface.mesh.size = extent
	frame.set_shader_parameter("extent", extent)
	arm = clampf(minf(extent.x, extent.y) / 3, 0.06, 0.10)
	frame.set_shader_parameter("arm", arm)

func _corner_at(hit: Vector2) -> Vector2:
	var inset := extent / 2 - hit.abs()
	if maxf(inset.x, inset.y) <= arm and minf(inset.x, inset.y) <= BORDER:
		return hit.sign()
	return Vector2.ZERO

func _resize():
	# Project into the original grab plane. Holding the original hit depth
	# avoids a size jump from the plate collider's thickness at grazing angles.
	var origin := to_local(held_by.global_position)
	var direction: Vector3 = global_basis.inverse() * -held_by.global_basis.z
	if absf(direction.z) < 0.001:
		return
	var t := (grab_depth - origin.z) / direction.z
	if t <= 0 or t > held_by.distance:
		return
	var hit := origin + direction * t
	var delta_size := (Vector2(hit.x, hit.y) - start_hit).dot(axis)
	var factor := start_scale + delta_size / (content_size * corner * 0.5).dot(axis)
	var body := get_parent_node_3d()
	var longest := maxf(content_size.x, content_size.y)
	if plate:
		longest = maxf(longest, body.volume_size.y)
	factor = clampf(factor, (0.1 if plate else 0.2) / longest, (3.0 if plate else 4.0) / longest)
	if is_equal_approx(factor, body.scale.x):
		return
	var old_depth := extent.y
	var pivot := global_position
	body.scale = Vector3.ONE * factor
	_layout(factor)
	body.global_position += pivot - global_position
	if plate and attached.get("wall", false):
		body.global_position += attached.normal * (extent.y - old_depth) / 2

func pointer_event(event: XRToolsPointerEvent):
	match event.event_type:
		XRToolsPointerEvent.Type.PRESSED:
			if held_by:
				return
			held_by = event.pointer
			local_grab = get_parent().to_local(event.position)
			distance = held_by.global_position.distance_to(event.position)
			var hit := to_local(event.position)
			start_hit = Vector2(hit.x, hit.y)
			grab_depth = hit.z
			corner = _corner_at(start_hit)
			axis = start_hit.normalized()
			start_scale = get_parent_node_3d().scale.x
		XRToolsPointerEvent.Type.RELEASED:
			if held_by == event.pointer:
				if corner == Vector2.ZERO:
					_finish_move()
				held_by = null

func _process(delta):
	if is_instance_valid(held_by) and held_by.enabled:
		if corner != Vector2.ZERO:
			_resize()
		else:
			# Keep the grab distance when the pointer outruns the physics collider.
			var grab := held_by.to_global(Vector3.FORWARD * distance)
			var body := get_parent_node_3d()
			_move(body, grab - body.global_basis * local_grab)
	elif held_by != null:
		guide.hide()
		candidate = {}
		held_by = null
	_update_frame(delta)

func _update_frame(delta: float):
	# Proximity is cosmetic only. XR Tools still owns every hit and capture.
	var nearest := 0.18
	var cursor := Vector2.ZERO
	for pointer in get_tree().get_nodes_in_group("spatial_pointers"):
		if not pointer.enabled or (held_by and pointer != held_by):
			continue
		var origin := to_local(pointer.global_position)
		var direction: Vector3 = global_basis.inverse() * -pointer.global_basis.z
		var along := -origin.dot(direction)
		if along < 0 or along > pointer.distance:
			continue
		var p := origin + direction * along
		var outside := (p.abs() - Vector3(extent.x, extent.y, 0) / 2).max(Vector3.ZERO)
		var gap := outside.length()
		if pointer.last_target == self or pointer.last_target == get_parent():
			gap = 0
			p = to_local(pointer.last_collided_at)
		if gap <= nearest:
			nearest = gap
			cursor = Vector2(p.x, -p.y)
	var target := 1.0 if held_by else 1.0 - smoothstep(0.015, 0.18, nearest)
	focus = move_toward(focus, target, delta * (9.0 if target > focus else 4.0))
	held = move_toward(held, 1.0 if held_by else 0.0, delta * 12)
	surface.visible = focus > 0.001
	if surface.visible:
		if held_by and corner != Vector2.ZERO:
			cursor = Vector2(corner.x, -corner.y) * extent * 0.5
		frame.set_shader_parameter("cursor", cursor)
		frame.set_shader_parameter("focus", focus)
		frame.set_shader_parameter("held", held)

enum SurfaceKind { UNSUPPORTED, WALL, LEVEL }

static func surface_kind(normal: Vector3, label: String) -> SurfaceKind:
	var vertical := absf(normal.y)
	if vertical < 0.31 and label in ["wall", ""]:
		return SurfaceKind.WALL
	if vertical > 0.95 and label in ["", "table", "floor", "desk"]:
		return SurfaceKind.LEVEL
	return SurfaceKind.UNSUPPORTED

func _target(body: Node3D, center: Vector3, plane: Dictionary) -> Dictionary:
	var pose: Transform3D = plane.pose
	var normal := pose.basis.y
	var kind := surface_kind(normal, plane.label)
	var wall := kind == SurfaceKind.WALL
	if not wall and not (plate and kind == SurfaceKind.LEVEL):
		return {}
	var anchor := center
	var offset := 0.0
	if wall:
		normal.y = 0
		normal = normal.normalized()
		var viewer := get_viewport().get_camera_3d().global_position
		if plane.has("facing"):
			normal = plane.facing
		elif normal.dot(viewer - pose.origin) < 0:
			normal = -normal
		if plate:
			offset = extent.y / 2
	else:
		normal = Vector3.UP
		anchor += global_position - body.global_position
	# Intersect along the upright item's travel axis, including on tilted tables.
	var gap := pose.basis.y.dot(anchor - pose.origin) / pose.basis.y.dot(normal)
	var local := pose.inverse() * (anchor - normal * gap)
	if not Geometry2D.is_point_in_polygon(Vector2(local.x, local.z), plane.polygon):
		return {}
	gap -= offset
	var basis := body.global_basis
	if wall:
		basis = Basis.looking_at(-normal, Vector3.UP) * Basis.from_scale(body.scale)
	return {"plane": plane, "wall": wall, "normal": normal, "gap": gap,
			"pose": Transform3D(basis, center + normal * (0.01 - gap))}

func _move(body: Node3D, center: Vector3):
	guide.hide()
	candidate = {}
	if not attached.is_empty():
		var slide := _target(body, center, attached.plane)
		if not slide.is_empty() and absf(slide.gap) <= DETACH:
			body.global_transform = slide.pose
			return
		if attached.wall:
			var grab := center + body.global_basis * local_grab
			body.global_basis = free_basis * Basis.from_scale(body.scale)
			center = grab - body.global_basis * local_grab
		attached = {}
		body.set_support(body.Support.FLOATING)
	body.global_position = center
	var nearest := SNAP
	for plane in room_planes.call():
		var target := _target(body, center, plane)
		if not target.is_empty() and absf(target.gap) <= nearest:
			candidate = target
			nearest = absf(target.gap)
	if not candidate.is_empty():
		guide.global_transform = candidate.pose * transform
		guide.show()

func _finish_move():
	guide.hide()
	if candidate.is_empty():
		return
	var body = get_parent()
	free_basis = body.global_basis.orthonormalized()
	attached = candidate
	attached.plane = candidate.plane.duplicate()
	attached.plane.facing = candidate.normal
	candidate = {}
	body.global_transform = attached.pose
	body.set_support(body.Support.MOUNTED if attached.wall else body.Support.RESTING)
