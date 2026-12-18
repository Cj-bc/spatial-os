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

func _ready():
	collision_layer = 1 << 20
	collision_mask = 0
	var body = get_parent()
	var plate: bool = body.volume_size != Vector3.ZERO
	if plate:
		extent = Vector2(body.volume_size.x, body.volume_size.z) + Vector2.ONE * BORDER * 2
		position.y = -body.volume_size.y / 2 - 0.01
		rotation.x = -PI / 2
		_add_box(Vector2.ZERO, extent)
	else:
		extent = Vector2.ONE * (body.PANEL + 2 * BORDER)
		# Four separate strips leave the entire guest surface open to XR Tools.
		for sign_ in [-1, 1]:
			var offset: float = sign_ * (body.PANEL + BORDER) / 2
			_add_box(Vector2(0, offset), Vector2(extent.x, BORDER))
			_add_box(Vector2(offset, 0), Vector2(BORDER, body.PANEL))
	frame.shader = FRAME
	frame.set_shader_parameter("extent", extent)
	frame.set_shader_parameter("plate", plate)
	var quad := QuadMesh.new()
	quad.size = extent
	surface.mesh = quad
	surface.material_override = frame
	surface.cast_shadow = GeometryInstance3D.SHADOW_CASTING_SETTING_OFF
	add_child(surface)

func _add_box(center: Vector2, size: Vector2):
	var box := BoxShape3D.new()
	box.size = Vector3(size.x, size.y, 0.012)
	var shape := CollisionShape3D.new()
	shape.shape = box
	shape.position = Vector3(center.x, center.y, 0)
	add_child(shape)

func pointer_event(event: XRToolsPointerEvent):
	match event.event_type:
		XRToolsPointerEvent.Type.PRESSED:
			if held_by:
				return
			held_by = event.pointer
			local_grab = get_parent().to_local(event.position)
			distance = held_by.global_position.distance_to(event.position)
		XRToolsPointerEvent.Type.RELEASED:
			if held_by == event.pointer:
				held_by = null

func _process(delta):
	if is_instance_valid(held_by) and held_by.enabled:
		# Keep the grab distance when the pointer outruns the physics collider.
		var grab := held_by.to_global(Vector3.FORWARD * distance)
		var body := get_parent_node_3d()
		body.global_position = grab - body.global_basis * local_grab
	else:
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
		frame.set_shader_parameter("cursor", cursor)
		frame.set_shader_parameter("focus", focus)
		frame.set_shader_parameter("held", held)
